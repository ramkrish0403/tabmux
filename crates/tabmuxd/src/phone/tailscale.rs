//! Asks the Tailscale program who this computer is and who connects to it.
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

/// Where Tailscale is installed when it is not on the search path. Programs started
/// from the macOS desktop get a very short one.
const PLACES: &[&str] = &[
    "/usr/bin/tailscale",
    "/usr/local/bin/tailscale",
    "/opt/homebrew/bin/tailscale",
    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
];

#[derive(Clone)]
pub struct Tailscale {
    program: Option<PathBuf>,
}

/// This computer in the user's Tailscale network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub user_id: u64,
    /// The full name, such as `laptop.example.ts.net`.
    pub name: String,
    /// Whether other devices can find it by its name.
    pub has_names: bool,
    pub addresses: Vec<IpAddr>,
}

impl Me {
    pub fn short_name(&self) -> &str {
        self.name.split('.').next().unwrap_or_default()
    }

    /// What browsers may call this computer.
    pub fn answers_to(&self, host: &str) -> bool {
        let host = host.trim_matches(['[', ']']);
        match host.parse::<IpAddr>() {
            Ok(ip) => self.addresses.contains(&ip),
            Err(_) => {
                !host.is_empty()
                    && (host.eq_ignore_ascii_case(&self.name)
                        || host.eq_ignore_ascii_case(self.short_name()))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub user_id: u64,
    /// Stays the same for a device, whatever its name or address.
    pub node: String,
    pub name: String,
}

impl Tailscale {
    pub fn find() -> Self {
        Self { program: None }
    }

    pub fn at(program: PathBuf) -> Self {
        Self {
            program: Some(program),
        }
    }

    async fn ask(&self, args: &[&str]) -> Result<Value, String> {
        // It may be installed at any time.
        let program = self.program.clone().or_else(installed);
        let program = program.ok_or("Install Tailscale on this computer first.")?;
        let running = tokio::process::Command::new(program)
            .args(args)
            // The macOS app would otherwise open its window.
            .env("TAILSCALE_BE_CLI", "1")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(Duration::from_secs(5), running)
            .await
            .map_err(|_| "Tailscale does not answer.")?
            .map_err(|e| format!("Tailscale could not be started: {e}"))?;
        serde_json::from_slice(&output.stdout).map_err(|_| "Tailscale is not running.".into())
    }

    pub async fn me(&self) -> Result<Me, String> {
        read_me(&self.ask(&["status", "--json"]).await?)
    }

    pub async fn who_is(&self, address: SocketAddr) -> Result<Peer, String> {
        let answer = self.ask(&["whois", "--json", &address.to_string()]).await?;
        read_peer(&answer).ok_or_else(|| "Tailscale does not know this device.".into())
    }
}

fn installed() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join("tailscale"))
        .chain(PLACES.iter().map(PathBuf::from))
        .find(|p| p.is_file())
}

/// How to switch it on, or to sign in.
const START: &str = if cfg!(target_os = "macos") {
    "Open the Tailscale app"
} else {
    "Run “sudo tailscale up” in a terminal"
};

fn read_me(status: &Value) -> Result<Me, String> {
    match status["BackendState"].as_str() {
        Some("Running") => {}
        Some("NeedsLogin" | "NoState") => {
            return Err(format!("Tailscale is not signed in. {START}."));
        }
        Some("NeedsMachineAuth") => {
            return Err("This computer still has to be approved in your Tailscale network.".into())
        }
        _ => return Err(format!("Tailscale is switched off. {START}.")),
    }
    let this = &status["Self"];
    // Tagged computers belong to nobody, so every other tagged one would seem to be mine.
    if this["Tags"].as_array().is_some_and(|tags| !tags.is_empty()) {
        return Err("This computer has a Tailscale tag, so it belongs to no user.".into());
    }
    let addresses: Vec<IpAddr> = this["TailscaleIPs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|ip| ip.as_str()?.parse().ok())
        .collect();
    match this["UserID"].as_u64().filter(|id| *id != 0) {
        Some(user_id) if !addresses.is_empty() => Ok(Me {
            user_id,
            name: host_name(&this["DNSName"]),
            has_names: status["CurrentTailnet"]["MagicDNSEnabled"] == true,
            addresses,
        }),
        _ => Err("Tailscale has no address for this computer yet.".into()),
    }
}

fn read_peer(answer: &Value) -> Option<Peer> {
    let node = &answer["Node"];
    if node["Tags"].as_array().is_some_and(|tags| !tags.is_empty()) {
        return None;
    }
    let name = host_name(&node["Name"]);
    let name = name.split('.').next().unwrap_or_default();
    Some(Peer {
        user_id: answer["UserProfile"]["ID"].as_u64().filter(|id| *id != 0)?,
        node: node["StableID"].as_str().filter(|s| !s.is_empty())?.into(),
        name: if name.is_empty() { "phone" } else { name }.into(),
    })
}

fn host_name(value: &Value) -> String {
    let name = value.as_str().unwrap_or_default();
    name.trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn status() -> Value {
        json!({
            "BackendState": "Running",
            "Self": {
                "UserID": 7,
                "DNSName": "laptop.example.ts.net.",
                "TailscaleIPs": ["100.64.0.1", "fd7a:115c:a1e0::1"]
            }
        })
    }

    #[test]
    fn reads_this_computer() {
        let me = read_me(&status()).unwrap();
        assert_eq!((me.user_id, me.short_name()), (7, "laptop"));
        for host in [
            "laptop",
            "LAPTOP.example.ts.net",
            "100.64.0.1",
            "[fd7a:115c:a1e0::1]",
        ] {
            assert!(me.answers_to(host), "{host}");
        }
        for host in [
            "",
            "evil.example",
            "100.64.0.2",
            "laptop.example.ts.net.evil.example",
        ] {
            assert!(!me.answers_to(host), "{host}");
        }
    }

    #[test]
    fn says_what_is_missing() {
        let mut signed_out = status();
        signed_out["BackendState"] = json!("NeedsLogin");
        assert!(read_me(&signed_out).unwrap_err().contains("not signed in"));
        let mut off = status();
        off["BackendState"] = json!("Stopped");
        assert!(read_me(&off).unwrap_err().contains("switched off"));
        let mut tagged = status();
        tagged["Self"]["Tags"] = json!(["tag:server"]);
        assert!(read_me(&tagged).unwrap_err().contains("tag"));
        // Signed out, some versions leave this part out.
        assert!(read_me(&json!({"BackendState": "Running", "Self": null})).is_err());
    }

    #[test]
    fn reads_who_connects() {
        let answer = json!({
            "Node": {"StableID": "n123", "Name": "my-phone.example.ts.net."},
            "UserProfile": {"ID": 7, "LoginName": "me@example.com"}
        });
        let peer = read_peer(&answer).unwrap();
        assert_eq!(
            (peer.user_id, peer.node.as_str(), peer.name.as_str()),
            (7, "n123", "my-phone")
        );
        let mut tagged = answer.clone();
        tagged["Node"]["Tags"] = json!(["tag:server"]);
        assert_eq!(read_peer(&tagged), None);
        assert_eq!(read_peer(&json!({})), None);
    }
}
