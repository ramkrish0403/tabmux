//! Serves a page over Tailscale that shows the terminals on the user's phone.
//! See `docs/superpowers/specs/2026-12-23-phone-page-design.md`.
mod awake;
mod connection;
mod desk;
pub(crate) mod files;
mod http;
pub(crate) mod messages;
pub(crate) mod new_tab;
mod page;
mod tailscale;

use crate::manager::SessionManager;
use desk::Desk;
pub(crate) use desk::Key;
use http::Request;
use new_tab::NewTab;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};
use tabmux_protocol::{files::Shares, StayAwake};
pub(crate) use tailscale::Other;
use tailscale::{Me, Peer};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{watch, Mutex, Notify, Semaphore};
use tokio::task::AbortHandle;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

pub use tailscale::Tailscale;

/// Tailscale can be switched on and off at any time.
const LOOK_AGAIN: Duration = Duration::from_secs(15);
/// Where the user's other laptops connect. Older versions have nothing there.
pub(crate) const LAPTOP_PATH: &str = "/laptop";
/// How long an address belongs to the same device for sure.
const REMEMBER_PEER: Duration = Duration::from_secs(20);
/// A page only sends the messages again that were not confirmed yet.
const REMEMBERED_MESSAGES: usize = 200;
/// A laptop has one for each terminal it shows.
const MAX_CONNECTIONS: usize = 256;
/// More would only pile up on a slow connection, and arrive late.
const SEND_BUFFER: u32 = 128 * 1024;
/// Agents take text and Enter that arrive together for pasted text.
const ENTER_DELAY: Duration = Duration::from_millis(150);

/// Whether the page came from this laptop, or from another one of the same user.
fn is_from_a_laptop(request: &Request, me: &Me) -> bool {
    request.is_from_own_page()
        || request.origin().is_some_and(|(host, port)| {
            port == request.port() && me.others.iter().any(|o| o.answers_to(host))
        })
}

/// What `laptops` has to know to connect to the others.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Network {
    pub port: u16,
    /// None while Tailscale does not say.
    pub others: Option<Vec<Other>>,
    pub keys: Vec<Key>,
    /// Those without a window.
    pub servers: Vec<String>,
}

pub struct Phone {
    manager: Arc<Mutex<SessionManager>>,
    tailscale: Tailscale,
    data_dir: PathBuf,
    /// Tells pages whether the messages they sent before are still remembered.
    start_id: String,
    desk: std::sync::Mutex<Desk>,
    peers: std::sync::Mutex<HashMap<IpAddr, (Instant, Peer)>>,
    changed: Notify,
    connections: AtomicU64,
    /// The last messages by ID, newest first, and what became of them. Locked while
    /// typing, so that messages do not mix.
    done: Mutex<VecDeque<(String, Outcome)>>,
    network: watch::Sender<Network>,
    /// Files that devices show.
    shares: Arc<Shares>,
}

impl Phone {
    pub fn start(
        manager: Arc<Mutex<SessionManager>>,
        data_dir: PathBuf,
        tailscale: Tailscale,
    ) -> Arc<Self> {
        let phone = Arc::new(Self {
            manager,
            tailscale,
            desk: std::sync::Mutex::new(Desk::open(&data_dir)),
            data_dir,
            start_id: uuid::Uuid::new_v4().to_string(),
            peers: Default::default(),
            changed: Notify::new(),
            connections: AtomicU64::new(1),
            done: Default::default(),
            network: Default::default(),
            shares: Default::default(),
        });
        tokio::spawn(Arc::clone(&phone).stay_reachable());
        tokio::spawn(Arc::clone(&phone).stay_awake());
        phone
    }

    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Shows the current state in the interface, and tells `laptops`.
    async fn publish(&self) {
        let mut manager = self.manager.lock().await;
        let (state, network) = {
            let desk = self.desk();
            let others = match (&desk.me, desk.settings.enabled) {
                (Some(me), true) => Some(me.others.clone()),
                (None, true) => None,
                (_, false) => Some(Vec::new()),
            };
            let network = Network {
                port: desk.settings.port,
                others,
                keys: desk.keys().to_vec(),
                servers: desk.servers().to_vec(),
            };
            (desk.state(), network)
        };
        manager.set_phone(state);
        self.network.send_if_modified(|now| {
            let changed = *now != network;
            *now = network;
            changed
        });
    }

    pub(crate) fn network(&self) -> watch::Receiver<Network> {
        self.network.subscribe()
    }

    /// Another laptop lets this one in with this token.
    pub(crate) async fn keep_key(&self, node: &str, token: String) {
        let kept = self.change(|desk| {
            desk.keep_key(node, token);
            Ok(())
        });
        if let Err(e) = kept.await {
            tracing::warn!("{e}");
        }
    }

    /// Whether another laptop has no window. It says so itself.
    pub(crate) async fn note_server(&self, node: &str, is_server: bool) {
        if self.desk().servers().iter().any(|s| s == node) == is_server {
            return;
        }
        let noted = self.change(|desk| {
            desk.note_server(node, is_server);
            Ok(())
        });
        if let Err(e) = noted.await {
            tracing::warn!("{e}");
        }
    }

    /// Lets another laptop in, and returns the token for it.
    pub(crate) async fn share_with(&self, other: &Other) -> String {
        let mut token = String::new();
        let shared = self.change(|desk| {
            token = desk.share_with(&other.id, other.short_name());
            Ok(())
        });
        if let Err(e) = shared.await {
            tracing::warn!("{e}");
        }
        token
    }

    /// Ends it for both directions. The other laptop notices when it is refused.
    pub(crate) async fn forget_laptop(&self, node: &str) -> Result<(), String> {
        let forgotten = self.change(|desk| {
            desk.forget_laptop(node);
            Ok(())
        });
        self.end_shares_after(forgotten).await
    }

    pub async fn set(&self, enabled: Option<bool>) -> Result<(), String> {
        self.change(|desk| {
            if let Some(enabled) = enabled {
                desk.settings.enabled = enabled;
                desk.problem = None;
            }
            Ok(())
        })
        .await?;
        self.changed.notify_one();
        Ok(())
    }

    pub async fn stay_awake_when(&self, when: StayAwake) -> Result<(), String> {
        self.change(|desk| {
            desk.settings.stay_awake = when;
            Ok(())
        })
        .await
    }

    pub async fn answer(&self, request_id: &str, allow: bool) -> Result<(), String> {
        self.change(|desk| desk.answer(request_id, allow)).await
    }

    pub async fn forget(&self, device_id: &str) -> Result<(), String> {
        let forgotten = self.change(|desk| {
            desk.forget(device_id);
            Ok(())
        });
        self.end_shares_after(forgotten).await
    }

    /// The other devices ask for their files again by themselves.
    async fn end_shares_after(
        &self,
        forgotten: impl Future<Output = Result<(), String>>,
    ) -> Result<(), String> {
        let done = forgotten.await;
        self.end_shares();
        done
    }

    fn end_shares(&self) {
        self.shares.clear();
    }

    async fn change(
        &self,
        change: impl FnOnce(&mut Desk) -> Result<(), String>,
    ) -> Result<(), String> {
        let done = {
            let mut desk = self.desk();
            change(&mut desk).and_then(|()| {
                let saved = desk.save(&self.data_dir);
                saved.map_err(|e| format!("The phone settings could not be saved: {e}"))
            })
        };
        self.publish().await;
        done
    }

    /// Listens on the addresses this computer has in the Tailscale network.
    async fn stay_reachable(self: Arc<Self>) {
        let mut open: Vec<(SocketAddr, AbortHandle)> = Vec::new();
        loop {
            let (enabled, port) = {
                let desk = self.desk();
                (desk.settings.enabled, desk.settings.port)
            };
            let (me, mut problem) = match enabled {
                true => match self.tailscale.me().await {
                    Ok(me) => (Some(me), None),
                    Err(problem) => (None, Some(problem)),
                },
                false => (None, None),
            };
            let addresses = me.iter().flat_map(|me| &me.addresses);
            let wanted: Vec<_> = addresses.map(|ip| SocketAddr::new(*ip, port)).collect();
            open.retain(|(address, listener)| {
                let keep = wanted.contains(address) && !listener.is_finished();
                if !keep {
                    listener.abort();
                }
                keep
            });
            for address in wanted {
                if open.iter().any(|(a, _)| *a == address) {
                    continue;
                }
                match listen(address) {
                    Ok(listener) => {
                        let task = tokio::spawn(Arc::clone(&self).accept(listener));
                        open.push((address, task.abort_handle()));
                    }
                    Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                        problem = Some(format!("Another program uses port {port}.").into());
                    }
                    Err(e) => problem = Some(format!("{address} cannot be used: {e}").into()),
                }
            }
            {
                let mut desk = self.desk();
                // It may have been switched meanwhile. Then this runs again right away.
                if desk.settings.enabled == enabled {
                    desk.reachable = !open.is_empty();
                    desk.problem = problem.filter(|_| open.is_empty());
                    desk.me = me;
                }
                if !enabled {
                    desk.close_all();
                    self.peers().clear();
                }
            }
            self.publish().await;
            tokio::select! {
                _ = self.changed.notified() => {}
                _ = tokio::time::sleep(LOOK_AGAIN) => {}
            }
        }
    }

    async fn stay_awake(self: Arc<Self>) {
        let mut awake = awake::Awake::default();
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            let working = self.manager.lock().await.anyone_working();
            let changed = {
                let mut desk = self.desk();
                let working = working || desk.anyone_connected();
                let is_awake = awake.update(desk.settings.stay_awake, working);
                std::mem::replace(&mut desk.awake, is_awake) != is_awake
            };
            if changed {
                self.publish().await;
            }
        }
    }

    async fn accept(self: Arc<Self>, listener: TcpListener) {
        let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        loop {
            match listener.accept().await {
                Ok((stream, from)) => {
                    let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
                        continue;
                    };
                    let phone = Arc::clone(&self);
                    tokio::spawn(async move {
                        let _slot = slot;
                        if let Err(e) = phone.serve(stream, from).await {
                            tracing::debug!("phone page, {from}: {e}");
                        }
                    });
                }
                Err(e) => {
                    tracing::warn!("phone page: {e}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    }

    async fn serve(self: Arc<Self>, mut stream: TcpStream, from: SocketAddr) -> io::Result<()> {
        stream.set_nodelay(true)?;
        let request = http::read_request(&mut stream).await?;
        let Some(me) = self.desk().me.clone() else {
            return Ok(());
        };
        // Websites can point their own names at this address.
        if !request.host().is_some_and(|host| me.answers_to(host)) {
            return refuse(
                &mut stream,
                "421 Misdirected Request",
                "This is not the address of this page.",
            )
            .await;
        }
        let peer = match self.friend(&me, from).await {
            Ok(peer) => peer,
            Err(reason) => return refuse(&mut stream, "403 Forbidden", &reason).await,
        };
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", path @ ("/ws" | LAPTOP_PATH)) => {
                let is_laptop = path == LAPTOP_PATH;
                let key = request.header("sec-websocket-key");
                let version = request.header("sec-websocket-version");
                let may_come = match is_laptop {
                    // Browsers always say which page asks, and no page has to go here.
                    true => !request.has("origin"),
                    false => is_from_a_laptop(&request, &me),
                };
                let (Some(key), Some("13"), true) = (key, version, may_come) else {
                    return refuse(&mut stream, "403 Forbidden", "Only this page may connect.")
                        .await;
                };
                let accept = derive_accept_key(key.as_bytes());
                let headers = [
                    ("Connection", "Upgrade"),
                    ("Upgrade", "websocket"),
                    ("Sec-WebSocket-Accept", accept.as_str()),
                ];
                http::respond(&mut stream, "101 Switching Protocols", &headers, &[]).await?;
                connection::run(self, stream, peer, me.short_name(), is_laptop).await;
                Ok(())
            }
            ("GET", path) if path.starts_with(files::PATH) => {
                let target = &path[files::PATH.len()..];
                self.send_file(&mut stream, target, &request, &me).await
            }
            ("GET", path) => page::send(&mut stream, path, &request, &me).await,
            _ => {
                refuse(
                    &mut stream,
                    "405 Method Not Allowed",
                    "This page can only be read.",
                )
                .await
            }
        }
    }

    /// The device behind an address, if it belongs to the user.
    async fn friend(&self, me: &Me, from: SocketAddr) -> Result<Peer, String> {
        let known = self.peers().get(&from.ip()).cloned();
        if let Some((_, peer)) = known.filter(|(since, _)| since.elapsed() < REMEMBER_PEER) {
            return Ok(peer);
        }
        let peer = self.tailscale.who_is(from).await.map_err(|p| p.text)?;
        if peer.user_id != me.user_id {
            return Err("This device is signed in to Tailscale as somebody else.".into());
        }
        let mut peers = self.peers();
        peers.retain(|_, (since, _)| since.elapsed() < REMEMBER_PEER);
        peers.insert(from.ip(), (Instant::now(), peer.clone()));
        Ok(peer)
    }

    fn peers(&self) -> MutexGuard<'_, HashMap<IpAddr, (Instant, Peer)>> {
        self.peers.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn next_connection(&self) -> u64 {
        self.connections.fetch_add(1, Ordering::Relaxed)
    }

    /// Does what a phone asked for. If it came before, the answer is the same as then.
    async fn do_once(self: &Arc<Self>, id: Option<String>, task: Task) -> Outcome {
        let phone = Arc::clone(self);
        // Runs to its end even if the connection breaks, because half a message
        // would stay in the terminal.
        let work = tokio::spawn(async move {
            let mut done = phone.done.lock().await;
            if let Some((_, outcome)) = done.iter().find(|(known, _)| Some(known) == id.as_ref()) {
                return outcome.clone();
            }
            let outcome = phone.do_now(task).await;
            if let Some(id) = id {
                done.truncate(REMEMBERED_MESSAGES - 1);
                done.push_front((id, outcome.clone()));
            }
            outcome
        });
        work.await.map_err(|e| e.to_string())?
    }

    /// What became of a message, if it arrived.
    async fn outcome_of(&self, id: &str) -> Option<Outcome> {
        let done = self.done.lock().await;
        let (_, outcome) = done.iter().find(|(known, _)| known == id)?;
        Some(outcome.clone())
    }

    async fn do_now(&self, task: Task) -> Outcome {
        match task {
            Task::Keys { tab_id, keys } => {
                let mut manager = self.manager.lock().await;
                manager.type_from_phone(&tab_id, keys.as_bytes())?;
                Ok(Done::Typed)
            }
            Task::Message { tab_id, text } => {
                self.type_message(&tab_id, &text).await?;
                Ok(Done::Typed)
            }
            Task::Open(new) => self.open_tab(new).await.map(Done::Opened),
            Task::Preview {
                workspace_id,
                tab_id,
                path,
            } => {
                let mut manager = self.manager.lock().await;
                let opened = manager.open_preview_for_laptop(workspace_id, tab_id, path)?;
                Ok(Done::Opened(opened))
            }
            Task::Close { tab_id } => {
                self.manager.lock().await.close_for_phone(&tab_id);
                Ok(Done::Changed)
            }
            Task::CloseWorkspace { workspace_id } => {
                let mut manager = self.manager.lock().await;
                manager.close_workspace_for_laptop(&workspace_id);
                Ok(Done::Changed)
            }
            Task::Rename {
                tab_id,
                workspace_id,
                name,
            } => {
                let mut manager = self.manager.lock().await;
                match (tab_id, workspace_id) {
                    (Some(id), _) => manager.rename_tab(&id, name)?,
                    (None, Some(id)) => manager.rename_workspace(&id, name)?,
                    (None, None) => return Err("There is nothing to rename.".into()),
                }
                let _ = manager.save_session();
                Ok(Done::Changed)
            }
            Task::Pin { tab_id, rank } => {
                let mut manager = self.manager.lock().await;
                manager.pin_tab(&tab_id, rank)?;
                let _ = manager.save_session();
                Ok(Done::Changed)
            }
            Task::Move {
                tab_id,
                workspace_id,
                before,
            } => {
                let mut manager = self.manager.lock().await;
                manager.move_tab(&tab_id, &workspace_id, before.as_deref())?;
                let _ = manager.save_session();
                Ok(Done::Changed)
            }
            Task::Restart { tab_id } => {
                self.manager.lock().await.restart_tab(&tab_id)?;
                Ok(Done::Changed)
            }
        }
    }

    async fn type_message(&self, tab_id: &str, text: &str) -> Result<(), String> {
        {
            let mut manager = self.manager.lock().await;
            let marks = manager.marks_pastes(tab_id);
            manager.type_from_phone(tab_id, &pasted(text, marks))?;
        }
        tokio::time::sleep(ENTER_DELAY).await;
        self.manager.lock().await.type_from_phone(tab_id, b"\r")
    }
}

enum Task {
    Keys {
        tab_id: String,
        keys: String,
    },
    /// Text that Enter follows.
    Message {
        tab_id: String,
        text: String,
    },
    Open(NewTab),
    /// Opens a tab for a file.
    Preview {
        workspace_id: String,
        tab_id: Option<String>,
        path: String,
    },
    Close {
        tab_id: String,
    },
    CloseWorkspace {
        workspace_id: String,
    },
    Rename {
        tab_id: Option<String>,
        workspace_id: Option<String>,
        name: String,
    },
    Pin {
        tab_id: String,
        rank: Option<u64>,
    },
    Move {
        tab_id: String,
        workspace_id: String,
        before: Option<String>,
    },
    Restart {
        tab_id: String,
    },
}

#[derive(Debug, Clone)]
enum Done {
    Typed,
    /// The ID of the new tab.
    Opened(String),
    /// Something in the list.
    Changed,
}

type Outcome = Result<Done, String>;

/// Text as terminals pass on what was pasted. Nothing in it can work as a key.
fn pasted(text: &str, marks: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\n");
    let text: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .map(|c| if c == '\n' { '\r' } else { c })
        .collect();
    match marks {
        true => format!("\x1b[200~{text}\x1b[201~").into_bytes(),
        false => text.into_bytes(),
    }
}

fn listen(address: SocketAddr) -> io::Result<TcpListener> {
    let socket = match address {
        SocketAddr::V4(_) => TcpSocket::new_v4()?,
        SocketAddr::V6(_) => TcpSocket::new_v6()?,
    };
    socket.set_reuseaddr(true)?;
    // Connections inherit it.
    socket.set_send_buffer_size(SEND_BUFFER)?;
    socket.bind(address)?;
    socket.listen(32)
}

async fn refuse(stream: &mut TcpStream, status: &str, reason: &str) -> io::Result<()> {
    let headers = [("Content-Type", "text/plain; charset=utf-8")];
    http::respond(stream, status, &headers, reason.as_bytes()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_cannot_press_keys() {
        assert_eq!(pasted("a\r\nb\n\tc", false), b"a\rb\r\tc");
        let sly = "x\x1b[201~\x03y\u{9b}z";
        assert_eq!(pasted(sly, true), b"\x1b[200~x[201~yz\x1b[201~");
    }
}
