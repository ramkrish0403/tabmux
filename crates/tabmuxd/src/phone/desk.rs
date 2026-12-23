//! What the user switched on, who may use the page, and who asks to.
use super::tailscale::{Me, Peer, Problem};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use tabmux_protocol::{PhoneDevice, PhoneRequest, PhoneState};
use tokio::sync::{oneshot, Notify};
use uuid::Uuid;

const FILE: &str = "phone.json";
const DEFAULT_PORT: u16 = 7620;
/// More than anybody would try at the same time.
const MAX_REQUESTS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub keep_awake: bool,
    pub port: u16,
    devices: Vec<Device>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            keep_awake: false,
            port: DEFAULT_PORT,
            devices: Vec::new(),
        }
    }
}

/// A device the user allowed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Device {
    id: String,
    name: String,
    /// The device in the Tailscale network that the token works from.
    node: String,
    token_hash: String,
}

/// A page that waits to be allowed. It gets a token, or nothing.
struct Waiting {
    request: PhoneRequest,
    node: String,
    answer: oneshot::Sender<String>,
}

struct Connected {
    connection: u64,
    device: String,
    end: Arc<Notify>,
}

#[derive(Default)]
pub struct Desk {
    pub settings: Settings,
    pub me: Option<Me>,
    pub reachable: bool,
    pub problem: Option<Problem>,
    pub awake: bool,
    waiting: Vec<Waiting>,
    connected: Vec<Connected>,
}

impl Desk {
    pub fn open(data_dir: &Path) -> Self {
        let saved = std::fs::read(data_dir.join(FILE)).ok();
        let settings = saved.and_then(|raw| match serde_json::from_slice(&raw) {
            Ok(settings) => Some(settings),
            Err(e) => {
                tracing::warn!("{FILE} cannot be read, so the phone page is off: {e}");
                None
            }
        });
        Self {
            settings: settings.unwrap_or_default(),
            ..Self::default()
        }
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        crate::persistence::save_private(data_dir, FILE, &self.settings)
    }

    pub fn state(&self) -> PhoneState {
        let devices = self.settings.devices.iter().map(|device| PhoneDevice {
            id: device.id.clone(),
            name: device.name.clone(),
            connected: self.connected.iter().any(|c| c.device == device.id),
        });
        PhoneState {
            enabled: self.settings.enabled,
            keep_awake: self.settings.keep_awake,
            awake: self.awake,
            addresses: self.addresses(),
            problem: self.problem.as_ref().map(|p| p.text.clone()),
            fix: self.problem.as_ref().and_then(|p| p.fix.clone()),
            devices: devices.collect(),
            requests: self.waiting.iter().map(|w| w.request.clone()).collect(),
        }
    }

    fn addresses(&self) -> Vec<String> {
        let Some(me) = self.me.as_ref().filter(|_| self.reachable) else {
            return Vec::new();
        };
        let port = self.settings.port;
        let ip = me.addresses.iter().find(|ip| ip.is_ipv4());
        let name = Some(me.short_name()).filter(|name| me.has_names && !name.is_empty());
        let name = name.map(|name| format!("http://{name}:{port}"));
        name.into_iter()
            .chain(ip.map(|ip| format!("http://{ip}:{port}")))
            .collect()
    }

    /// The allowed device that has this token.
    pub fn device(&self, token: &str, peer: &Peer) -> Option<String> {
        let hash = hash(token);
        let mut devices = self.settings.devices.iter();
        let device = devices.find(|d| d.token_hash == hash && d.node == peer.node)?;
        Some(device.id.clone())
    }

    /// Asks the user to allow a device. The answer never comes if they refuse.
    pub fn request(&mut self, peer: &Peer) -> Option<(String, oneshot::Receiver<String>)> {
        // A page that was reloaded asks again.
        self.waiting
            .retain(|w| w.node != peer.node && !w.answer.is_closed());
        if self.waiting.len() >= MAX_REQUESTS {
            return None;
        }
        let code = Uuid::new_v4().as_u128() % 10_000;
        let code = format!("{:02} {:02}", code / 100, code % 100);
        let (answer, answered) = oneshot::channel();
        self.waiting.push(Waiting {
            request: PhoneRequest {
                id: Uuid::new_v4().to_string(),
                name: peer.name.clone(),
                code: code.clone(),
            },
            node: peer.node.clone(),
            answer,
        });
        Some((code, answered))
    }

    /// Forgets the requests of pages that are gone.
    pub fn drop_ended_requests(&mut self) {
        self.waiting.retain(|w| !w.answer.is_closed());
    }

    pub fn answer(&mut self, request_id: &str, allow: bool) -> Result<(), String> {
        let mut waiting = self.waiting.iter();
        let at = waiting
            .position(|w| w.request.id == request_id)
            .ok_or("This phone is no longer asking.")?;
        let waiting = self.waiting.remove(at);
        if allow {
            let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
            let device = Device {
                id: Uuid::new_v4().to_string(),
                name: waiting.request.name,
                node: waiting.node,
                token_hash: hash(&token),
            };
            waiting
                .answer
                .send(token)
                .map_err(|_| "This phone is no longer asking.")?;
            self.settings.devices.push(device);
        }
        Ok(())
    }

    /// Takes the permission back.
    pub fn forget(&mut self, device_id: &str) {
        self.settings.devices.retain(|d| d.id != device_id);
        self.disconnect(|c| c.device == device_id);
    }

    pub fn close_all(&mut self) {
        self.waiting.clear();
        self.disconnect(|_| true);
    }

    fn disconnect(&mut self, which: impl Fn(&Connected) -> bool) {
        for connected in self.connected.iter().filter(|c| which(c)) {
            connected.end.notify_one();
        }
    }

    /// Notes a connection. The answer says when it has to end.
    pub fn arrived(&mut self, connection: u64, device: String) -> Arc<Notify> {
        let end = Arc::new(Notify::new());
        // The device may have been forgotten since it was recognised.
        if !self.settings.devices.iter().any(|d| d.id == device) {
            end.notify_one();
        }
        self.connected.push(Connected {
            connection,
            device,
            end: Arc::clone(&end),
        });
        end
    }

    pub fn left(&mut self, connection: u64) {
        self.connected.retain(|c| c.connection != connection);
    }

    pub fn anyone_connected(&self) -> bool {
        !self.connected.is_empty()
    }
}

fn hash(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
