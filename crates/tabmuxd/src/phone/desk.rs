//! What the user switched on, who may use the page, and who asks to.
use super::tailscale::{Me, Peer, Problem};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use tabmux_protocol::{PhoneDevice, PhoneRequest, PhoneState, StayAwake};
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
    #[serde(alias = "keep_awake", deserialize_with = "stay_awake")]
    pub stay_awake: StayAwake,
    pub port: u16,
    devices: Vec<Device>,
    keys: Vec<Key>,
    /// Those of the user's other computers that have no window.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    servers: Vec<String>,
}

/// Until version 0.1.21 it was only on or off.
fn stay_awake<'de, D: Deserializer<'de>>(from: D) -> Result<StayAwake, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Old(bool),
        New(StayAwake),
    }
    Ok(match Saved::deserialize(from)? {
        Saved::Old(true) => StayAwake::Working,
        Saved::Old(false) => StayAwake::Off,
        Saved::New(when) => when,
    })
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            stay_awake: StayAwake::Off,
            port: DEFAULT_PORT,
            devices: Vec::new(),
            keys: Vec::new(),
            servers: Vec::new(),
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
    /// It uses the terminals in its own sidebar, and lets this one do the same.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    laptop: bool,
}

/// What another laptop gave this one, to be let in there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    /// That laptop in the Tailscale network.
    pub node: String,
    pub token: String,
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
    is_laptop: bool,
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
            laptop: device.laptop,
            server: device.laptop && self.settings.servers.contains(&device.node),
        });
        PhoneState {
            enabled: self.settings.enabled,
            stays_awake: Some(super::awake::about(self.settings.stay_awake)),
            awake: self.awake,
            addresses: self.addresses(),
            problem: self.problem.as_ref().map(|p| p.text.clone()),
            fix: self.problem.as_ref().and_then(|p| p.fix.clone()),
            devices: devices.collect(),
            requests: self.waiting.iter().map(|w| w.request.clone()).collect(),
            stays_on: crate::service::is_on(),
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
    pub fn device(&self, token: &str, peer: &Peer, laptop: bool) -> Option<String> {
        let hash = hash(token);
        let mut devices = self.settings.devices.iter();
        let device =
            devices.find(|d| d.token_hash == hash && d.node == peer.node && d.laptop == laptop)?;
        Some(device.id.clone())
    }

    /// Asks the user to allow a device. The answer never comes if they refuse.
    pub fn request(
        &mut self,
        peer: &Peer,
        laptop: bool,
    ) -> Option<(String, oneshot::Receiver<String>)> {
        // A page that was reloaded asks again.
        self.waiting.retain(|w| {
            (&w.node, w.request.laptop) != (&peer.node, laptop) && !w.answer.is_closed()
        });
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
                laptop,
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
            .ok_or("This device is no longer asking.")?;
        let waiting = self.waiting.remove(at);
        if allow {
            let token = new_token();
            waiting
                .answer
                .send(token.clone())
                .map_err(|_| "This device is no longer asking.")?;
            let PhoneRequest { name, laptop, .. } = waiting.request;
            self.let_in(waiting.node, name, &token, laptop);
        }
        Ok(())
    }

    fn let_in(&mut self, node: String, name: String, token: &str, laptop: bool) {
        if laptop {
            // It has a new token now, and does not need two.
            self.forget_devices(|d| d.laptop && d.node == node);
        }
        self.settings.devices.push(Device {
            id: Uuid::new_v4().to_string(),
            name,
            node,
            token_hash: hash(token),
            laptop,
        });
    }

    /// Takes the permission back. For a laptop that counts in both directions.
    pub fn forget(&mut self, device_id: &str) {
        let mut devices = self.settings.devices.iter();
        let laptop = devices.find(|d| d.id == device_id && d.laptop);
        match laptop.map(|d| d.node.clone()) {
            Some(node) => self.forget_laptop(&node),
            None => self.forget_devices(|d| d.id == device_id),
        }
    }

    /// Lets another laptop in without asking, because the user connected them. Returns
    /// the token for it.
    pub fn share_with(&mut self, node: &str, name: &str) -> String {
        let token = new_token();
        self.let_in(node.into(), name.into(), &token, true);
        token
    }

    pub fn keep_key(&mut self, node: &str, token: String) {
        self.settings.keys.retain(|k| k.node != node);
        let node = node.into();
        self.settings.keys.push(Key { node, token });
    }

    pub fn servers(&self) -> &[String] {
        &self.settings.servers
    }

    /// Notes what another computer says about itself.
    pub fn note_server(&mut self, node: &str, is_server: bool) {
        self.settings.servers.retain(|s| s != node);
        if is_server {
            self.settings.servers.push(node.into());
        }
    }

    pub fn keys(&self) -> &[Key] {
        &self.settings.keys
    }

    pub fn forget_laptop(&mut self, node: &str) {
        self.settings.keys.retain(|k| k.node != node);
        self.forget_devices(|d| d.laptop && d.node == node);
    }

    fn forget_devices(&mut self, which: impl Fn(&Device) -> bool) {
        let (gone, stay) = std::mem::take(&mut self.settings.devices)
            .into_iter()
            .partition::<Vec<_>, _>(which);
        self.settings.devices = stay;
        self.disconnect(|c| gone.iter().any(|d| d.id == c.device));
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
        let known = self.settings.devices.iter().find(|d| d.id == device);
        // The device may have been forgotten since it was recognised.
        if known.is_none() {
            end.notify_one();
        }
        let is_laptop = known.is_some_and(|d| d.laptop);
        self.connected.push(Connected {
            connection,
            device,
            is_laptop,
            end: Arc::clone(&end),
        });
        end
    }

    /// Whether the device that uses this connection has not been forgotten.
    pub fn is_allowed(&self, connection: u64) -> bool {
        let mut connected = self.connected.iter();
        let here = connected.find(|c| c.connection == connection);
        here.is_some_and(|c| self.settings.devices.iter().any(|d| d.id == c.device))
    }

    pub fn left(&mut self, connection: u64) {
        self.connected.retain(|c| c.connection != connection);
    }

    /// Whether somebody looks at the page. Laptops are always connected.
    pub fn anyone_connected(&self) -> bool {
        self.connected.iter().any(|c| !c.is_laptop)
    }
}

fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn hash(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_older_versions_saved() {
        let saved = |text: &str| {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join(FILE), text).unwrap();
            let settings = Desk::open(dir.path()).settings;
            (settings.port, settings.stay_awake)
        };
        let old = r#"{"enabled":true,"keep_awake":true,"port":7}"#;
        assert_eq!(saved(old), (7, StayAwake::Working));
        let off = r#"{"enabled":true,"keep_awake":false,"port":7}"#;
        assert_eq!(saved(off), (7, StayAwake::Off));
        let new = r#"{"enabled":true,"stay_awake":"always","port":7}"#;
        assert_eq!(saved(new), (7, StayAwake::Always));
        assert_eq!(saved(r#"{"port":7}"#), (7, StayAwake::Off));
    }
}
