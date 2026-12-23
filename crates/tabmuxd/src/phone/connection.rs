//! One open page, from its first message to its last.
use super::new_tab::NewTab;
use super::tailscale::Peer;
use super::{Done, Outcome, Phone, Task};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tabmux_protocol::{Attention, ServerEvent, StateSnapshot, TabKind, TermSize};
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

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromPhone {
    Hello {
        #[serde(default)]
        token: Option<String>,
        /// Whether to ask the user if the token is not known.
        #[serde(default = "yes")]
        ask: bool,
    },
    /// Shows a tab. Its output follows from here on.
    Open {
        tab_id: String,
    },
    /// The open tab gets the size of the phone.
    Hold {
        cols: u16,
        rows: u16,
    },
    Leave,
    /// The page is no longer on the phone's screen.
    Away,
    Message {
        id: String,
        tab_id: String,
        text: String,
    },
    Keys {
        #[serde(default)]
        id: Option<String>,
        tab_id: String,
        data: String,
    },
    /// Opens a tab, in a new workspace if none is named.
    Create {
        id: String,
        #[serde(flatten)]
        new: NewTab,
    },
    /// Closes a tab. The list tells when it is gone.
    Close {
        tab_id: String,
    },
    /// Asks which folders are in one. Without a path the laptop chooses it.
    Folder {
        #[serde(default)]
        path: Option<String>,
    },
    /// Asks what became of a message, without sending it again.
    Check {
        id: String,
    },
    Tick,
    /// The page may come from a laptop with a newer version.
    #[serde(other)]
    Unknown,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToPhone<'a> {
    /// The user has to allow this device by comparing the number.
    Compare {
        code: &'a str,
        laptop: &'a str,
    },
    Refused,
    Allowed {
        token: &'a str,
    },
    Welcome {
        start_id: &'a str,
        laptop: &'a str,
    },
    State {
        workspaces: &'a [Workspace],
    },
    /// The user's other laptops. The page connects to them itself.
    Laptops {
        laptops: &'a [Laptop],
    },
    /// The terminal starts over. Sizes and output follow, then `Ready`.
    Picture {
        tab_id: &'a str,
    },
    Size(TermSize),
    Ready,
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
        path: &'a str,
        label: &'a str,
        parent: Option<&'a str>,
        folders: &'a [String],
    },
    NoFolder {
        reason: &'a str,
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
}

/// What the page lists: terminals only.
#[derive(Debug, PartialEq, Serialize)]
struct Workspace {
    id: String,
    name: String,
    folder: Option<String>,
    tabs: Vec<Tab>,
}

#[derive(Debug, PartialEq, Serialize)]
struct Tab {
    id: String,
    name: String,
    agent: Option<String>,
    attention: Option<Attention>,
    working: bool,
    ended: bool,
    /// It is the only tab of its workspace, which is closed with it.
    closes_workspace: bool,
}

fn listed(state: StateSnapshot) -> Vec<Workspace> {
    let several = state.workspaces.len() > 1;
    let workspaces = state.workspaces.into_iter().map(|ws| {
        // Tabs that are not listed count too.
        let closes_workspace = several && ws.tabs.len() == 1;
        Workspace {
            id: ws.id,
            name: ws.name,
            folder: ws.folder,
            tabs: ws
                .tabs
                .into_iter()
                .filter(|tab| tab.kind == TabKind::Terminal)
                .map(|tab| Tab {
                    id: tab.id,
                    name: tab.name,
                    agent: tab.agent.map(|a| a.tool),
                    attention: tab.attention,
                    working: tab.working,
                    ended: tab.exited_code.is_some(),
                    closes_workspace,
                })
                .collect(),
        }
    });
    workspaces.collect()
}

/// The connection has ended, whatever the reason.
struct Ended;

struct Socket(WebSocketStream<TcpStream>);

impl Socket {
    async fn send(&mut self, message: ToPhone<'_>) -> Result<(), Ended> {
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

    /// The next message the page may send. Can be cancelled.
    async fn receive(&mut self) -> Result<FromPhone, Ended> {
        loop {
            match self.0.next().await {
                Some(Ok(Message::Text(text))) => {
                    return serde_json::from_str(text.as_str()).map_err(|e| {
                        tracing::warn!("phone page: {e}");
                        Ended
                    });
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return Err(Ended),
            }
        }
    }
}

pub(super) async fn run(phone: Arc<Phone>, stream: TcpStream, peer: Peer, laptop: &str) {
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let stream = WebSocketStream::from_raw_socket(stream, Role::Server, Some(config)).await;
    let mut socket = Socket(stream);
    let device = recognise(&phone, &mut socket, &peer, laptop).await;
    phone.desk().drop_ended_requests();
    phone.publish().await;
    let Ok(device) = device else {
        socket.close().await;
        return;
    };

    let connection = phone.next_connection();
    let end = phone.desk().arrived(connection, device);
    phone.publish().await;
    let mut visit = Visit {
        phone: Arc::clone(&phone),
        socket,
        connection,
        open: None,
        size: None,
        listed: Vec::new(),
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
        phone.manager.lock().await.look_away(&tab_id, connection);
        tokio::spawn(async move {
            tokio::time::sleep_until(heard + GRACE).await;
            phone.manager.lock().await.leave_tab(&tab_id, connection);
        });
    }
    socket.close().await;
}

/// Finds out which allowed device this is, or asks the user to allow it.
async fn recognise(
    phone: &Phone,
    socket: &mut Socket,
    peer: &Peer,
    laptop: &str,
) -> Result<String, Ended> {
    let hello = timeout(SILENCE, socket.receive()).await;
    let Ok(Ok(FromPhone::Hello { token, ask })) = hello else {
        return Err(Ended);
    };
    if let Some(device) = token.and_then(|token| phone.desk().device(&token, peer)) {
        return Ok(device);
    }
    let asked = ask.then(|| phone.desk().request(peer)).flatten();
    let Some((code, mut answer)) = asked else {
        socket.send(ToPhone::Refused).await?;
        return Err(Ended);
    };
    phone.publish().await;
    socket
        .send(ToPhone::Compare {
            code: &code,
            laptop,
        })
        .await?;
    let deadline = Instant::now() + PATIENCE_WITH_USER;
    let mut heard = Instant::now();
    let mut ticks = tokio::time::interval(TICK);
    loop {
        tokio::select! {
            token = &mut answer => {
                let Ok(token) = token else {
                    socket.send(ToPhone::Refused).await?;
                    return Err(Ended);
                };
                socket.send(ToPhone::Allowed { token: &token }).await?;
                return phone.desk().device(&token, peer).ok_or(Ended);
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
                socket.send(ToPhone::Tick).await?;
            }
        }
    }
}

struct Visit {
    phone: Arc<Phone>,
    socket: Socket,
    connection: u64,
    /// The tab on the phone's screen.
    open: Option<String>,
    /// The size the page knows for it.
    size: Option<TermSize>,
    /// The list the page knows.
    listed: Vec<Workspace>,
    laptops: Vec<Laptop>,
    heard: Instant,
}

impl Visit {
    async fn stay(&mut self, end: &Notify, laptop: &str) -> Result<(), Ended> {
        let phone = Arc::clone(&self.phone);
        let start_id = phone.start_id.as_str();
        let welcome = ToPhone::Welcome { start_id, laptop };
        self.socket.send(welcome).await?;
        let (mut events, state) = {
            let mut manager = phone.manager.lock().await;
            (manager.events(), manager.snapshot())
        };
        self.list(state, true).await?;
        let mut away: Option<Instant> = None;
        let mut ticks = tokio::time::interval(TICK);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = end.notified() => return Ok(()),
                message = self.socket.receive() => {
                    self.heard = Instant::now();
                    match message? {
                        FromPhone::Open { tab_id } => {
                            away = None;
                            self.leave().await;
                            self.open = Some(tab_id);
                            self.picture(&mut events).await?;
                        }
                        FromPhone::Away => away = self.look_away().await,
                        FromPhone::Leave => {
                            away = None;
                            self.leave().await;
                        }
                        message => self.answer(message).await?,
                    }
                }
                event = events.recv() => self.pass_on(event, &mut events).await?,
                now = ticks.tick() => {
                    if now > self.heard + SILENCE {
                        return Err(Ended);
                    }
                    self.socket.send(ToPhone::Tick).await?;
                    self.name_laptops().await?;
                }
                _ = tokio::time::sleep_until(away.unwrap_or_else(Instant::now)), if away.is_some() => {
                    away = None;
                    self.leave().await;
                }
            }
        }
    }

    async fn answer(&mut self, message: FromPhone) -> Result<(), Ended> {
        let (id, task) = match message {
            FromPhone::Hold { cols, rows } => {
                if let Some(tab_id) = &self.open {
                    let size = TermSize { cols, rows };
                    let mut manager = self.phone.manager.lock().await;
                    // A closed tab is about to vanish from the list.
                    let _ = manager.hold_tab(tab_id, self.connection, size);
                }
                return Ok(());
            }
            FromPhone::Folder { path } => return self.show_folder(path).await,
            FromPhone::Message { id, tab_id, text } => (Some(id), Task::Message { tab_id, text }),
            FromPhone::Keys { id, tab_id, data } => (id, Task::Keys { tab_id, keys: data }),
            FromPhone::Create { id, new } => (Some(id), Task::Open(new)),
            FromPhone::Close { tab_id } => (None, Task::Close { tab_id }),
            FromPhone::Check { id } => {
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

    /// Tells which other laptops there are, if that has changed.
    async fn name_laptops(&mut self) -> Result<(), Ended> {
        let laptops: Vec<_> = match &self.phone.desk().me {
            Some(me) => me.others.iter().map(|other| Laptop {
                id: other.id.clone(),
                name: other.short_name().into(),
                address: other.address(),
                online: other.online,
            }),
            None => return Ok(()),
        }
        .collect();
        if laptops == self.laptops {
            return Ok(());
        }
        self.laptops = laptops;
        let laptops = &self.laptops;
        self.socket.send(ToPhone::Laptops { laptops }).await
    }

    async fn show_folder(&mut self, path: Option<String>) -> Result<(), Ended> {
        let folder = self.phone.folder(path).await;
        let answer = match &folder {
            Ok(folder) => ToPhone::Folder {
                path: &folder.path,
                label: &folder.label,
                parent: folder.parent.as_deref(),
                folders: &folder.folders,
            },
            Err(reason) => ToPhone::NoFolder { reason },
        };
        self.socket.send(answer).await
    }

    async fn report(&mut self, id: &str, outcome: Option<&Outcome>) -> Result<(), Ended> {
        let answer = match outcome {
            Some(Ok(Done::Typed | Done::Closed)) => ToPhone::Sent { id },
            Some(Ok(Done::Opened(tab_id))) => {
                // The page opens it right away, so it has to be on its list.
                let state = self.phone.manager.lock().await.snapshot();
                self.list(state, false).await?;
                ToPhone::Created { id, tab_id }
            }
            Some(Err(reason)) => ToPhone::Failed { id, reason },
            None => ToPhone::Unknown { id },
        };
        self.socket.send(answer).await
    }

    async fn look_away(&mut self) -> Option<Instant> {
        let tab_id = self.open.as_ref()?;
        let mut manager = self.phone.manager.lock().await;
        manager.look_away(tab_id, self.connection);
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
    ) -> Result<(), Ended> {
        let Some(tab_id) = self.open.clone() else {
            return Ok(());
        };
        let opened = {
            let mut manager = self.phone.manager.lock().await;
            manager.view_tab(&tab_id, self.connection)
        };
        let opened = match opened {
            Ok(opened) => opened,
            Err(reason) => {
                self.open = None;
                let (tab_id, reason) = (&tab_id, &reason);
                return self.socket.send(ToPhone::Closed { tab_id, reason }).await;
            }
        };
        *events = opened.events;
        self.socket
            .send(ToPhone::Picture { tab_id: &tab_id })
            .await?;
        for part in opened.picture {
            self.size = Some(part.size);
            self.socket.send(ToPhone::Size(part.size)).await?;
            for chunk in part.bytes.chunks(MAX_CHUNK) {
                self.socket.output(chunk.to_vec()).await?;
            }
        }
        self.socket.send(ToPhone::Ready).await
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
            self.picture(events).await?;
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
                ServerEvent::TabExited { .. } => {
                    self.socket.output(std::mem::take(&mut output)).await?;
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
        if let Some(size) = open.and_then(|tab| tab.size) {
            if self.size.replace(size) != Some(size) {
                self.socket.send(ToPhone::Size(size)).await?;
            }
        }
        let listed = listed(state);
        if first || listed != self.listed {
            self.listed = listed;
            let workspaces = &self.listed;
            return self.socket.send(ToPhone::State { workspaces }).await;
        }
        Ok(())
    }
}
