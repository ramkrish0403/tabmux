//! Asks the Tailscale program who this computer is and who connects to it.
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tabmux_protocol::PhoneFix;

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

/// Why Tailscale cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub text: String,
    pub fix: Option<PhoneFix>,
}

impl<T: Into<String>> From<T> for Problem {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            fix: None,
        }
    }
}

impl Problem {
    /// Nothing but a command helps on Linux. macOS has an app for it.
    fn new(text: &str, command: &str) -> Self {
        match cfg!(target_os = "macos") {
            true => format!("{text} Open the Tailscale app.").into(),
            false => Self {
                text: text.into(),
                fix: Some(PhoneFix::Run(command.into())),
            },
        }
    }

    fn not_installed() -> Self {
        let system = if cfg!(target_os = "macos") {
            "mac"
        } else {
            "linux"
        };
        Self {
            text: "Tailscale is not installed on this computer.".into(),
            fix: Some(PhoneFix::Open(format!(
                "https://tailscale.com/download/{system}"
            ))),
        }
    }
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
    /// Sorted by name.
    pub others: Vec<Other>,
}

impl Me {
    pub fn short_name(&self) -> &str {
        first_part(&self.name)
    }

    /// What browsers may call this computer.
    pub fn answers_to(&self, host: &str) -> bool {
        is_called(host, &self.name, &self.addresses)
    }
}

/// Another computer of the same user that can run tabmux.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Other {
    /// Stays the same, whatever its name or address.
    pub id: String,
    pub name: String,
    pub addresses: Vec<IpAddr>,
    pub online: bool,
}

impl Other {
    pub fn short_name(&self) -> &str {
        first_part(&self.name)
    }

    pub fn answers_to(&self, host: &str) -> bool {
        is_called(host, &self.name, &self.addresses)
    }

    /// Where a browser finds it. Works without Tailscale's names.
    pub fn address(&self) -> String {
        let v4 = self.addresses.iter().find(|ip| ip.is_ipv4());
        match v4.or(self.addresses.first()) {
            Some(ip) if ip.is_ipv6() => format!("[{ip}]"),
            Some(ip) => ip.to_string(),
            None => String::new(),
        }
    }
}

fn first_part(name: &str) -> &str {
    name.split('.').next().unwrap_or_default()
}

fn is_called(host: &str, name: &str, addresses: &[IpAddr]) -> bool {
    let host = host.trim_matches(['[', ']']);
    match host.parse::<IpAddr>() {
        Ok(ip) => addresses.contains(&ip),
        Err(_) => {
            !host.is_empty()
                && (host.eq_ignore_ascii_case(name) || host.eq_ignore_ascii_case(first_part(name)))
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

    async fn ask(&self, args: &[&str]) -> Result<Value, Problem> {
        // It may be installed at any time.
        let program = self.program.clone().or_else(installed);
        let program = program.ok_or_else(Problem::not_installed)?;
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
        serde_json::from_slice(&output.stdout).map_err(|_| {
            let start = "sudo systemctl enable --now tailscaled";
            Problem::new("Tailscale is not running.", start)
        })
    }

    pub async fn me(&self) -> Result<Me, Problem> {
        read_me(&self.ask(&["status", "--json"]).await?)
    }

    pub async fn who_is(&self, address: SocketAddr) -> Result<Peer, Problem> {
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

/// Switches it on, and asks to sign in if that is missing.
const START: &str = "sudo tailscale up";

fn read_me(status: &Value) -> Result<Me, Problem> {
    match status["BackendState"].as_str() {
        Some("Running") => {}
        Some("NeedsLogin" | "NoState") => {
            return Err(Problem::new("Tailscale is not signed in.", START));
        }
        Some("NeedsMachineAuth") => {
            return Err("This computer still has to be approved in your Tailscale network.".into())
        }
        _ => return Err(Problem::new("Tailscale is switched off.", START)),
    }
    let this = &status["Self"];
    // Tagged computers belong to nobody, so every other tagged one would seem to be mine.
    if is_tagged(this) {
        return Err("This computer has a Tailscale tag, so it belongs to no user.".into());
    }
    let addresses = addresses(this);
    match this["UserID"].as_u64().filter(|id| *id != 0) {
        Some(user_id) if !addresses.is_empty() => Ok(Me {
            user_id,
            name: host_name(&this["DNSName"]),
            has_names: status["CurrentTailnet"]["MagicDNSEnabled"] == true,
            addresses,
            others: read_others(status, user_id),
        }),
        _ => Err("Tailscale has no address for this computer yet.".into()),
    }
}

fn read_others(status: &Value, user_id: u64) -> Vec<Other> {
    let peers = status["Peer"].as_object().into_iter().flatten();
    let mut others: Vec<_> = peers
        .filter(|(_, peer)| {
            peer["UserID"] == user_id
                && matches!(peer["OS"].as_str(), Some("linux" | "macOS"))
                && !is_tagged(peer)
        })
        .map(|(_, peer)| Other {
            id: peer["ID"].as_str().unwrap_or_default().into(),
            name: host_name(&peer["DNSName"]),
            addresses: addresses(peer),
            online: peer["Online"] == true,
        })
        .filter(|o| !o.id.is_empty() && !o.name.is_empty() && !o.addresses.is_empty())
        .collect();
    others.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    others
}

fn is_tagged(device: &Value) -> bool {
    let tags = device["Tags"].as_array();
    tags.is_some_and(|tags| !tags.is_empty())
}

fn addresses(device: &Value) -> Vec<IpAddr> {
    let all = device["TailscaleIPs"].as_array().into_iter().flatten();
    all.filter_map(|ip| ip.as_str()?.parse().ok()).collect()
}

fn read_peer(answer: &Value) -> Option<Peer> {
    let node = &answer["Node"];
    if is_tagged(node) {
        return None;
    }
    let name = host_name(&node["Name"]);
    let name = first_part(&name);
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
    fn finds_the_other_laptops() {
        let peer = |id: &str, name: &str, user: u64, os: &str| {
            json!({
                "ID": id, "DNSName": format!("{name}.example.ts.net."), "UserID": user, "OS": os,
                "Online": true, "TailscaleIPs": ["fd7a:115c:a1e0::2", "100.64.0.2"]
            })
        };
        let mut status = status();
        status["Peer"] = json!({
            "a": peer("n3", "zebra", 7, "linux"),
            "b": peer("n2", "mac", 7, "macOS"),
            "c": peer("n4", "phone", 7, "android"),
            "d": peer("n5", "colleague", 8, "linux"),
            "e": {"ID": "n6", "UserID": 7, "OS": "linux"}
        });
        let others = read_me(&status).unwrap().others;
        let names: Vec<_> = others.iter().map(|o| o.short_name()).collect();
        assert_eq!(names, ["mac", "zebra"]);
        assert_eq!(others[0].address(), "100.64.0.2");
        assert!(others[0].answers_to("mac") && !others[0].answers_to("zebra"));
        let mut only_v6 = others[0].clone();
        only_v6.addresses.pop();
        assert_eq!(only_v6.address(), "[fd7a:115c:a1e0::2]");
    }

    #[test]
    fn says_what_is_missing() {
        let mut signed_out = status();
        signed_out["BackendState"] = json!("NeedsLogin");
        assert!(read_me(&signed_out)
            .unwrap_err()
            .text
            .contains("not signed in"));
        let mut off = status();
        off["BackendState"] = json!("Stopped");
        assert!(read_me(&off).unwrap_err().text.contains("switched off"));
        let mut tagged = status();
        tagged["Self"]["Tags"] = json!(["tag:server"]);
        assert!(read_me(&tagged).unwrap_err().text.contains("tag"));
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
