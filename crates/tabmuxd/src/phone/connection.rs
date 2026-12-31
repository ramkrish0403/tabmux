//! One device that uses the terminals, from its first message to its last: an open page
//! on the phone, or another laptop.
use super::messages::{listed, FromDevice, Reader, SharedFile, Workspace};
use super::tailscale::Peer;
use super::{Done, Outcome, Phone, Task};
use crate::background::is_server;
use crate::manager::Device;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tabmux_protocol::files::ResolvedPreview;
use tabmux_protocol::{ListedFile, ServerEvent, StateSnapshot, StaysAwake, TermSize};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, Notify};
use tokio::time::{timeout, Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

/// The page answers every tick. Without them neither side notices a dead connection.
const TICK: Duration = Duration::from_secs(3);
const SILENCE: Duration = Duration::from_secs(10);
/// A phone that is put down for a moment keeps its width.
const GRACE: Duration = Duration::from_secs(5);
const GOODBYE: Duration = Duration::from_secs(2);
const PATIENCE_WITH_USER: Duration = Duration::from_secs(5 * 60);
const MAX_MESSAGE: usize = 256 * 1024;
/// A phone that is this many events behind gets the current screen instead.
const TOO_FAR_BEHIND: usize = 150;
const MAX_CHUNK: usize = 64 * 1024;
/// About files, that wait for an answer.
const MAX_QUESTIONS: usize = 8;

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToDevice<'a> {
    /// The user has to allow this device by comparing the number.
    Compare {
        code: &'a str,
        laptop: &'a str,
        /// Somebody has to answer in a terminal there.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        server: bool,
    },
    Refused,
    Allowed {
        token: &'a str,
    },
    Welcome {
        start_id: &'a str,
        laptop: &'a str,
        /// It can be asked for files.
        files: bool,
        /// It can pin and move tabs.
        arranges_tabs: bool,
        /// It has no window.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        server: bool,
    },
    State {
        workspaces: &'a [Workspace],
    },
    /// When this laptop stays awake.
    StaysAwake(StaysAwake),
    /// The user's other laptops. The page connects to them itself.
    Laptops {
        laptops: &'a [Laptop],
    },
    /// The terminal starts over. Sizes and output follow, then `Ready`.
    Picture {
        tab_id: &'a str,
    },
    Size {
        #[serde(flatten)]
        size: TermSize,
        /// This connection decides it.
        held: bool,
    },
    Ready,
    /// The program in the open tab has ended. For laptops only.
    Exited {
        code: i32,
    },
    /// The tab to open is gone.
    Closed {
        tab_id: &'a str,
        reason: &'a str,
    },
    Sent {
        id: &'a str,
    },
    Created {
        id: &'a str,
        tab_id: &'a str,
    },
    Failed {
        id: &'a str,
        reason: &'a str,
    },
    Folder {
        id: Option<&'a str>,
        path: &'a str,
        label: &'a str,
        parent: Option<&'a str>,
        folders: &'a [String],
    },
    NoFolder {
        id: Option<&'a str>,
        reason: &'a str,
    },
    File {
        id: &'a str,
        #[serde(flatten)]
        file: &'a SharedFile,
    },
    NoFile {
        id: &'a str,
        reason: &'a str,
    },
    Files {
        id: &'a str,
        files: &'a [ListedFile],
    },
    Found {
        id: &'a str,
        files: &'a [ResolvedPreview],
    },
    /// This message never arrived.
    Unknown {
        id: &'a str,
    },
    Tick,
}

#[derive(Debug, PartialEq, Serialize)]
struct Laptop {
    id: String,
    name: String,
    /// The port is the same as here.
    address: String,
    online: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    server: bool,
}

/// The connection has ended, whatever the reason.
struct Ended;

enum Received {
    Message(FromDevice),
    /// Typed into the open tab, exactly as it is.
    Keys(Vec<u8>),
}

struct Socket(WebSocketStream<TcpStream>);

impl Socket {
    async fn send(&mut self, message: ToDevice<'_>) -> Result<(), Ended> {
        let text = serde_json::to_string(&message).map_err(|_| Ended)?;
        self.pass(Message::text(text)).await
    }

    async fn pass(&mut self, message: Message) -> Result<(), Ended> {
        let sent = timeout(SILENCE, self.0.send(message)).await;
        sent.map_err(|_| Ended)?.map_err(|_| Ended)
    }

    async fn output(&mut self, bytes: Vec<u8>) -> Result<(), Ended> {
        match bytes.is_empty() {
            true => Ok(()),
            false => self.pass(Message::binary(bytes)).await,
        }
    }

    /// Waits until the page hangs up too. What it sends meanwhile would otherwise
    /// make the system throw away what was said last.
    async fn close(mut self) {
        let goodbye = async {
            let _ = self.0.close(None).await;
            while let Some(Ok(_)) = self.0.next().await {}
        };
        let _ = timeout(GOODBYE, goodbye).await;
    }

    /// The next message the device may send. Can be cancelled.
    async fn receive(&mut self) -> Result<Received, Ended> {
        loop {
            match self.0.next().await {
                Some(Ok(Message::Text(text))) => {
                    let message = serde_json::from_str(text.as_str());
                    return message.map(Received::Message).map_err(|e| {
                        tracing::warn!("phone page: {e}");
                        Ended
                    });
                }
                Some(Ok(Message::Binary(keys))) => return Ok(Received::Keys(keys.into())),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return Err(Ended),
            }
        }
    }
}

/// `is_laptop` tells whether the other side is one, or a page. `laptop` is this one.
pub(super) async fn run(
    phone: Arc<Phone>,
    stream: TcpStream,
    peer: Peer,
    laptop: &str,
    is_laptop: bool,
) {
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let stream = WebSocketStream::from_raw_socket(stream, Role::Server, Some(config)).await;
    let mut socket = Socket(stream);
    let device = recognise(&phone, &mut socket, &peer, laptop, is_laptop).await;
    phone.desk().drop_ended_requests();
    phone.publish().await;
    let Ok(Recognised {
        device,
        quiet,
        reader,
    }) = device
    else {
        socket.close().await;
        return;
    };

    let connection = phone.next_connection();
    let end = phone.desk().arrived(connection, device);
    phone.publish().await;
    let mut visit = Visit {
        phone: Arc::clone(&phone),
        socket,
        peer,
        is_laptop,
        reader,
        quiet,
        connection,
        open: None,
        size: None,
        listed: Vec::new(),
        stays_awake: None,
        laptops: Vec::new(),
        heard: Instant::now(),
    };
    let _ = visit.stay(&end, laptop).await;
    phone.desk().left(connection);
    phone.publish().await;
    let Visit {
        open,
        heard,
        socket,
        ..
    } = visit;
    if let Some(tab_id) = open {
        let mut manager = phone.manager.lock().await;
        manager.look_at(&tab_id, connection, false);
        drop(manager);
        tokio::spawn(async move {
            tokio::time::sleep_until(heard + GRACE).await;
            phone.manager.lock().await.leave_tab(&tab_id, connection);
        });
    }
    socket.close().await;
}

struct Recognised {
    device: String,
    /// It wants no lists.
    quiet: bool,
    reader: Reader,
}

/// Finds out which allowed device this is, or asks the user to allow it.
async fn recognise(
    phone: &Phone,
    socket: &mut Socket,
    peer: &Peer,
    laptop: &str,
    is_laptop: bool,
) -> Result<Recognised, Ended> {
    let hello = timeout(SILENCE, socket.receive()).await;
    let Ok(Ok(Received::Message(FromDevice::Hello {
        token,
        ask,
        quiet,
        files,
        images,
    }))) = hello
    else {
        return Err(Ended);
    };
    let reader = Reader {
        is_laptop,
        lists_files: is_laptop && files,
        shows_images: images,
    };
    let recognised = |device| Recognised {
        device,
        quiet,
        reader,
    };
    if let Some(device) = token.and_then(|token| phone.desk().device(&token, peer, is_laptop)) {
        return Ok(recognised(device));
    }
    let asked = ask.then(|| phone.desk().request(peer, is_laptop)).flatten();
    let Some((code, mut answer)) = asked else {
        socket.send(ToDevice::Refused).await?;
        return Err(Ended);
    };
    phone.publish().await;
    socket
        .send(ToDevice::Compare {
            code: &code,
            laptop,
            server: is_server(),
        })
        .await?;
    let deadline = Instant::now() + PATIENCE_WITH_USER;
    let mut heard = Instant::now();
    let mut ticks = tokio::time::interval(TICK);
    loop {
        tokio::select! {
            token = &mut answer => {
                let Ok(token) = token else {
                    socket.send(ToDevice::Refused).await?;
                    return Err(Ended);
                };
                socket.send(ToDevice::Allowed { token: &token }).await?;
                let device = phone.desk().device(&token, peer, is_laptop);
                return Ok(recognised(device.ok_or(Ended)?));
            }
            // Whatever it wants, it has to wait.
            message = socket.receive() => {
                message?;
                heard = Instant::now();
            }
            now = ticks.tick() => {
                if now > deadline || now > heard + SILENCE {
                    return Err(Ended);
                }
                socket.send(ToDevice::Tick).await?;
            }
        }
    }
}

/// What there is to say to a question about files.
enum AboutFiles {
    One(String, Result<SharedFile, String>),
    /// Those of a workspace.
    All(String, Vec<ListedFile>),
    /// The names that are files.
    Found(String, Vec<ResolvedPreview>),
}

impl AboutFiles {
    fn as_message(&self) -> ToDevice<'_> {
        match self {
            Self::One(id, Ok(file)) => ToDevice::File { id, file },
            Self::One(id, Err(reason)) => ToDevice::NoFile { id, reason },
            Self::All(id, files) => ToDevice::Files { id, files },
            Self::Found(id, files) => ToDevice::Found { id, files },
        }
    }
}

async fn about_files(
    phone: Arc<Phone>,
    question: FromDevice,
    connection: u64,
    reader: Reader,
) -> Option<AboutFiles> {
    Some(match question {
        FromDevice::File {
            id,
            names,
            tab_id,
            beside,
            opened_in,
        } => {
            let mut file = phone.file(reader, names, tab_id, beside).await;
            if let (Some(workspace), Ok(file)) = (opened_in, &file) {
                let mut manager = phone.manager.lock().await;
                manager.remember_opened(&workspace, file.path.clone());
            }
            // Forgetting a device ends all shares. This one may have come just after that.
            if !phone.desk().is_allowed(connection) {
                phone.end_shares();
                file = Err("This device is no longer allowed.".into());
            }
            AboutFiles::One(id, file)
        }
        FromDevice::Files { id, workspace_id } => {
            let files = phone.files_of(reader, &workspace_id).await;
            AboutFiles::All(id, files.unwrap_or_default())
        }
        FromDevice::FindFiles {
            id,
            folder,
            tab_id,
            names,
        } => {
            let files = phone.find_files(reader, names, folder, tab_id).await;
            AboutFiles::Found(id, files.unwrap_or_default())
        }
        _ => return None,
    })
}

struct Visit {
    phone: Arc<Phone>,
    socket: Socket,
    peer: Peer,
    is_laptop: bool,
    reader: Reader,
    quiet: bool,
    connection: u64,
    /// The tab the device shows.
    open: Option<String>,
    /// The size the device knows for it, and whether it decides that.
    size: Option<(TermSize, bool)>,
    /// The list the page knows.
    listed: Vec<Workspace>,
    stays_awake: Option<StaysAwake>,
    laptops: Vec<Laptop>,
    heard: Instant,
}

impl Visit {
    async fn stay(&mut self, end: &Notify, laptop: &str) -> Result<(), Ended> {
        let phone = Arc::clone(&self.phone);
        let start_id = phone.start_id.as_str();
        let welcome = ToDevice::Welcome {
            start_id,
            laptop,
            files: true,
            arranges_tabs: true,
            server: is_server(),
        };
        self.socket.send(welcome).await?;
        let (mut events, state) = {
            let mut manager = phone.manager.lock().await;
            (manager.events(), manager.snapshot())
        };
        self.list(state, true).await?;
        let mut away: Option<Instant> = None;
        // Files can be on a network drive that does not answer. Nothing waits for them,
        // except other questions about files.
        let mut questions = VecDeque::new();
        let mut search: Option<Pin<Box<dyn Future<Output = Option<AboutFiles>> + Send>>> = None;
        let mut ticks = tokio::time::interval(TICK);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            if search.is_none() {
                search = questions.pop_front().map(|question| {
                    let phone = Arc::clone(&phone);
                    Box::pin(about_files(phone, question, self.connection, self.reader)) as _
                });
            }
            tokio::select! {
                _ = end.notified() => return Ok(()),
                found = async { search.as_mut()?.await }, if search.is_some() => {
                    search = None;
                    if let Some(found) = found {
                        self.socket.send(found.as_message()).await?;
                    }
                }
                message = self.socket.receive() => {
                    self.heard = Instant::now();
                    let message = match message? {
                        Received::Message(message) => message,
                        Received::Keys(keys) => {
                            self.type_keys(&keys).await;
                            continue;
                        }
                    };
                    match message {
                        FromDevice::Open { tab_id, size, looking } => {
                            away = None;
                            self.leave().await;
                            if let Some(size) = size {
                                self.hold(&tab_id, size).await;
                            }
                            self.open = Some(tab_id);
                            self.picture(&mut events, looking).await?;
                        }
                        FromDevice::Look { on } => self.look(on).await,
                        FromDevice::Away => away = self.look_away().await,
                        FromDevice::Leave => {
                            away = None;
                            self.leave().await;
                        }
                        FromDevice::File { .. }
                        | FromDevice::Files { .. }
                        | FromDevice::FindFiles { .. } => {
                            questions.push_back(message);
                            // The device asks again.
                            if questions.len() > MAX_QUESTIONS {
                                questions.pop_front();
                            }
                        }
                        message => self.answer(message).await?,
                    }
                }
                event = events.recv() => self.pass_on(event, &mut events).await?,
                now = ticks.tick() => {
                    if now > self.heard + SILENCE {
                        return Err(Ended);
                    }
                    self.socket.send(ToDevice::Tick).await?;
                    self.name_laptops().await?;
                }
                _ = tokio::time::sleep_until(away.unwrap_or_else(Instant::now)), if away.is_some() => {
                    away = None;
                    self.leave().await;
                }
            }
        }
    }

    async fn answer(&mut self, message: FromDevice) -> Result<(), Ended> {
        let (id, task) = match message {
            FromDevice::Hold { cols, rows } => {
                if let Some(tab_id) = &self.open {
                    self.hold(tab_id, TermSize { cols, rows }).await;
                }
                return Ok(());
            }
            FromDevice::Share { token } => {
                if self.is_laptop {
                    self.phone.keep_key(&self.peer.node, token).await;
                }
                return Ok(());
            }
            FromDevice::Folder { id, path } => return self.show_folder(id, path).await,
            FromDevice::StayAwake { id, when } => {
                let set = self.phone.stay_awake_when(when).await;
                return self.report(&id, Some(&set.map(|()| Done::Changed))).await;
            }
            FromDevice::Message { id, tab_id, text } => (Some(id), Task::Message { tab_id, text }),
            FromDevice::Keys { id, tab_id, data } => (id, Task::Keys { tab_id, keys: data }),
            FromDevice::Create { id, new } => (Some(id), Task::Open(new)),
            FromDevice::Preview {
                id,
                workspace_id,
                tab_id,
                path,
            } => {
                let task = Task::Preview {
                    workspace_id,
                    tab_id,
                    path,
                };
                (Some(id), task)
            }
            FromDevice::Close { id, tab_id } => (id, Task::Close { tab_id }),
            FromDevice::CloseWorkspace { id, workspace_id } => {
                (Some(id), Task::CloseWorkspace { workspace_id })
            }
            FromDevice::Rename {
                id,
                tab_id,
                workspace_id,
                name,
            } => {
                let task = Task::Rename {
                    tab_id,
                    workspace_id,
                    name,
                };
                (Some(id), task)
            }
            FromDevice::Pin { id, tab_id, rank } => (Some(id), Task::Pin { tab_id, rank }),
            FromDevice::Move {
                id,
                tab_id,
                workspace_id,
                before,
            } => {
                let task = Task::Move {
                    tab_id,
                    workspace_id,
                    before,
                };
                (Some(id), task)
            }
            FromDevice::Restart { id, tab_id } => (Some(id), Task::Restart { tab_id }),
            FromDevice::Check { id } => {
                let outcome = self.phone.outcome_of(&id).await;
                return self.report(&id, outcome.as_ref()).await;
            }
            _ => return Ok(()),
        };
        let outcome = self.phone.do_once(id.clone(), task).await;
        match id {
            Some(id) => self.report(&id, Some(&outcome)).await,
            None => Ok(()),
        }
    }

    fn device(&self) -> Device {
        Device {
            connection: self.connection,
            is_laptop: self.is_laptop,
        }
    }

    async fn hold(&self, tab_id: &str, size: TermSize) {
        let mut manager = self.phone.manager.lock().await;
        // A closed tab is about to vanish from the list.
        let _ = manager.hold_tab(tab_id, self.device(), size);
    }

    async fn look(&self, on: bool) {
        if let Some(tab_id) = &self.open {
            let mut manager = self.phone.manager.lock().await;
            manager.look_at(tab_id, self.connection, on);
        }
    }

    async fn type_keys(&self, keys: &[u8]) {
        if let Some(tab_id) = &self.open {
            let mut manager = self.phone.manager.lock().await;
            let _ = manager.type_from_phone(tab_id, keys);
        }
    }

    /// Tells which other laptops there are, if that has changed.
    async fn name_laptops(&mut self) -> Result<(), Ended> {
        // Laptops ask Tailscale themselves.
        if self.is_laptop {
            return Ok(());
        }
        let laptops: Vec<_> = {
            let desk = self.phone.desk();
            let Some(me) = &desk.me else {
                return Ok(());
            };
            let others = me.others.iter().map(|other| Laptop {
                id: other.id.clone(),
                name: other.short_name().into(),
                address: other.address(),
                online: other.online,
                server: desk.servers().contains(&other.id),
            });
            others.collect()
        };
        if laptops == self.laptops {
            return Ok(());
        }
        self.laptops = laptops;
        let laptops = &self.laptops;
        self.socket.send(ToDevice::Laptops { laptops }).await
    }

    async fn show_folder(&mut self, id: Option<String>, path: Option<String>) -> Result<(), Ended> {
        let folder = self.phone.folder(path).await;
        let id = id.as_deref();
        let answer = match &folder {
            Ok(folder) => ToDevice::Folder {
                id,
                path: &folder.path,
                label: &folder.label,
                parent: folder.parent.as_deref(),
                folders: &folder.folders,
            },
            Err(reason) => ToDevice::NoFolder { id, reason },
        };
        self.socket.send(answer).await
    }

    async fn report(&mut self, id: &str, outcome: Option<&Outcome>) -> Result<(), Ended> {
        let answer = match outcome {
            Some(Ok(Done::Typed)) => ToDevice::Sent { id },
            Some(Ok(Done::Changed)) => {
                // So that whoever asked sees the change together with the answer.
                let state = self.phone.manager.lock().await.snapshot();
                self.list(state, false).await?;
                ToDevice::Sent { id }
            }
            Some(Ok(Done::Opened(tab_id))) => {
                // The page opens it right away, so it has to be on its list.
                let state = self.phone.manager.lock().await.snapshot();
                self.list(state, false).await?;
                ToDevice::Created { id, tab_id }
            }
            Some(Err(reason)) => ToDevice::Failed { id, reason },
            None => ToDevice::Unknown { id },
        };
        self.socket.send(answer).await
    }

    async fn look_away(&mut self) -> Option<Instant> {
        let tab_id = self.open.as_ref()?;
        let mut manager = self.phone.manager.lock().await;
        manager.look_at(tab_id, self.connection, false);
        Some(Instant::now() + GRACE)
    }

    async fn leave(&mut self) {
        if let Some(tab_id) = self.open.take() {
            let mut manager = self.phone.manager.lock().await;
            manager.leave_tab(&tab_id, self.connection);
        }
        self.size = None;
    }

    /// Sends the open tab as it is now, and goes on from there.
    async fn picture(
        &mut self,
        events: &mut broadcast::Receiver<ServerEvent>,
        looking: bool,
    ) -> Result<(), Ended> {
        let Some(tab_id) = self.open.clone() else {
            return Ok(());
        };
        let opened = {
            let mut manager = self.phone.manager.lock().await;
            manager.view_tab(&tab_id, self.device(), looking)
        };
        let opened = match opened {
            Ok(opened) => opened,
            Err(reason) => {
                self.open = None;
                let (tab_id, reason) = (&tab_id, &reason);
                return self.socket.send(ToDevice::Closed { tab_id, reason }).await;
            }
        };
        *events = opened.events;
        // The device draws it into a new terminal, whatever it was told before.
        self.size = None;
        self.socket
            .send(ToDevice::Picture { tab_id: &tab_id })
            .await?;
        for part in opened.picture {
            self.resized(part.size, false).await?;
            for chunk in part.bytes.chunks(MAX_CHUNK) {
                self.socket.output(chunk.to_vec()).await?;
            }
        }
        self.socket.send(ToDevice::Ready).await?;
        // What the device hears next about the size is the truth, whatever it knew.
        self.size = None;
        Ok(())
    }

    /// Sends everything that has happened, or the current screen if that is too much.
    async fn pass_on(
        &mut self,
        event: Result<ServerEvent, broadcast::error::RecvError>,
        events: &mut broadcast::Receiver<ServerEvent>,
    ) -> Result<(), Ended> {
        use broadcast::error::RecvError;
        let mut next = match event {
            Ok(event) => Some(event),
            Err(RecvError::Lagged(_)) => None,
            Err(RecvError::Closed) => return Err(Ended),
        };
        if next.is_none() || events.len() > TOO_FAR_BEHIND {
            *events = events.resubscribe();
            let looking = self.is_looking().await;
            self.picture(events, looking).await?;
            let state = self.phone.manager.lock().await.snapshot();
            return self.list(state, false).await;
        }
        let mut output = Vec::new();
        while let Some(event) = next {
            match event {
                ServerEvent::TabOutput { tab_id, data } => {
                    if self.open.as_ref() == Some(&tab_id) {
                        output.extend(data);
                    }
                }
                ServerEvent::StateChanged { state } => {
                    self.socket.output(std::mem::take(&mut output)).await?;
                    self.list(state, false).await?;
                }
                // Shown here, not there.
                ServerEvent::TabPicture { .. } => {}
                ServerEvent::TabExited { tab_id, code } => {
                    self.socket.output(std::mem::take(&mut output)).await?;
                    if self.is_laptop && self.open.as_ref() == Some(&tab_id) {
                        self.socket.send(ToDevice::Exited { code }).await?;
                    }
                    let state = self.phone.manager.lock().await.snapshot();
                    self.list(state, false).await?;
                }
            }
            if output.len() >= MAX_CHUNK {
                break;
            }
            next = events.try_recv().ok();
        }
        self.socket.output(output).await
    }

    async fn list(&mut self, state: StateSnapshot, first: bool) -> Result<(), Ended> {
        let mut tabs = state.workspaces.iter().flat_map(|ws| &ws.tabs);
        let open = tabs.find(|tab| Some(&tab.id) == self.open.as_ref());
        if let Some((size, by)) = open.and_then(|tab| Some((tab.size?, tab.sized_by))) {
            self.resized(size, by == Some(self.connection)).await?;
        }
        if self.quiet {
            return Ok(());
        }
        let stays_awake = state.phone.as_ref().and_then(|p| p.stays_awake);
        if let Some(now) = stays_awake.filter(|_| stays_awake != self.stays_awake) {
            self.stays_awake = stays_awake;
            self.socket.send(ToDevice::StaysAwake(now)).await?;
        }
        let listed = listed(state, self.reader);
        if first || listed != self.listed {
            self.listed = listed;
            let workspaces = &self.listed;
            return self.socket.send(ToDevice::State { workspaces }).await;
        }
        Ok(())
    }

    /// Tells the device a size it does not know yet.
    async fn resized(&mut self, size: TermSize, held: bool) -> Result<(), Ended> {
        if self.size.replace((size, held)) == Some((size, held)) {
            return Ok(());
        }
        self.socket.send(ToDevice::Size { size, held }).await
    }

    async fn is_looking(&self) -> bool {
        let Some(tab_id) = &self.open else {
            return false;
        };
        let mut manager = self.phone.manager.lock().await;
        manager.is_looked_at(tab_id, self.connection)
    }
}
