//! A connection to `tabmuxd` on another laptop. What goes through it is described in
//! `phone/messages.rs` and `phone/connection.rs`.
use crate::phone::messages::{FromDevice, SharedFile, Workspace};
use crate::phone::{Other, LAPTOP_PATH};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::time::{Duration, SystemTime};
use tabmux_protocol::{files::ResolvedPreview, ListedFile, StaysAwake, TermSize};
use tokio::net::TcpStream;
use tokio::time::{sleep_until, timeout, Instant};
use tokio_tungstenite::tungstenite::{self, http::StatusCode, protocol::WebSocketConfig, Message};
use tokio_tungstenite::WebSocketStream;

const DIAL: Duration = Duration::from_secs(4);
/// The other side says something every 3 seconds.
const SILENCE: Duration = Duration::from_secs(10);
const MAX_MESSAGE: usize = 8 * 1024 * 1024;
/// The other side takes no larger messages from devices.
const MAX_KEYS: usize = 64 * 1024;

/// Why there is no connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoAnswer {
    /// Nobody is there, or no longer.
    Silent,
    /// The laptop is awake, but nothing listens there.
    Closed,
    /// Its version does not know this way in.
    TooOld,
}

/// What the other laptop says.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromLaptop {
    Compare {
        code: String,
        #[serde(default)]
        server: bool,
    },
    Refused,
    Allowed {
        token: String,
    },
    Welcome {
        /// It can be asked for files.
        #[serde(default)]
        files: bool,
        /// It can pin and move tabs.
        #[serde(default)]
        arranges_tabs: bool,
        /// It has no window.
        #[serde(default)]
        server: bool,
    },
    State {
        workspaces: Vec<Workspace>,
    },
    StaysAwake(StaysAwake),
    Picture,
    Size {
        #[serde(flatten)]
        size: TermSize,
        held: bool,
    },
    Ready,
    Exited {
        code: i32,
    },
    Closed,
    Sent {
        id: String,
    },
    Created {
        id: String,
        tab_id: String,
    },
    Failed {
        id: String,
        reason: String,
    },
    Folder {
        id: Option<String>,
        path: String,
        label: String,
        parent: Option<String>,
        folders: Vec<String>,
    },
    NoFolder {
        id: Option<String>,
        reason: String,
    },
    File {
        id: String,
        #[serde(flatten)]
        file: SharedFile,
    },
    NoFile {
        id: String,
        reason: String,
    },
    Files {
        id: String,
        files: Vec<ListedFile>,
    },
    Found {
        id: String,
        files: Vec<ResolvedPreview>,
    },
    Tick,
    /// What a terminal printed.
    #[serde(skip)]
    Output(Vec<u8>),
    /// That laptop may have a newer version.
    #[serde(other)]
    Unknown,
}

pub struct Link {
    socket: WebSocketStream<TcpStream>,
    heard: Instant,
}

impl Link {
    pub async fn dial(other: &Other, port: u16) -> Result<Self, NoAnswer> {
        let connect = async {
            let stream = TcpStream::connect(format!("{}:{port}", other.address())).await?;
            stream.set_nodelay(true)?;
            let address = format!("ws://{}:{port}{LAPTOP_PATH}", other.address());
            let config = WebSocketConfig::default()
                .max_message_size(Some(MAX_MESSAGE))
                .max_frame_size(Some(MAX_MESSAGE));
            tokio_tungstenite::client_async_with_config(address, stream, Some(config)).await
        };
        use tungstenite::Error;
        match timeout(DIAL, connect).await {
            Ok(Ok((socket, _))) => Ok(Self {
                socket,
                heard: Instant::now(),
            }),
            Ok(Err(Error::Http(answer))) if answer.status() == StatusCode::NOT_FOUND => {
                Err(NoAnswer::TooOld)
            }
            Ok(Err(Error::Io(e))) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                Err(NoAnswer::Closed)
            }
            _ => Err(NoAnswer::Silent),
        }
    }

    pub async fn say(&mut self, message: &FromDevice) -> Result<(), NoAnswer> {
        let text = serde_json::to_string(message).map_err(|_| NoAnswer::Silent)?;
        self.pass(Message::text(text)).await
    }

    /// Types into the terminal that this connection shows.
    pub async fn type_keys(&mut self, keys: &[u8]) -> Result<(), NoAnswer> {
        for part in keys.chunks(MAX_KEYS) {
            self.pass(Message::binary(part.to_vec())).await?;
        }
        Ok(())
    }

    async fn pass(&mut self, message: Message) -> Result<(), NoAnswer> {
        let sent = timeout(SILENCE, self.socket.send(message)).await;
        sent.map_err(|_| NoAnswer::Silent)?
            .map_err(|_| NoAnswer::Silent)
    }

    /// The next thing the other laptop says. Can be cancelled.
    pub async fn hear(&mut self) -> Result<FromLaptop, NoAnswer> {
        loop {
            let next = tokio::select! {
                next = self.socket.next() => next,
                () = sleep_until(self.heard + SILENCE) => return Err(NoAnswer::Silent),
            };
            self.heard = Instant::now();
            match next {
                Some(Ok(Message::Text(text))) => {
                    match serde_json::from_str(text.as_str()) {
                        Ok(message) => return Ok(message),
                        // It may have a newer version.
                        Err(e) => tracing::warn!("another laptop: {e}"),
                    }
                }
                Some(Ok(Message::Binary(bytes))) => return Ok(FromLaptop::Output(bytes.into())),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return Err(NoAnswer::Closed),
            }
        }
    }
}

/// Notices that this laptop slept. The clock that measures time stands still meanwhile.
pub struct Clock {
    wall: SystemTime,
    measured: Instant,
}

impl Clock {
    pub fn new() -> Self {
        Self {
            wall: SystemTime::now(),
            measured: Instant::now(),
        }
    }

    /// Whether it did since the last question.
    pub fn slept(&mut self) -> bool {
        let before = std::mem::replace(self, Self::new());
        let wall = self.wall.duration_since(before.wall).unwrap_or_default();
        let gap = wall.saturating_sub(self.measured - before.measured);
        gap > Duration::from_secs(5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_a_gap_in_the_clock() {
        let mut clock = Clock::new();
        assert!(!clock.slept());
        clock.wall -= Duration::from_secs(60);
        assert!(clock.slept());
        assert!(!clock.slept());
    }

    #[test]
    fn a_newer_laptop_may_say_more() {
        let heard = |text| serde_json::from_str::<FromLaptop>(text).unwrap();
        assert!(matches!(
            heard(r#"{"type":"news","more":1}"#),
            FromLaptop::Unknown
        ));
        let welcome = r#"{"type":"welcome","start_id":"a","laptop":"b"}"#;
        assert!(matches!(
            heard(welcome),
            FromLaptop::Welcome {
                files: false,
                arranges_tabs: false,
                server: false
            }
        ));
        let state = r#"{"type":"state","workspaces":[
            {"id":"w","name":"n","new":true,"tabs":[{"id":"t","name":"n","new":1}]}]}"#;
        assert!(matches!(heard(state), FromLaptop::State { workspaces } if workspaces.len() == 1));
        let state = r#"{"type":"state","workspaces":[{"id":"w","name":"n","tabs":[
            {"id":"t","name":"n","attention":{"reason":"lonely","since_ms":1}},
            {"id":"u","name":"n","attention":{"reason":"finished","since_ms":1}}]}]}"#;
        let FromLaptop::State { workspaces } = heard(state) else {
            panic!("not a list");
        };
        let marks: Vec<_> = workspaces[0]
            .tabs
            .iter()
            .map(|t| t.attention.is_some())
            .collect();
        assert_eq!(marks, [false, true]);
    }
}
