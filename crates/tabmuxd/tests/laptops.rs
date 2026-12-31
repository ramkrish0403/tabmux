//! Two laptops that use each other's terminals: two real `tabmuxd`, each with a stand-in
//! for the `tailscale` program, and a window for each.
mod common;

use common::free_port;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{Ipv6Addr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(20);

const TAILSCALE: &str = r#"#!/bin/sh
case "$1" in
  status) cat "$(dirname "$0")/status.json" ;;
  whois) cat "$(dirname "$0")/whois.json" ;;
esac
"#;

/// Says whether there is a desktop.
const SYSTEMCTL: &str = r#"#!/bin/sh
[ -e "$HOME/no-desktop" ] && echo LoadState=not-found || echo LoadState=loaded
"#;

/// The real ones would keep the computer that runs the tests awake.
const HELPER: &str = "#!/bin/sh\nexec cat\n";

/// Prints how it was started, then waits.
const AGENT: &str = "#!/bin/sh\necho started\nexec sleep 60\n";

/// Two addresses that every computer has.
#[derive(Clone, Copy)]
struct Place {
    name: &'static str,
    node: &'static str,
    ip: &'static str,
}

const LINUX: Place = Place {
    name: "linux",
    node: "nLINUX",
    ip: "127.0.0.1",
};
const MAC: Place = Place {
    name: "macbook",
    node: "nMAC",
    ip: "::1",
};

/// What a window has heard.
#[derive(Default)]
struct Heard {
    answers: Vec<Value>,
    /// Output and pictures of all tabs, as `(tab, text)`.
    output: Vec<(String, String)>,
    pictures: Vec<Value>,
}

struct Window {
    stream: UnixStream,
    heard: Arc<Mutex<Heard>>,
    next: u64,
}

impl Window {
    fn open(socket: &Path) -> Self {
        let end = Instant::now() + PATIENCE;
        let stream = loop {
            match UnixStream::connect(socket) {
                Ok(stream) => break stream,
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
            assert!(Instant::now() < end, "tabmuxd did not start");
        };
        let heard = Arc::new(Mutex::new(Heard::default()));
        let (mut reader, writes) = (stream.try_clone().unwrap(), Arc::clone(&heard));
        std::thread::spawn(move || {
            while let Some(message) = read(&mut reader) {
                let mut heard = writes.lock().unwrap();
                let event = message["event"].clone();
                let text = |data: &Value| {
                    let bytes: Vec<u8> = serde_json::from_value(data.clone()).unwrap();
                    String::from_utf8_lossy(&bytes).into_owned()
                };
                let tab = event["tab_id"].as_str().unwrap_or_default().to_string();
                match event["type"].as_str() {
                    None => heard.answers.push(message),
                    Some("tab_output") => heard.output.push((tab, text(&event["data"]))),
                    Some("tab_picture") => {
                        heard.output.retain(|(t, _)| *t != tab);
                        heard.output.push((tab, text(&event["data"])));
                        heard.pictures.push(event);
                    }
                    _ => {}
                }
            }
        });
        Self {
            stream,
            heard,
            next: 0,
        }
    }

    fn send(&mut self, request: Value) -> u64 {
        let request = match request.as_object().and_then(|r| r.iter().next()) {
            Some((name, rest)) => {
                let mut request = rest.clone();
                request["type"] = json!(name);
                request
            }
            None => json!({"type": request}),
        };
        self.next += 1;
        let request = json!({"id": self.next, "request": request}).to_string();
        let len = (request.len() as u32).to_be_bytes();
        self.stream.write_all(&len).unwrap();
        self.stream.write_all(request.as_bytes()).unwrap();
        self.next
    }

    fn ask(&mut self, request: Value) -> Value {
        let id = self.send(request.clone());
        let end = Instant::now() + PATIENCE;
        loop {
            {
                let mut heard = self.heard.lock().unwrap();
                if let Some(at) = heard.answers.iter().position(|a| a["id"] == id) {
                    return heard.answers.remove(at)["payload"].clone();
                }
            }
            assert!(Instant::now() < end, "no answer to {request}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn text(&self, tab: &str) -> String {
        let heard = self.heard.lock().unwrap();
        let parts = heard.output.iter().filter(|(t, _)| t == tab);
        parts.map(|(_, text)| text.as_str()).collect()
    }

    fn pictures(&self) -> usize {
        self.heard.lock().unwrap().pictures.len()
    }

    fn sees(&self, tab: &str, what: &str) {
        let end = Instant::now() + PATIENCE;
        while !self.text(tab).contains(what) {
            assert!(Instant::now() < end, "{what} in {:?}", self.text(tab));
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn read(stream: &mut UnixStream) -> Option<Value> {
    let mut len = [0; 4];
    stream.read_exact(&mut len).ok()?;
    let mut data = vec![0; u32::from_be_bytes(len) as usize];
    stream.read_exact(&mut data).ok()?;
    serde_json::from_slice(&data).ok()
}

struct Laptop {
    dir: tempfile::TempDir,
    place: Place,
    daemon: Child,
    window: Window,
}

impl Laptop {
    fn new(place: Place, other: Place, port: u16) -> Self {
        Self::with_settings(place, other, json!({"port": port, "enabled": true}))
    }

    fn with_settings(place: Place, other: Place, settings: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        for (name, script) in [
            ("tailscale", TAILSCALE),
            ("systemctl", SYSTEMCTL),
            ("systemd-inhibit", HELPER),
            ("caffeinate", HELPER),
            ("claude", AGENT),
        ] {
            std::fs::write(bin.join(name), script).unwrap();
            let executable = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(bin.join(name), executable).unwrap();
        }
        std::fs::write(dir.path().join("phone.json"), settings.to_string()).unwrap();
        sees(&bin, place, other, true);
        let daemon = start(dir.path(), &[]);
        let window = Window::open(&dir.path().join("sock"));
        let mut laptop = Self {
            dir,
            place,
            daemon,
            window,
        };
        let tab = laptop.first_tab();
        laptop.ask(json!({"resize_tab": {"tab_id": tab, "cols": 120, "rows": 40}}));
        laptop.ask(json!({"set_window_focus": {"focused": true}}));
        laptop
    }

    fn ask(&mut self, request: Value) -> Value {
        self.window.ask(request)
    }

    fn state(&mut self) -> Value {
        self.ask(json!("get_state"))["state"].clone()
    }

    fn until(&mut self, what: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + PATIENCE;
        loop {
            let state = self.state();
            if ready(&state) {
                return state;
            }
            let name = self.place.name;
            assert!(Instant::now() < end, "timed out on {name}: {what}: {state}");
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn first_tab(&mut self) -> String {
        id(&self.state()["workspaces"][0]["tabs"][0])
    }

    /// The width of an own tab, and whether another laptop decides it.
    fn until_width(&mut self, tab: &str, cols: u64, on_laptop: bool) {
        self.until(&format!("{cols} columns"), |state| {
            let tab = find(state, tab);
            tab["size"]["cols"] == cols && (tab["on_laptop"] == true) == on_laptop
        });
    }

    fn kill(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }

    /// Runs again with what it had saved.
    fn start_again(&mut self) {
        self.start_as(&[]);
    }

    fn start_as(&mut self, arguments: &[&str]) {
        self.daemon = start(self.dir.path(), arguments);
        self.window = Window::open(&self.dir.path().join("sock"));
    }
}

impl Drop for Laptop {
    fn drop(&mut self) {
        self.kill();
    }
}

fn start(dir: &Path, arguments: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_tabmuxd"))
        .env_clear()
        .env("SHELL", "/bin/sh")
        .env("PS1", "$ ")
        .env("HOME", dir)
        .env("PATH", format!("{}/bin:/usr/bin:/bin", dir.display()))
        .env("TABMUX_SOCKET", dir.join("sock"))
        .env("TABMUX_DATA_DIR", dir)
        .env("TABMUX_CONFIG_DIR", dir)
        .args(arguments)
        .spawn()
        .unwrap()
}

/// What Tailscale says at `me`.
fn sees(bin: &Path, me: Place, other: Place, online: bool) {
    let name = |place: Place| format!("{}.example.ts.net.", place.name);
    let status = json!({
        "BackendState": "Running",
        "CurrentTailnet": {"MagicDNSEnabled": true},
        "Self": {"UserID": 7, "DNSName": name(me), "TailscaleIPs": [me.ip]},
        "Peer": {other.node: {
            "ID": other.node, "UserID": 7, "OS": "linux", "Online": online,
            "DNSName": name(other), "TailscaleIPs": [other.ip]
        }}
    });
    let whois = json!({
        "Node": {"StableID": other.node, "Name": name(other)},
        "UserProfile": {"ID": 7}
    });
    std::fs::write(bin.join("status.json"), status.to_string()).unwrap();
    std::fs::write(bin.join("whois.json"), whois.to_string()).unwrap();
}

fn id(of: &Value) -> String {
    of["id"].as_str().unwrap().into()
}

/// A tab, wherever it is.
fn find<'a>(state: &'a Value, tab: &str) -> &'a Value {
    let own = state["workspaces"].as_array().unwrap().iter();
    let laptops = state["laptops"].as_array().into_iter().flatten();
    let far = laptops.flat_map(|l| l["workspaces"].as_array().unwrap());
    let mut tabs = own
        .chain(far)
        .flat_map(|ws| ws["tabs"].as_array().unwrap().iter());
    tabs.find(|t| t["id"] == tab).unwrap_or(&Value::Null)
}

fn status(state: &Value) -> &Value {
    &state["laptops"][0]["status"]
}

fn strangers() -> (Laptop, Laptop) {
    let port = free_port();
    (Laptop::new(LINUX, MAC, port), Laptop::new(MAC, LINUX, port))
}

/// Two laptops that know each other.
fn friends() -> (Laptop, Laptop) {
    let (mut linux, mut mac) = strangers();
    connect(&mut linux, &mut mac);
    (linux, mac)
}

fn connect(linux: &mut Laptop, mac: &mut Laptop) {
    linux.until("the Mac is found", |s| {
        status(s) == "found" || status(s) == "asking"
    });
    linux.ask(json!({"connect_laptop": {"laptop_id": MAC.node}}));
    let request = mac.until("the question", |s| s["phone"]["requests"][0].is_object());
    let request = &request["phone"]["requests"][0];
    assert_eq!(
        (&request["name"], &request["laptop"]),
        (&json!("linux"), &json!(true))
    );
    let asking = linux.until("the number", |s| status(s) == "asking");
    assert_eq!(asking["laptops"][0]["code"], request["code"]);
    mac.ask(json!({"answer_phone": {"request_id": request["id"], "allow": true}}));
    for laptop in [linux, mac] {
        laptop.until("the connection", |s| {
            status(s) == "open" && s["laptops"][0]["workspaces"][0].is_object()
        });
    }
}

/// Selects the first tab of the other laptop and shows it, as the window does.
fn show_first(laptop: &mut Laptop, cols: u16) -> String {
    let state = laptop.state();
    let ws = &state["laptops"][0]["workspaces"][0];
    let tab = id(&ws["tabs"][0]);
    laptop.ask(json!({"select_tab": {"workspace_id": ws["id"], "tab_id": tab}}));
    show(laptop, &tab, cols);
    tab
}

fn show(laptop: &mut Laptop, tab: &str, cols: u16) {
    let before = laptop.window.pictures();
    laptop.ask(json!({"resize_tab": {"tab_id": tab, "cols": cols, "rows": 50}}));
    laptop.ask(json!({"attach_tab": {"tab_id": tab}}));
    let end = Instant::now() + PATIENCE;
    while laptop.window.pictures() == before {
        assert!(Instant::now() < end, "no picture of {tab}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn typed(laptop: &mut Laptop, tab: &str, text: &str) {
    laptop.ask(json!({"write_input": {"tab_id": tab, "data": text.as_bytes()}}));
}

#[test]
fn one_permission_counts_for_both() {
    let (mut linux, mut mac) = strangers();
    linux.until("the Mac is found", |s| status(s) == "found");
    let state = mac.until("Linux is found", |s| status(s) == "found");
    assert_eq!(state["laptops"][0]["name"], "linux");
    assert_eq!(state["laptops"][0]["workspaces"], json!([]));

    connect(&mut linux, &mut mac);
    let there = mac.state()["workspaces"][0].clone();
    let here = linux.state()["laptops"][0]["workspaces"][0].clone();
    assert_eq!(here["name"], there["name"]);
    assert_eq!(id(&here), format!("{}/{}", MAC.node, id(&there)));
    let (tab, own) = (&here["tabs"][0], &there["tabs"][0]);
    assert_eq!(id(tab), format!("{}/{}", MAC.node, id(own)));
    assert_eq!(tab["cwd"], own["cwd"]);

    // It is remembered, and no phone is connected just because a laptop is.
    let devices = mac.state()["phone"]["devices"].clone();
    assert_eq!(
        (&devices[0]["name"], &devices[0]["laptop"]),
        (&json!("linux"), &json!(true))
    );
    linux.ask(json!("save_session"));
    linux.kill();
    linux.start_again();
    linux.until("the Mac is back", |s| status(s) == "open");
}

#[test]
fn one_decides_whether_the_other_stays_awake() {
    let (mut linux, mut mac) = friends();
    let there =
        |when: &'static str| move |s: &Value| s["laptops"][0]["stays_awake"]["when"] == when;
    linux.until("what the Mac does", there("off"));
    let request = json!({"set_stay_awake": {"laptop_id": MAC.node, "when": "always"}});
    let answer = linux.ask(request);
    assert_eq!(answer["type"], "ok", "{answer}");
    assert!(there("always")(&linux.state()), "known with the answer");
    mac.until("awake", |s| s["phone"]["awake"] == true);
    assert_eq!(linux.state()["phone"]["stays_awake"]["when"], "off");

    mac.ask(json!({"set_stay_awake": {"when": "working"}}));
    linux.until("the change over there", there("working"));
}

/// A Mac always has a desktop.
#[cfg(target_os = "linux")]
#[test]
fn a_server_is_known_as_one() {
    let (mut linux, mut mac) = strangers();
    mac.kill();
    std::fs::write(mac.dir.path().join("no-desktop"), "").unwrap();
    mac.start_as(&["serve"]);
    linux.until("the server is found", |s| status(s) == "found");
    linux.ask(json!({"connect_laptop": {"laptop_id": MAC.node}}));
    // Somebody has to answer in a terminal there, so this counts already now.
    linux.until("the number", |s| {
        status(s) == "asking" && s["laptops"][0]["server"] == true
    });
    connect(&mut linux, &mut mac);
    let is_server = |state: &Value| {
        let (laptop, device) = (&state["laptops"][0], &state["phone"]["devices"][0]);
        (laptop["server"] == true, device["server"] == true)
    };
    assert_eq!(is_server(&linux.state()), (true, true));
    assert_eq!(is_server(&mac.state()), (false, false));

    // Also while it is away.
    mac.kill();
    linux.kill();
    linux.start_again();
    linux.until("both", |s| is_server(s) == (true, true));

    // With a desktop it is a laptop, whoever starts it.
    std::fs::remove_file(mac.dir.path().join("no-desktop")).unwrap();
    mac.start_as(&["serve"]);
    linux.until("the laptop", |s| {
        status(s) == "open" && is_server(s) == (false, false)
    });
}

#[test]
fn a_refused_laptop_can_ask_again() {
    let (mut linux, mut mac) = strangers();
    linux.until("the Mac is found", |s| status(s) == "found");
    linux.ask(json!({"connect_laptop": {"laptop_id": MAC.node}}));
    let state = mac.until("the question", |s| s["phone"]["requests"][0].is_object());
    let request = state["phone"]["requests"][0]["id"].clone();
    mac.ask(json!({"answer_phone": {"request_id": request, "allow": false}}));
    linux.until("the refusal", |s| status(s) == "found");
    assert_eq!(status(&mac.state()), "found");

    linux.ask(json!({"connect_laptop": {"laptop_id": MAC.node}}));
    mac.until("the question", |s| s["phone"]["requests"][0].is_object());
    linux.ask(json!({"stop_connecting": {"laptop_id": MAC.node}}));
    mac.until("no question", |s| s["phone"]["requests"] == json!([]));
    linux.until("the end of it", |s| status(s) == "found");
    connect(&mut linux, &mut mac);
}

#[test]
fn uses_a_terminal_on_the_other_laptop() {
    let (mut linux, mut mac) = friends();
    let own = mac.first_tab();
    typed(&mut mac, &own, "echo before-$((40 + 2))\r");
    mac.until("the output", |_| true);
    std::thread::sleep(Duration::from_millis(300));

    let far = show_first(&mut linux, 150);
    linux.window.sees(&far, "before-42");
    let state = linux.state();
    let selected = state["active_workspace_id"].as_str().unwrap();
    assert!(selected.starts_with(MAC.node), "{selected}");
    // Its size is that of the screen used last, even if that is larger.
    mac.until_width(&own, 150, true);
    linux.until("its own size", |s| {
        let tab = find(s, &far);
        tab["size"]["cols"] == 150 && tab["on_phone"] != true
    });
    typed(&mut linux, &far, "stty size; echo typed-$((6 * 7))\r");
    linux.window.sees(&far, "typed-42");
    linux.window.sees(&far, "50 150");
    linux.ask(json!({"resize_tab": {"tab_id": far, "cols": 140, "rows": 50}}));
    mac.until_width(&own, 140, true);

    // Somebody goes on at the Mac.
    mac.ask(json!({"use_tab_here": {"tab_id": own}}));
    mac.until_width(&own, 120, false);
    linux.until("the size of the Mac", |s| {
        let tab = find(s, &far);
        tab["size"]["cols"] == 120 && tab["on_phone"] == true && tab["on_laptop"] == true
    });
    // The window changes its size, but nobody uses it.
    linux.ask(json!({"resize_tab": {"tab_id": far, "cols": 130, "rows": 50}}));
    std::thread::sleep(Duration::from_millis(300));
    mac.until_width(&own, 120, false);
    linux.ask(json!({"use_tab_here": {"tab_id": far}}));
    mac.until_width(&own, 130, true);
    // Or goes to the tab there.
    let ws = id(&mac.state()["workspaces"][0]);
    mac.ask(json!({"select_tab": {"workspace_id": ws, "tab_id": own}}));
    mac.until_width(&own, 120, false);

    // What is shown here changes nothing there.
    assert_eq!(id(&mac.state()["workspaces"][0]["tabs"][0]), own);
    let first = id(&linux.state()["workspaces"][0]);
    linux.ask(json!({"select_workspace": {"workspace_id": first}}));
    assert_eq!(linux.state()["active_workspace_id"], first);
}

/// Longer than one message may be, and typed in one go with what follows.
#[test]
fn a_long_paste_arrives_complete_and_in_order() {
    let (mut linux, _mac) = friends();
    let far = show_first(&mut linux, 100);
    typed(
        &mut linux,
        &far,
        "stty -echo -icanon; head -c 300000 | cksum; stty sane\r",
    );
    std::thread::sleep(Duration::from_millis(700));
    let text: String = (0..60000).map(|i| format!("{i:05}")).collect();
    for part in text.as_bytes().chunks(170_000) {
        linux.ask(json!({"write_input": {"tab_id": far, "data": part}}));
    }
    let mut sum = Command::new("cksum")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    sum.stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let sum = String::from_utf8(sum.wait_with_output().unwrap().stdout).unwrap();
    linux.window.sees(&far, sum.trim());
}

#[test]
fn opens_renames_and_closes_there() {
    let (mut linux, mut mac) = friends();
    let ws = linux.state()["laptops"][0]["workspaces"][0]["id"].clone();
    let made = linux.ask(json!({"create_tab": {"workspace_id": ws, "name": null, "cwd": null}}));
    assert_eq!(made["type"], "tab_created", "{made}");
    let tab = id(&made["tab"]);
    let state = linux.state();
    assert_eq!(state["active_workspace_id"], ws);
    assert_eq!(state["laptops"][0]["workspaces"][0]["active_tab_id"], tab);
    let there = mac.state()["workspaces"][0].clone();
    assert_eq!(there["tabs"].as_array().unwrap().len(), 2);
    assert_ne!(
        there["active_tab_id"], there["tabs"][1]["id"],
        "stays selected"
    );

    let agent = linux.ask(json!({"create_tab": {"workspace_id": ws, "agent": "claude"}}));
    let agent = id(&agent["tab"]);
    show(&mut linux, &agent, 120);
    linux.window.sees(&agent, "started");
    linux.ask(json!({"close_tab": {"tab_id": agent}}));

    assert_eq!(
        linux.ask(json!({"rename_tab": {"tab_id": tab, "name": "tests"}}))["type"],
        "ok"
    );
    assert_eq!(
        linux.ask(json!({"rename_workspace": {"workspace_id": ws, "name": "widget"}}))["type"],
        "ok"
    );
    let there = mac.state()["workspaces"][0].clone();
    assert_eq!(
        (&there["name"], &there["tabs"][1]["name"]),
        (&json!("widget"), &json!("tests"))
    );
    linux.until("the new names", |s| {
        s["laptops"][0]["workspaces"][0]["name"] == "widget" && find(s, &tab)["name"] == "tests"
    });

    // A folder there becomes a workspace.
    std::fs::create_dir_all(mac.dir.path().join("dev/photos")).unwrap();
    let dev = mac.dir.path().join("dev").to_str().unwrap().to_string();
    let listed = linux.ask(json!({"list_folder": {"laptop_id": MAC.node, "path": dev}}));
    assert_eq!(listed["folder"]["folders"], json!(["photos"]), "{listed}");
    let photos = format!("{dev}/photos");
    let made = linux.ask(json!({"create_workspace": {
        "laptop_id": MAC.node, "name": null, "cwd": photos
    }}));
    assert_eq!(made["type"], "workspace_created", "{made}");
    let new = made["workspace"]["id"].clone();
    assert_eq!(made["workspace"]["name"], "photos");
    assert_eq!(linux.state()["active_workspace_id"], new);
    let gone = linux.ask(json!({"list_folder": {"laptop_id": MAC.node, "path": "/not/there"}}));
    assert_eq!(gone["type"], "error");

    assert_eq!(
        linux.ask(json!({"close_workspace": {"workspace_id": new}}))["type"],
        "ok"
    );
    let state = linux.until("one workspace", |s| {
        s["laptops"][0]["workspaces"].as_array().unwrap().len() == 1
    });
    assert_eq!(state["active_workspace_id"], ws, "the next one there");
    assert_eq!(
        linux.ask(json!({"close_tab": {"tab_id": tab}}))["type"],
        "ok"
    );
    linux.until("one tab", |s| find(s, &tab).is_null());
    assert_eq!(
        mac.state()["workspaces"][0]["tabs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// The names of the tabs there, by workspace.
fn names(workspaces: &Value) -> Value {
    let tabs = |ws: &Value| {
        let tabs = ws["tabs"].as_array().unwrap().iter();
        tabs.map(|t| t["name"].clone()).collect::<Value>()
    };
    let all = workspaces.as_array().unwrap().iter();
    all.map(tabs).collect()
}

#[test]
fn pins_and_moves_tabs_there() {
    let (mut linux, mut mac) = friends();
    let there = |s: &Value| s["laptops"][0]["workspaces"].clone();
    assert_eq!(linux.state()["laptops"][0]["arranges_tabs"], true);
    let one = there(&linux.state())[0].clone();
    linux.ask(json!({"rename_tab": {"tab_id": one["tabs"][0]["id"], "name": "a"}}));
    let create = json!({"create_tab": {"workspace_id": one["id"], "name": "b", "cwd": null}});
    let b = id(&linux.ask(create)["tab"]);
    let dir = mac.dir.path().to_str().unwrap().to_string();
    let request = json!({"laptop_id": MAC.node, "name": null, "cwd": dir});
    let two = linux.ask(json!({"create_workspace": request}))["workspace"].clone();
    linux.ask(json!({"rename_tab": {"tab_id": two["tabs"][0]["id"], "name": "c"}}));

    let pin = json!({"pin_tab": {"tab_id": b, "rank": 1_800_000_000_000_000u64}});
    assert_eq!(linux.ask(pin)["type"], "ok");
    let own = b.split_once('/').unwrap().1;
    for (laptop, tab) in [(&mut linux, b.as_str()), (&mut mac, own)] {
        let state = laptop.state();
        assert_eq!(find(&state, tab)["pinned"], 1_800_000_000_000_000u64);
    }
    mac.ask(json!({"pin_tab": {"tab_id": own, "rank": null}}));
    linux.until("no pin", |s| find(s, &b)["pinned"].is_null());

    // The view goes along with the tab it shows.
    linux.ask(json!({"select_tab": {"workspace_id": one["id"], "tab_id": b}}));
    let before = id(&two["tabs"][0]);
    let request = json!({"tab_id": b, "workspace_id": two["id"], "before": before});
    let answer = linux.ask(json!({"move_tab": request}));
    assert_eq!(answer["type"], "ok", "{answer}");
    let state = linux.state();
    assert_eq!(names(&there(&state)), json!([["a"], ["b", "c"]]));
    assert_eq!(state["active_workspace_id"], two["id"]);
    assert_eq!(there(&state)[1]["active_tab_id"], b);

    // Also if somebody moves it there, and its workspace closes.
    let ids = |ws: &Value| id(ws).split_once('/').unwrap().1.to_string();
    for tab in [&b, &before] {
        linux.ask(json!({"select_tab": {"workspace_id": two["id"], "tab_id": tab}}));
        let request = json!({"tab_id": tab.split_once('/').unwrap().1, "workspace_id": ids(&one)});
        mac.ask(json!({"move_tab": request}));
        let state = linux.until("the move", |s| s["active_workspace_id"] == one["id"]);
        assert_eq!(there(&state)[0]["active_tab_id"], **tab);
    }
    assert_eq!(names(&there(&linux.state())), json!([["a", "b", "c"]]));

    // What is not on the screen moves without the view.
    linux.ask(json!({"create_workspace": {"laptop_id": MAC.node, "name": null, "cwd": dir}}));
    let state = linux.state();
    let three = there(&state)[1].clone();
    assert_eq!(state["active_workspace_id"], three["id"]);
    linux.ask(json!({"move_tab": {"tab_id": b, "workspace_id": three["id"]}}));
    let state = linux.state();
    assert_eq!(names(&there(&state)), json!([["a", "c"], ["shell", "b"]]));
    let active = there(&state)[1]["active_tab_id"].clone();
    assert_eq!(active, three["tabs"][0]["id"]);

    // A running program cannot go to another computer.
    let here = linux.state()["workspaces"][0].clone();
    for (tab, to) in [(b.clone(), &here), (id(&here["tabs"][0]), &one)] {
        let answer = linux.ask(json!({"move_tab": {"tab_id": tab, "workspace_id": to["id"]}}));
        let message = "A tab stays on the computer it runs on.";
        assert_eq!(answer["message"], message, "{answer}");
    }
}

#[test]
fn restarts_a_shell_that_has_ended() {
    let (mut linux, _mac) = friends();
    let far = show_first(&mut linux, 100);
    typed(&mut linux, &far, "exit 3\r");
    linux.until("the end", |s| find(s, &far)["exited_code"] == 3);
    assert_eq!(
        linux.ask(json!({"restart_tab": {"tab_id": far}}))["type"],
        "ok"
    );
    linux.until("a new shell", |s| find(s, &far)["exited_code"].is_null());
    typed(&mut linux, &far, "echo again-$((40 + 2))\r");
    linux.window.sees(&far, "again-42");
}

#[test]
fn a_laptop_that_is_gone_is_greyed_out_and_comes_back() {
    let (mut linux, mut mac) = friends();
    let far = show_first(&mut linux, 150);
    mac.ask(json!("save_session"));
    mac.kill();
    let state = linux.until("the Mac is gone", |s| status(s) == "closed");
    assert_eq!(
        id(&find(&state, &far).clone()),
        far,
        "what it had is still listed"
    );
    // Nobody types for later.
    typed(&mut linux, &far, "echo late\r");
    let answer = linux.ask(json!({"rename_tab": {"tab_id": far, "name": "x"}}));
    assert_eq!(answer["type"], "error");

    let pictures = linux.window.pictures();
    mac.start_again();
    linux.until("the Mac is back", |s| status(s) == "open");
    let end = Instant::now() + PATIENCE;
    while linux.window.pictures() == pictures {
        assert!(Instant::now() < end, "the terminal did not load again");
        std::thread::sleep(Duration::from_millis(20));
    }
    typed(&mut linux, &far, "echo now-$((40 + 2))\r");
    linux.window.sees(&far, "now-42");
    assert!(!linux.window.text(&far).contains("late"));
    let own = mac.first_tab();
    mac.until_width(&own, 150, true);
}

#[test]
fn hears_about_a_new_size_while_its_window_is_in_the_back() {
    let (mut linux, mut mac) = friends();
    let own = mac.first_tab();
    let far = show_first(&mut linux, 150);
    mac.until_width(&own, 150, true);
    linux.ask(json!({"set_window_focus": {"focused": false}}));
    mac.ask(json!({"use_tab_here": {"tab_id": own}}));
    mac.until_width(&own, 120, false);
    linux.until("the size of the Mac", |s| {
        find(s, &far)["size"]["cols"] == 120
    });
    std::thread::sleep(Duration::from_millis(300));
    mac.ask(json!({"resize_tab": {"tab_id": own, "cols": 133, "rows": 40}}));
    linux.until("its new size", |s| find(s, &far)["size"]["cols"] == 133);
}

/// Somebody works at the Mac, and nobody at Linux.
#[test]
fn a_tab_that_is_shown_because_another_was_closed_keeps_its_size() {
    let (mut linux, mut mac) = friends();
    let ws = id(&mac.state()["workspaces"][0]);
    let first = mac.first_tab();
    let made = mac.ask(json!({"create_tab": {"workspace_id": ws, "name": null, "cwd": null}}));
    let second = id(&made["tab"]);
    mac.ask(json!({"resize_tab": {"tab_id": second, "cols": 120, "rows": 40}}));
    let far = format!("{}/{second}", MAC.node);
    linux.until("both tabs", |s| !find(s, &far).is_null());
    show_first(&mut linux, 150);
    mac.until_width(&first, 150, true);

    mac.ask(json!({"close_tab": {"tab_id": first}}));
    linux.until("the tab beside it", |s| {
        s["laptops"][0]["workspaces"][0]["active_tab_id"] == far.as_str()
    });
    show(&mut linux, &far, 150);
    std::thread::sleep(Duration::from_millis(300));
    mac.until_width(&second, 120, false);
    linux.ask(json!({"use_tab_here": {"tab_id": far}}));
    mac.until_width(&second, 150, true);

    // Whoever closes a tab at Linux goes on there with the next one.
    let made = mac.ask(json!({"create_tab": {"workspace_id": ws, "name": null, "cwd": null}}));
    let third = id(&made["tab"]);
    mac.ask(json!({"resize_tab": {"tab_id": third, "cols": 120, "rows": 40}}));
    let next = format!("{}/{third}", MAC.node);
    linux.until("the third tab", |s| !find(s, &next).is_null());
    linux.ask(json!({"close_tab": {"tab_id": far}}));
    show(&mut linux, &next, 150);
    mac.until_width(&third, 150, true);
}

#[test]
fn what_is_typed_while_a_terminal_still_loads_is_not_lost() {
    let (mut linux, _mac) = friends();
    let ws = linux.state()["laptops"][0]["workspaces"][0].clone();
    let far = id(&ws["tabs"][0]);
    linux.ask(json!({"select_tab": {"workspace_id": ws["id"], "tab_id": far}}));
    linux.ask(json!({"resize_tab": {"tab_id": far, "cols": 100, "rows": 40}}));
    // Without waiting for the answers, because the connection takes no time here.
    linux.window.send(json!({"attach_tab": {"tab_id": far}}));
    for part in ["echo at-", "once-$((40", " + 2))\r"] {
        let keys = json!({"tab_id": far, "data": part.as_bytes()});
        linux.window.send(json!({"write_input": keys}));
    }
    linux.window.sees(&far, "at-once-42");
}

/// Until then its output is drawn for the size it had.
#[test]
fn a_terminal_has_the_size_of_this_window_once_the_other_laptop_says_so() {
    let (mut linux, mut mac) = friends();
    let own = mac.first_tab();
    let far = show_first(&mut linux, 150);
    mac.until_width(&own, 150, true);
    mac.ask(json!({"use_tab_here": {"tab_id": own}}));
    linux.until("the size of the Mac", |s| find(s, &far)["on_phone"] == true);
    linux.window.send(json!({"use_tab_here": {"tab_id": far}}));
    let state = linux.until("its own size", |s| find(s, &far)["on_phone"] != true);
    assert_eq!(find(&state, &far)["size"]["cols"], 150);
}

/// Something else than a current tabmux at the place of the Mac.
fn linux_and(answers: impl Fn(&mut std::net::TcpStream) + Send + 'static, known: bool) -> Laptop {
    let port = free_port();
    let listener = TcpListener::bind((Ipv6Addr::LOCALHOST, port)).unwrap();
    std::thread::spawn(move || {
        // Dropped ones would be closed.
        let mut open = Vec::new();
        for mut stream in listener.incoming().map_while(Result::ok) {
            answers(&mut stream);
            open.push(stream);
        }
    });
    let keys = match known {
        true => json!([{"node": MAC.node, "token": "x"}]),
        false => json!([]),
    };
    Laptop::with_settings(
        LINUX,
        MAC,
        json!({"port": port, "enabled": true, "keys": keys}),
    )
}

#[test]
fn a_laptop_with_an_older_version_says_so() {
    let answers = |stream: &mut std::net::TcpStream| {
        let mut request = [0; 1024];
        let _ = stream.read(&mut request);
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
    };
    let mut linux = linux_and(answers, false);
    linux.until("the older version", |s| status(s) == "too_old");
}

#[test]
fn a_laptop_that_does_not_answer_is_asleep() {
    let mut linux = linux_and(|_| {}, true);
    linux.until("the first try", |s| status(s) == "connecting");
    linux.until("the sleep", |s| status(s) == "asleep");
}

#[test]
fn the_width_goes_back_when_the_other_window_closes() {
    let (mut linux, mut mac) = friends();
    let own = mac.first_tab();
    show_first(&mut linux, 150);
    mac.until_width(&own, 150, true);
    // As with a live restart: `tabmuxd` stays, and a new window comes.
    linux
        .window
        .stream
        .shutdown(std::net::Shutdown::Both)
        .unwrap();
    linux.window = Window::open(&linux.dir.path().join("sock"));
    mac.until_width(&own, 120, false);
    let tab = format!("{}/{own}", MAC.node);
    show(&mut linux, &tab, 110);
    mac.until_width(&own, 110, true);
}

#[test]
fn results_count_as_seen_where_they_are_on_the_screen() {
    let (mut linux, mut mac) = friends();
    let finished = |state: &Value, tab: &str| find(state, tab)["attention"]["reason"] == "finished";
    // The Mac's window is in the back, so the mark stays until somebody looks.
    mac.ask(json!({"set_window_focus": {"focused": false}}));
    let own = mac.first_tab();
    let report = "printf '\\033]7501;state=done\\007'\r";
    typed(&mut mac, &own, report);
    mac.until("the mark", |s| finished(s, &own));
    let far = format!("{}/{own}", MAC.node);
    linux.until("the mark here too", |s| finished(s, &far));

    // On the screen, but the window is in the back.
    linux.ask(json!({"set_window_focus": {"focused": false}}));
    show_first(&mut linux, 120);
    std::thread::sleep(Duration::from_millis(500));
    assert!(finished(&mac.state(), &own));
    linux.ask(json!({"set_window_focus": {"focused": true}}));
    mac.until("no mark", |s| !finished(s, &own));

    // A tab of Linux is not on the screen meanwhile, although it is still selected there.
    let here = linux.first_tab();
    typed(&mut linux, &here, report);
    linux.until("a mark on Linux", |s| finished(s, &here));
    let ws = id(&linux.state()["workspaces"][0]);
    linux.ask(json!({"select_workspace": {"workspace_id": ws}}));
    linux.until("no mark on Linux", |s| !finished(s, &here));

    // "Running the tests"
    let report = "printf '\\033]7501;state=working:msg=UnVubmluZyB0aGUgdGVzdHM=\\007'; sleep 60\r";
    typed(&mut mac, &own, report);
    linux.until("what it is doing", |s| {
        let tab = find(s, &far);
        tab["working"] == true && tab["doing"] == "Running the tests"
    });
}

#[test]
fn both_forget_each_other() {
    let (mut linux, mut mac) = friends();
    show_first(&mut linux, 120);
    linux.ask(json!({"forget_laptop": {"laptop_id": MAC.node}}));
    let state = linux.until("only found", |s| status(s) == "found");
    assert_eq!(state["laptops"][0]["workspaces"], json!([]));
    assert_eq!(state["phone"]["devices"], json!([]));
    let own = id(&state["workspaces"][0]);
    assert_eq!(state["active_workspace_id"], own);
    let state = mac.until("forgotten too", |s| status(s) == "found");
    assert_eq!(state["phone"]["devices"], json!([]));
    connect(&mut linux, &mut mac);
}

#[test]
fn browsers_and_strangers_cannot_use_the_way_for_laptops() {
    let mac = Laptop::new(MAC, LINUX, free_port());
    let settings = std::fs::read(mac.dir.path().join("phone.json")).unwrap();
    let settings: Value = serde_json::from_slice(&settings).unwrap();
    let port = settings["port"].as_u64().unwrap() as u16;
    let ask = |extra: &str| {
        let end = Instant::now() + PATIENCE;
        let mut stream = loop {
            match std::net::TcpStream::connect((Ipv6Addr::LOCALHOST, port)) {
                Ok(stream) => break stream,
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
            assert!(Instant::now() < end, "the server did not start");
        };
        let request = format!(
            "GET /laptop HTTP/1.1\r\nHost: macbook:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{extra}\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = [0; 12];
        stream.read_exact(&mut answer).unwrap();
        String::from_utf8_lossy(&answer).into_owned()
    };
    assert_eq!(ask(""), "HTTP/1.1 101");
    let own = format!("Origin: http://macbook:{port}\r\n");
    assert_eq!(ask(&own), "HTTP/1.1 403", "a page, even an own one");
}

/// What a program on this computer gets from an address.
fn load(url: &str) -> String {
    let (host, path) = url
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut stream = std::net::TcpStream::connect(host).unwrap();
    let request = format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn shows_a_file_of_the_other_laptop() {
    let (mut linux, mut mac) = friends();
    let state = linux.until("files", |s| s["laptops"][0]["shows_files"] == true);
    std::fs::create_dir(mac.dir.path().join("site")).unwrap();
    let page = mac.dir.path().join("site/index.html");
    std::fs::write(&page, "<h1>Design</h1>").unwrap();
    let page = page.canonicalize().unwrap();
    let home = mac.dir.path().to_str().unwrap().to_string();

    let names = json!(["site/index.html:3", "gone.md"]);
    let question = json!({"find_files": {"laptop_id": MAC.node, "folder": home, "names": names}});
    let found = linux.ask(question);
    let file = json!({
        "raw": "site/index.html:3", "canonical_path": page, "file_name": "index.html", "kind": "html"
    });
    assert_eq!(found, json!({"type": "files", "files": [file]}));

    // It opens beside the terminal there, without changing what is selected there.
    let terminal = mac.first_tab();
    let far = |id: &str| format!("{}/{id}", MAC.node);
    let there = id(&mac.state()["workspaces"][0]);
    mac.ask(json!({"create_tab": {"workspace_id": there}}));
    let selected = mac.state()["workspaces"][0]["active_tab_id"].clone();
    let workspace = id(&state["laptops"][0]["workspaces"][0]);
    let open = json!({"open_preview_tab": {
        "workspace_id": workspace, "source_tab_id": far(&terminal),
        "file_path": page, "kind": "html", "name": "index.html"
    }});
    let opened = linux.ask(open.clone());
    assert_eq!(
        (&opened["type"], &opened["workspace_id"]),
        (&json!("tab_created"), &json!(workspace))
    );
    let tab = &opened["tab"];
    assert_eq!(
        (&tab["kind"], &tab["file_path"], &tab["name"]),
        (&json!("html"), &json!(page), &json!("index.html"))
    );
    let there = mac.state()["workspaces"][0].clone();
    assert_eq!(
        (id(&there["tabs"][0]), far(&id(&there["tabs"][1]))),
        (terminal, id(tab))
    );
    assert_eq!(there["active_tab_id"], selected);
    let here = linux.state();
    assert_eq!(here["active_workspace_id"], json!(workspace));
    assert_eq!(
        here["laptops"][0]["workspaces"][0]["active_tab_id"],
        tab["id"]
    );
    // The same file does not open twice.
    assert_eq!(linux.ask(open)["tab"]["id"], tab["id"]);
    let listed = linux.ask(json!({"list_files": {"workspace_id": workspace}}));
    assert_eq!(listed["type"], "listed_files", "{listed}");
    let (count, first) = (
        listed["files"].as_array().unwrap().len(),
        &listed["files"][0],
    );
    assert_eq!(
        (count, &first["path"], &first["opened"]),
        (1, &json!(page), &json!(true))
    );

    let get = json!({"get_file": {"laptop_id": MAC.node, "path": page}});
    let file = linux.ask(get.clone())["file"].clone();
    assert_eq!(
        (&file["name"], &file["kind"], &file["path"]),
        (&json!("index.html"), &json!("html"), &json!(page))
    );
    let url = file["url"].as_str().unwrap();
    assert!(load(&format!("{url}?raw")).ends_with("\r\n\r\n<h1>Design</h1>"));
    assert_eq!(linux.ask(get.clone())["file"], file);
    let changed = std::fs::File::options().write(true).open(&page).unwrap();
    changed
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    assert!(linux.ask(get)["file"]["version"].as_u64() > file["version"].as_u64());

    linux.ask(json!({"close_tab": {"tab_id": tab["id"]}}));
    let tab = id(tab);
    mac.until("the tab is gone", |s| {
        s["workspaces"][0]["tabs"].as_array().unwrap().len() == 2
    });
    linux.until("the tab is gone", |s| find(s, &tab).is_null());
    let gone = linux.ask(json!({"get_file": {"laptop_id": MAC.node, "path": "/gone.md"}}));
    assert_eq!(
        gone,
        json!({"type": "error", "message": "gone.md was not found."})
    );
}

#[test]
fn shows_an_image_of_the_other_laptop() {
    let (mut linux, mut mac) = friends();
    let own = linux.state();
    assert_eq!(own["supports_images"], true);
    assert_eq!(own["supports_file_lists"], true);
    assert!(!own["computer"].as_str().unwrap().is_empty());
    let state = linux.until("files", |s| s["laptops"][0]["shows_files"] == true);
    let image = mac.dir.path().join("chart.png");
    std::fs::write(&image, "\u{89}PNG").unwrap();
    let image = image.canonicalize().unwrap();
    let home = mac.dir.path().to_str().unwrap().to_string();
    let question =
        json!({"find_files": {"laptop_id": MAC.node, "folder": home, "names": ["chart.png"]}});
    assert_eq!(linux.ask(question)["files"][0]["kind"], "image");
    let workspace = id(&state["laptops"][0]["workspaces"][0]);
    let opened = linux.ask(json!({"open_preview_tab": {
        "workspace_id": workspace, "file_path": image, "kind": "image", "name": "chart.png"
    }}));
    assert_eq!(opened["tab"]["kind"], "image", "{opened}");
    let there = mac.state()["workspaces"][0]["tabs"][1].clone();
    assert_eq!(
        (&there["kind"], &there["file_path"]),
        (&json!("image"), &json!(image))
    );
    let file = linux.ask(json!({"get_file": {"laptop_id": MAC.node, "path": image}}));
    assert_eq!(file["file"]["kind"], "image");
    let sent = load(file["file"]["url"].as_str().unwrap());
    assert!(sent.contains("Content-Type: image/png\r\n"), "{sent}");
    assert!(sent.ends_with("\r\n\r\n\u{89}PNG"), "{sent}");
}
