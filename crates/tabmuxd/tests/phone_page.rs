//! The phone page from the outside: a real `tabmuxd`, a stand-in for the `tailscale`
//! program, and clients that talk like the page does.
mod common;

use common::{ask, connect, PATIENCE};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

/// Answers from two files, so that tests can change what it says.
const TAILSCALE: &str = r#"#!/bin/sh
case "$1" in
  status) cat "$(dirname "$0")/status.json" ;;
  whois) cat "$(dirname "$0")/whois.json" ;;
esac
"#;

/// Stands in for an agent and shows how it was started.
const AGENT: &str = r#"#!/bin/sh
printf '%s in %s: [%s]\n' "$(basename "$0")" "$(basename "$PWD")" "$*"
exec sleep 60
"#;

struct Laptop {
    dir: tempfile::TempDir,
    daemon: Child,
    window: UnixStream,
    port: u16,
    tab: String,
}

impl Laptop {
    /// A laptop where the phone page is still switched off.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let port = common::free_port();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        for (name, script) in [("tailscale", TAILSCALE), ("claude", AGENT), ("agy", AGENT)] {
            std::fs::write(bin.join(name), script).unwrap();
            let executable = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(bin.join(name), executable).unwrap();
        }
        std::fs::write(
            dir.path().join("phone.json"),
            json!({"port": port}).to_string(),
        )
        .unwrap();
        let socket = dir.path().join("sock");
        let daemon = Command::new(env!("CARGO_BIN_EXE_tabmuxd"))
            .env_clear()
            .env("SHELL", "/bin/sh")
            .env("PS1", "$ ")
            .env("HOME", dir.path())
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("TABMUX_SOCKET", &socket)
            .env("TABMUX_DATA_DIR", dir.path())
            .env("TABMUX_CONFIG_DIR", dir.path())
            .spawn()
            .unwrap();
        let window = connect(&socket);
        let mut laptop = Self {
            dir,
            daemon,
            window,
            port,
            tab: String::new(),
        };
        laptop.tailscale("status", json!({
            "BackendState": "Running",
            "CurrentTailnet": {"MagicDNSEnabled": true},
            "Self": {"UserID": 7, "DNSName": "laptop.example.ts.net.", "TailscaleIPs": ["127.0.0.1"]}
        }));
        laptop.whois(7, "n1", "my-phone");
        let tab = laptop.tabs().remove(0);
        laptop.tab = tab["id"].as_str().unwrap().into();
        laptop.ask(json!({"resize_tab": {"tab_id": laptop.tab, "cols": 120, "rows": 40}}));
        laptop
    }

    /// What the window lists: names, and whether they were opened last.
    fn files(&mut self, workspace: &Value) -> Vec<(String, bool)> {
        let answer = self.ask(json!({"list_files": {"workspace_id": workspace}}));
        assert_eq!(answer["type"], "listed_files", "{answer}");
        let files = answer["files"].as_array().unwrap().iter();
        files
            .map(|f| (f["name"].as_str().unwrap().into(), f["opened"] == true))
            .collect()
    }

    fn switched_on() -> Self {
        let mut laptop = Self::new();
        laptop.ask(json!({"set_phone": {"enabled": true}}));
        laptop.until("the page is up", |phone| phone["addresses"][0].is_string());
        laptop
    }

    fn tailscale(&self, what: &str, says: Value) {
        let bin = self.dir.path().join("bin");
        std::fs::write(bin.join("new"), says.to_string()).unwrap();
        std::fs::rename(bin.join("new"), bin.join(format!("{what}.json"))).unwrap();
    }

    fn whois(&self, user: u64, node: &str, name: &str) {
        self.tailscale(
            "whois",
            json!({
                "Node": {"StableID": node, "Name": format!("{name}.example.ts.net.")},
                "UserProfile": {"ID": user}
            }),
        );
    }

    fn ask(&mut self, request: Value) -> Value {
        ask(&mut self.window, request)
    }

    fn state(&mut self) -> Value {
        self.ask(json!("get_state"))["state"].clone()
    }

    fn tabs(&mut self) -> Vec<Value> {
        self.state()["workspaces"][0]["tabs"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn until(&mut self, what: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + PATIENCE;
        loop {
            let phone = self.state()["phone"].clone();
            if ready(&phone) {
                return phone;
            }
            assert!(Instant::now() < end, "timed out: {what}: {phone}");
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    /// The columns of the first tab, and whether a phone decided them.
    fn width(&mut self) -> (u64, bool) {
        let tab = self.tabs().remove(0);
        (
            tab["size"]["cols"].as_u64().unwrap(),
            tab["on_phone"] == true,
        )
    }

    fn until_width(&mut self, cols: u64, on_phone: bool) {
        let end = Instant::now() + PATIENCE;
        while self.width() != (cols, on_phone) {
            assert!(Instant::now() < end, "{cols}: {:?}", self.width());
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn saved(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    async fn get(&self, path: &str, host: &str) -> String {
        self.get_from(path, host, None).await
    }

    /// `origin` is the page that asks.
    async fn get_from(&self, path: &str, host: &str, origin: Option<&str>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let origin = origin
            .map(|o| format!("Origin: {o}\r\n"))
            .unwrap_or_default();
        let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{origin}\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.unwrap();
        String::from_utf8_lossy(&answer).into_owned()
    }

    /// Adds other devices to the Tailscale network.
    fn others(&self, peers: Value) {
        self.tailscale("status", json!({
            "BackendState": "Running",
            "CurrentTailnet": {"MagicDNSEnabled": true},
            "Self": {"UserID": 7, "DNSName": "laptop.example.ts.net.", "TailscaleIPs": ["127.0.0.1"]},
            "Peer": peers
        }));
    }

    /// Writes a file in the home folder, saved this many seconds ago.
    fn write(&self, name: &str, content: &str, age: u64) {
        let path = self.saved(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        let time = std::time::SystemTime::now() - Duration::from_secs(age);
        file.set_modified(time).unwrap();
    }

    async fn dial(&self, origin: &str) -> Option<Page> {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).await.ok()?;
        let request = tokio_tungstenite::tungstenite::http::Request::builder()
            .uri("/ws")
            .header("Host", format!("laptop:{}", self.port))
            .header("Origin", origin)
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
            .uri(format!("ws://laptop:{}/ws", self.port))
            .body(())
            .unwrap();
        let (socket, _) = tokio_tungstenite::client_async(request, stream)
            .await
            .ok()?;
        Some(Page {
            socket,
            screen: Vec::new(),
        })
    }

    async fn page(&self) -> Page {
        let origin = format!("http://laptop:{}", self.port);
        self.dial(&origin).await.expect("a connection")
    }

    /// A phone that was allowed, with its token.
    async fn allowed(&mut self) -> (Page, String) {
        let mut page = self.page().await;
        page.say(json!({"type": "hello"})).await;
        page.hears("compare").await;
        let phone = self.until("a request", |p| p["requests"][0].is_object());
        let id = &phone["requests"][0]["id"];
        self.ask(json!({"answer_phone": {"request_id": id, "allow": true}}));
        let token = page.hears("allowed").await["token"]
            .as_str()
            .unwrap()
            .to_string();
        page.hears("state").await;
        (page, token)
    }

    async fn back(&self, token: &str) -> Page {
        let mut page = self.page().await;
        page.say(json!({"type": "hello", "token": token})).await;
        page.hears("state").await;
        page
    }
}

impl Drop for Laptop {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

struct Page {
    socket: WebSocketStream<TcpStream>,
    screen: Vec<u8>,
}

impl Page {
    async fn say(&mut self, message: Value) {
        let text = Message::text(message.to_string());
        self.socket.send(text).await.unwrap();
    }

    /// The next message, or nothing once the connection has ended.
    async fn next(&mut self) -> Option<Value> {
        loop {
            match self.socket.next().await?.ok()? {
                Message::Text(text) => {
                    let message: Value = serde_json::from_str(text.as_str()).unwrap();
                    if message["type"] == "tick" {
                        self.say(json!({"type": "tick"})).await;
                    }
                    return Some(message);
                }
                Message::Binary(bytes) => {
                    self.screen.extend_from_slice(&bytes);
                    return Some(json!({"type": "output"}));
                }
                Message::Close(_) => return None,
                _ => {}
            }
        }
    }

    async fn hears(&mut self, what: &str) -> Value {
        self.hears_that(what, |_| true).await
    }

    async fn hears_that(&mut self, what: &str, fits: impl Fn(&Value) -> bool) -> Value {
        let listen = async {
            loop {
                let message = self
                    .next()
                    .await
                    .unwrap_or_else(|| panic!("ended before {what}"));
                if message["type"] == what && fits(&message) {
                    return message;
                }
            }
        };
        let heard = timeout(PATIENCE, listen).await;
        heard.unwrap_or_else(|_| panic!("timed out: {what}"))
    }

    async fn ends(&mut self) {
        let listen = async { while self.next().await.is_some() {} };
        timeout(PATIENCE, listen)
            .await
            .expect("the connection to end");
    }

    async fn sees(&mut self, text: &str) {
        let listen = async {
            while !String::from_utf8_lossy(&self.screen).contains(text) {
                assert!(self.next().await.is_some(), "ended before {text}");
            }
        };
        let seen = timeout(PATIENCE, listen).await;
        assert!(
            seen.is_ok(),
            "{text} in {:?}",
            String::from_utf8_lossy(&self.screen)
        );
    }

    async fn open(&mut self, tab: &str) {
        self.screen.clear();
        self.say(json!({"type": "open", "tab_id": tab})).await;
        self.hears("ready").await;
    }
}

/// The size of a phone.
fn narrow() -> Value {
    json!({"type": "hold", "cols": 50, "rows": 30})
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_is_off_until_it_is_switched_on() {
    let mut laptop = Laptop::new();
    let phone = laptop.state()["phone"].clone();
    assert_eq!(
        (&phone["enabled"], &phone["addresses"]),
        (&json!(false), &json!([]))
    );
    assert!(TcpStream::connect(("127.0.0.1", laptop.port))
        .await
        .is_err());

    laptop.ask(json!({"set_phone": {"enabled": true}}));
    let phone = laptop.until("the page is up", |p| p["addresses"][0].is_string());
    let port = laptop.port;
    let addresses = json!([
        format!("http://laptop:{port}"),
        format!("http://127.0.0.1:{port}")
    ]);
    assert_eq!(phone["addresses"], addresses);
    let page = laptop.get("/", &format!("laptop:{port}")).await;
    assert!(
        page.starts_with("HTTP/1.1 200") && page.contains("Content-Security-Policy"),
        "{page}"
    );
    // Its letters come from the laptop too, and nothing else may load any.
    assert!(page.contains("font-src 'self';"), "{page}");

    let mut open = laptop.page().await;
    laptop.ask(json!({"set_phone": {"enabled": false}}));
    open.ends().await;
    laptop.until("the page is gone", |p| p["addresses"] == json!([]));
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn says_what_is_wrong_with_tailscale() {
    let mut laptop = Laptop::new();
    laptop.tailscale("status", json!({"BackendState": "NeedsLogin"}));
    laptop.ask(json!({"set_phone": {"enabled": true}}));
    let phone = laptop.until("a problem", |p| p["problem"].is_string());
    let problem = phone["problem"].as_str().unwrap();
    assert!(
        problem.starts_with("Tailscale is not signed in."),
        "{problem}"
    );
    #[cfg(target_os = "linux")]
    assert_eq!(phone["fix"], json!({"run": "sudo tailscale up"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_and_other_websites_stay_out() {
    let mut laptop = Laptop::switched_on();
    let port = laptop.port;
    // A website whose name was pointed at this address.
    let answer = laptop.get("/", &format!("evil.example:{port}")).await;
    assert!(answer.starts_with("HTTP/1.1 421"), "{answer}");
    assert!(laptop.dial("http://evil.example").await.is_none());

    laptop.whois(8, "n8", "colleague");
    laptop.ask(json!({"set_phone": {"enabled": false}}));
    laptop.until("off", |p| p["addresses"] == json!([]));
    laptop.ask(json!({"set_phone": {"enabled": true}}));
    laptop.until("on", |p| p["addresses"][0].is_string());
    let answer = laptop.get("/", &format!("laptop:{port}")).await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    let origin = format!("http://laptop:{port}");
    assert!(laptop.dial(&origin).await.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_phone_is_allowed_by_comparing_a_number() {
    let mut laptop = Laptop::switched_on();
    let mut page = laptop.page().await;
    // Nothing works before that, not even with a made-up token.
    page.say(json!({"type": "hello", "token": "made up"})).await;
    let compare = page.hears("compare").await;
    assert_eq!(compare["laptop"], "laptop");
    let phone = laptop.until("a request", |p| p["requests"][0].is_object());
    assert_eq!(phone["requests"][0]["name"], "my-phone");
    assert_eq!(phone["requests"][0]["code"], compare["code"]);
    page.say(json!({"type": "keys", "tab_id": laptop.tab, "data": "touch early\r"}))
        .await;

    let id = phone["requests"][0]["id"].clone();
    laptop.ask(json!({"answer_phone": {"request_id": id, "allow": false}}));
    page.hears("refused").await;
    assert_eq!(laptop.state()["phone"]["devices"], json!([]));

    let (mut page, token) = laptop.allowed().await;
    let phone = laptop.until("connected", |p| p["devices"][0]["connected"] == true);
    assert_eq!(phone["requests"], json!([]));
    let settings = std::fs::read_to_string(laptop.saved("phone.json")).unwrap();
    assert!(
        settings.contains("my-phone") && !settings.contains(&token),
        "{settings}"
    );
    let mode = std::fs::metadata(laptop.saved("phone.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    // It comes back without asking.
    laptop.back(&token).await;

    let id = phone["devices"][0]["id"].clone();
    laptop.ask(json!({"forget_phone": {"device_id": id}}));
    page.ends().await;
    let mut page = laptop.page().await;
    page.say(json!({"type": "hello", "token": token})).await;
    page.hears("compare").await;
    assert!(!laptop.saved("early").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_works_from_its_own_device_only() {
    let mut laptop = Laptop::switched_on();
    let (_page, token) = laptop.allowed().await;
    laptop.whois(7, "n2", "my-tablet");
    // Who an address belongs to is remembered for a short while.
    laptop.ask(json!({"set_phone": {"enabled": false}}));
    laptop.until("off", |p| p["addresses"] == json!([]));
    laptop.ask(json!({"set_phone": {"enabled": true}}));
    laptop.until("on", |p| p["addresses"][0].is_string());
    let mut page = laptop.page().await;
    page.say(json!({"type": "hello", "token": token})).await;
    page.hears("compare").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shows_a_tab_and_types_into_it() {
    let mut laptop = Laptop::switched_on();
    let tab = laptop.tab.clone();
    let ws = laptop.state()["workspaces"][0]["id"].clone();
    laptop.ask(json!({"create_tab": {"workspace_id": ws}}));
    let selected = laptop.state()["workspaces"][0]["active_tab_id"].clone();
    let type_here = |text: &str| json!({"write_input": {"tab_id": tab, "data": text.as_bytes()}});
    laptop.ask(type_here("echo from-the-$((40+2))-laptop\r"));

    let (mut page, _) = laptop.allowed().await;
    page.open(&tab).await;
    page.sees("from-the-42-laptop").await;
    page.say(
        json!({"type": "message", "id": "m1", "tab_id": tab, "text": "echo by-$((6*7))-phone"}),
    )
    .await;
    page.hears_that("sent", |m| m["id"] == "m1").await;
    page.sees("by-42-phone").await;
    page.say(json!({"type": "keys", "id": "k1", "tab_id": tab, "data": "echo a-$((1+1))-key\r"}))
        .await;
    page.hears_that("sent", |m| m["id"] == "k1").await;
    page.sees("a-2-key").await;
    laptop.ask(type_here("echo then-$((40+2))-live\r"));
    page.sees("then-42-live").await;

    assert_eq!(laptop.state()["workspaces"][0]["active_tab_id"], selected);
    laptop.ask(json!({"close_tab": {"tab_id": tab}}));
    page.say(json!({"type": "message", "id": "m2", "tab_id": tab, "text": "too late"}))
        .await;
    let failed = page.hears_that("failed", |m| m["id"] == "m2").await;
    assert_eq!(failed["reason"], "This tab was closed on the laptop.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_is_sent_again_is_typed_once() {
    let mut laptop = Laptop::switched_on();
    let tab = laptop.tab.clone();
    let (mut page, token) = laptop.allowed().await;
    let message =
        json!({"type": "message", "id": "once", "tab_id": tab, "text": "echo x >> count"});
    page.say(message.clone()).await;
    // The connection breaks before the answer arrives.
    drop(page);
    let mut page = laptop.back(&token).await;
    page.say(message.clone()).await;
    page.hears_that("sent", |m| m["id"] == "once").await;
    page.say(message).await;
    page.hears_that("sent", |m| m["id"] == "once").await;
    // The same goes for one that could not be typed.
    let lost = json!({"type": "message", "id": "lost", "tab_id": "gone", "text": "x"});
    for _ in 0..2 {
        page.say(lost.clone()).await;
        page.hears_that("failed", |m| m["id"] == "lost").await;
    }
    for (id, answer) in [("once", "sent"), ("lost", "failed"), ("never", "unknown")] {
        page.say(json!({"type": "check", "id": id})).await;
        page.hears_that(answer, |m| m["id"] == id).await;
    }
    let last = json!({"type": "message", "id": "last", "tab_id": tab, "text": "echo done > last"});
    page.say(last).await;
    page.hears_that("sent", |m| m["id"] == "last").await;
    let end = Instant::now() + PATIENCE;
    while !laptop.saved("last").exists() {
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(
        std::fs::read_to_string(laptop.saved("count")).unwrap(),
        "x\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_laptop_gets_its_width_back() {
    let mut laptop = Laptop::switched_on();
    let tab = laptop.tab.clone();
    let (mut page, token) = laptop.allowed().await;
    page.open(&tab).await;
    page.say(narrow()).await;
    page.hears_that("size", |m| m["cols"] == 50).await;
    laptop.until_width(50, true);

    // The laptop is used, then the phone again.
    laptop.ask(json!({"use_tab_here": {"tab_id": tab}}));
    page.hears_that("size", |m| m["cols"] == 120).await;
    page.say(narrow()).await;
    page.hears_that("size", |m| m["cols"] == 50).await;

    // Back to the list: at once. A dark screen or a lost connection: after a moment.
    page.say(json!({"type": "leave"})).await;
    laptop.until_width(120, false);
    for lost in [false, true] {
        page.open(&tab).await;
        page.say(narrow()).await;
        page.hears_that("size", |m| m["cols"] == 50).await;
        if lost {
            drop(page);
            page = laptop.back(&token).await;
        } else {
            page.say(json!({"type": "away"})).await;
        }
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(laptop.width(), (50, true), "still waiting");
        laptop.until_width(120, false);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_that_comes_back_in_time_keeps_its_width() {
    let mut laptop = Laptop::switched_on();
    let tab = laptop.tab.clone();
    let (mut page, token) = laptop.allowed().await;
    page.open(&tab).await;
    page.say(narrow()).await;
    page.hears_that("size", |m| m["cols"] == 50).await;
    drop(page);
    let mut page = laptop.back(&token).await;
    page.open(&tab).await;
    page.say(narrow()).await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(laptop.width(), (50, true));
}

/// Nobody reads for a while, as on a bad connection. What arrives afterwards must end
/// with the current screen, without everything in between.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_phone_gets_the_current_screen() {
    let mut laptop = Laptop::switched_on();
    let tab = laptop.tab.clone();
    let (mut page, _) = laptop.allowed().await;
    page.open(&tab).await;
    let flood = "i=0; while [ $i -lt 60000 ]; do echo \"$i ----------------------------------------------------------------------------------------------------------------\"; i=$((i+1)); done; echo the-$((40+2))-end\r";
    laptop.ask(json!({"write_input": {"tab_id": tab, "data": flood.as_bytes()}}));
    std::thread::sleep(Duration::from_secs(5));
    page.hears("picture").await;
    page.screen.clear();
    // It draws into a new terminal, which does not know the size yet.
    let first = page.next().await.unwrap();
    assert_eq!(
        (&first["type"], &first["cols"]),
        (&json!("size"), &json!(120))
    );
    page.sees("the-42-end").await;
    assert!(page.screen.len() < 2_000_000, "{}", page.screen.len());
}

/// Stands in for the program that keeps the computer awake, and shows how it was started.
/// The real one would keep the computer that runs the tests awake.
fn watch_helper(laptop: &Laptop) -> PathBuf {
    let script = "#!/bin/sh\necho \"$@\" > \"$HOME/awake\"; cat; echo over > \"$HOME/awake\"\n";
    for name in ["systemd-inhibit", "caffeinate"] {
        let helper = laptop.dir.path().join("bin").join(name);
        std::fs::write(&helper, script).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    laptop.saved("awake")
}

/// The helper takes a moment to write it.
fn until_helper(said: &Path, what: &str, fits: impl Fn(&str) -> bool) {
    let end = Instant::now() + PATIENCE;
    while !std::fs::read_to_string(said).is_ok_and(|s| !s.is_empty() && fits(&s)) {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn start_work(laptop: &mut Laptop) {
    let report = "printf '\\033]7501;state=working\\007'; sleep 60\r";
    let tab = laptop.tab.clone();
    laptop.ask(json!({"write_input": {"tab_id": tab, "data": report.as_bytes()}}));
}

const LID: &str = "handle-lid-switch";

#[tokio::test(flavor = "multi_thread")]
async fn stays_awake_while_agents_work() {
    let mut laptop = Laptop::new();
    let said = watch_helper(&laptop);
    start_work(&mut laptop);
    std::thread::sleep(Duration::from_secs(6));
    assert!(!said.exists(), "switched off");

    laptop.ask(json!({"set_stay_awake": {"when": "working"}}));
    laptop.until("awake", |p| p["awake"] == true);
    let ignores_lid = cfg!(target_os = "linux");
    until_helper(&said, "the helper", |s| s.contains(LID) == ignores_lid);
    // It ends with `tabmuxd`, even if that crashes.
    laptop.daemon.kill().unwrap();
    until_helper(&said, "its end", |s| s.contains("over"));
}

#[tokio::test(flavor = "multi_thread")]
async fn stays_awake_always() {
    let mut laptop = Laptop::new();
    let said = watch_helper(&laptop);
    let about = laptop.state()["phone"]["stays_awake"].clone();
    let ignores_lid = cfg!(target_os = "linux");
    assert_eq!(about, json!({"when": "off", "ignores_lid": ignores_lid}));

    // Nobody works, so a closed lid still counts.
    let answer = laptop.ask(json!({"set_stay_awake": {"when": "always"}}));
    assert_eq!(answer["type"], "ok", "{answer}");
    laptop.until("awake", |p| p["awake"] == true);
    until_helper(&said, "the helper", |s| !s.contains(LID));
    if ignores_lid {
        start_work(&mut laptop);
        until_helper(&said, "the lid", |s| s.contains(LID));
    }
    assert_eq!(laptop.state()["phone"]["awake"], true);

    laptop.ask(json!({"set_stay_awake": {"when": "off"}}));
    laptop.until("asleep as usual", |p| p["awake"] == false);
    laptop.ask(json!({"set_stay_awake": {"when": "always"}}));
    let saved = std::fs::read(laptop.saved("phone.json")).unwrap();
    let saved: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(saved["stay_awake"], "always");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_decides_whether_the_laptop_stays_awake() {
    let mut laptop = Laptop::switched_on();
    watch_helper(&laptop);
    let (_, token) = laptop.allowed().await;
    let mut page = laptop.page().await;
    page.say(json!({"type": "hello", "token": token})).await;
    let when = |when: &str| {
        let when = when.to_string();
        move |m: &Value| m["when"] == when.as_str()
    };
    page.hears_that("stays_awake", when("off")).await;
    page.say(json!({"type": "stay_awake", "id": "a1", "when": "always"}))
        .await;
    page.hears_that("stays_awake", when("always")).await;
    page.hears_that("sent", |m| m["id"] == "a1").await;
    laptop.until("awake", |p| {
        p["awake"] == true && p["stays_awake"]["when"] == "always"
    });

    // Whoever changes it, the phone hears so.
    laptop.ask(json!({"set_stay_awake": {"when": "working"}}));
    page.hears_that("stays_awake", when("working")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn opens_a_tab_with_an_agent_and_its_first_message() {
    let mut laptop = Laptop::switched_on();
    let before = laptop.state()["workspaces"][0].clone();
    let (mut page, token) = laptop.allowed().await;
    let create = |id: &str, agent: &str, text: &str| json!({"type": "create", "id": id, "workspace_id": before["id"], "agent": agent, "text": text});
    let first = create("c1", "claude", "Don't say \"$HOME\"\nor `date`\u{3}");
    page.say(first.clone()).await;
    // The page must know the tab by the time it opens it.
    let mut listed = Value::Null;
    let tab = loop {
        let message = page.next().await.expect("an answer");
        match message["type"].as_str() {
            Some("state") => listed = message["workspaces"][0]["tabs"].clone(),
            Some("created") => break message["tab_id"].as_str().unwrap().to_string(),
            Some("failed") => panic!("{message}"),
            _ => {}
        }
    };
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == tab.as_str()),
        "{listed}"
    );
    let saved = std::fs::read_to_string(laptop.saved("session.json")).unwrap_or_default();
    assert!(saved.contains(&tab), "a crash would lose it");
    page.open(&tab).await;
    page.sees("[Don't say \"$HOME\"").await;
    page.sees("or `date`]").await;

    // Sent again after a broken connection, it is still the same tab.
    drop(page);
    let mut page = laptop.back(&token).await;
    for again in [first, json!({"type": "check", "id": "c1"})] {
        page.say(again).await;
        let created = page.hears_that("created", |m| m["id"] == "c1").await;
        assert_eq!(created["tab_id"], tab.as_str());
    }
    let after = laptop.state()["workspaces"][0].clone();
    assert_eq!(after["tabs"].as_array().unwrap().len(), 2);
    assert_eq!(after["active_tab_id"], before["active_tab_id"]);

    // One word could be a command of the program, such as "claude update".
    for (id, agent, text, shown) in [
        ("c2", "claude", "update", "[ update]"),
        ("c3", "claude", "/status", "[/status]"),
        ("c4", "claude", "", "[]"),
        ("c5", "agy", "update", "[-i update]"),
    ] {
        page.say(create(id, agent, text)).await;
        let created = page.hears_that("created", |m| m["id"] == id).await;
        page.open(created["tab_id"].as_str().unwrap()).await;
        page.sees(shown).await;
    }
    page.say(create("c6", "rm", "")).await;
    page.hears_that("failed", |m| m["id"] == "c6").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn opens_a_workspace_in_a_folder_of_the_laptop() {
    let mut laptop = Laptop::switched_on();
    let code = laptop.saved("code");
    for name in ["beta", "Alpha", ".hidden"] {
        std::fs::create_dir_all(code.join(name)).unwrap();
    }
    std::fs::write(code.join("a file"), "").unwrap();
    let before = laptop.state();
    let ws = &before["workspaces"][0]["id"];
    laptop.ask(json!({"set_workspace_folder": {"workspace_id": ws, "folder": code.join("Alpha")}}));
    let (mut page, _) = laptop.allowed().await;

    // It starts where the other workspaces are.
    page.say(json!({"type": "folder"})).await;
    let shown = page.hears("folder").await;
    assert_eq!(shown["path"], code.to_str().unwrap());
    assert_eq!(shown["label"], "~/code");
    assert_eq!(shown["parent"], laptop.dir.path().to_str().unwrap());
    assert_eq!(shown["folders"], json!(["Alpha", "beta"]));
    page.say(json!({"type": "folder", "path": code.join("gone")}))
        .await;
    page.hears("no_folder").await;

    let create = |id: &str, folder: &Path| json!({"type": "create", "id": id, "folder": folder, "name": "list", "text": "pwd > here"});
    page.say(create("w1", &code.join("beta"))).await;
    let created = page.hears_that("created", |m| m["id"] == "w1").await;
    let state = laptop.state();
    let new = &state["workspaces"][1];
    assert_eq!(
        (&new["name"], &new["folder"]),
        (&json!("beta"), &json!(code.join("beta")))
    );
    assert_eq!(
        (&new["tabs"][0]["id"], &new["tabs"][0]["name"]),
        (&created["tab_id"], &json!("list"))
    );
    assert_eq!(state["active_workspace_id"], before["active_workspace_id"]);
    let end = Instant::now() + PATIENCE;
    while std::fs::read_to_string(code.join("beta/here"))
        .unwrap_or_default()
        .is_empty()
    {
        assert!(Instant::now() < end, "the command did not run");
        std::thread::sleep(Duration::from_millis(30));
    }

    for (id, folder) in [("w2", code.join("gone")), ("w3", PathBuf::from("code"))] {
        page.say(create(id, &folder)).await;
        page.hears_that("failed", |m| m["id"] == id).await;
    }
    assert_eq!(laptop.state()["workspaces"].as_array().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn closes_a_tab_and_stops_what_runs_in_it() {
    let mut laptop = Laptop::switched_on();
    let (mut page, token) = laptop.allowed().await;
    let first = laptop.state()["workspaces"][0].clone();
    // The program says when it is told to end.
    let text = "trap 'echo bye > ended; exit' HUP; while :; do sleep 0.05; done";
    let create = json!({"type": "create", "id": "c1", "workspace_id": first["id"], "text": text});
    page.say(create).await;
    let created = page.hears_that("created", |m| m["id"] == "c1").await;
    let tab = created["tab_id"].as_str().unwrap();
    page.open(tab).await;
    let only = |m: &Value| m["workspaces"][0]["tabs"].as_array().unwrap().len() == 1;

    // The page is gone before anybody could tell it.
    page.say(json!({"type": "close", "tab_id": tab})).await;
    drop(page);
    let mut page = laptop.back(&token).await;
    let end = Instant::now() + PATIENCE;
    while !laptop.saved("ended").exists() || laptop.tabs().len() > 1 {
        assert!(Instant::now() < end, "it still runs");
        std::thread::sleep(Duration::from_millis(30));
    }
    let after = laptop.state()["workspaces"][0].clone();
    assert_eq!(after["active_tab_id"], first["active_tab_id"]);
    let saved = std::fs::read_to_string(laptop.saved("session.json")).unwrap();
    assert!(!saved.contains(tab), "it would come back");

    // Closing it again, or one that never was, harms nobody.
    page.say(json!({"type": "close", "tab_id": tab})).await;
    // The last tab here is replaced by a new one, as on the laptop.
    let last = after["tabs"][0]["id"].as_str().unwrap();
    page.say(json!({"type": "close", "tab_id": last})).await;
    let state = page
        .hears_that("state", |m| {
            only(m) && m["workspaces"][0]["tabs"][0]["id"] != last
        })
        .await;
    assert_eq!(state["workspaces"][0]["tabs"][0]["closes_workspace"], false);

    // With another workspace, the last tab takes its workspace along.
    let folder = laptop.dir.path().to_path_buf();
    page.say(json!({"type": "create", "id": "w1", "folder": folder}))
        .await;
    let state = page
        .hears_that("state", |m| m["workspaces"].as_array().unwrap().len() == 2)
        .await;
    let new = &state["workspaces"][1]["tabs"][0];
    assert_eq!(new["closes_workspace"], true);
    page.say(json!({"type": "close", "tab_id": new["id"]}))
        .await;
    page.hears_that("state", |m| m["workspaces"].as_array().unwrap().len() == 1)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pins_and_moves_a_tab() {
    let mut laptop = Laptop::switched_on();
    let (_, token) = laptop.allowed().await;
    let mut page = laptop.page().await;
    page.say(json!({"type": "hello", "token": token})).await;
    assert_eq!(page.hears("welcome").await["arranges_tabs"], true);
    let first = laptop.state()["workspaces"][0].clone();
    let tab = first["tabs"][0]["id"].clone();
    let folder = laptop.dir.path().to_path_buf();
    let create = json!({"type": "create", "id": "w1", "folder": folder});
    page.say(create).await;
    let two = |m: &Value| m["workspaces"].as_array().unwrap().len() == 2;
    let second = page.hears_that("state", two).await["workspaces"][1].clone();

    page.say(json!({"type": "pin", "id": "p1", "tab_id": tab, "rank": 5}))
        .await;
    let pinned = |m: &Value| m["workspaces"][0]["tabs"][0]["pinned"] == 5;
    page.hears_that("state", pinned).await;
    page.hears_that("sent", |m| m["id"] == "p1").await;
    let saved = std::fs::read_to_string(laptop.saved("session.json")).unwrap();
    assert!(saved.contains("\"pinned\": 5"), "{saved}");
    page.say(json!({"type": "pin", "id": "p2", "tab_id": tab}))
        .await;
    page.hears_that("state", |m| {
        m["workspaces"][0]["tabs"][0].get("pinned").is_none()
    })
    .await;

    let before = &second["tabs"][0]["id"];
    let request = json!({
        "type": "move", "id": "m1", "tab_id": tab, "workspace_id": second["id"], "before": before
    });
    page.say(request).await;
    let state = page.hears_that("state", |m| !two(m)).await;
    let tabs = &state["workspaces"][0]["tabs"];
    assert_eq!((&tabs[0]["id"], &tabs[1]["id"]), (&tab, before));
    page.hears_that("sent", |m| m["id"] == "m1").await;

    page.say(json!({"type": "move", "id": "m2", "tab_id": tab, "workspace_id": first["id"]}))
        .await;
    let failed = page.hears_that("failed", |m| m["id"] == "m2").await;
    assert_eq!(failed["reason"], "This workspace was closed.");
}

#[tokio::test(flavor = "multi_thread")]
async fn notices_an_agent_that_is_started_by_hand() {
    let mut laptop = Laptop::switched_on();
    let (mut page, _) = laptop.allowed().await;
    let tab = laptop.tab.clone();
    page.open(&tab).await;
    let agent = |m: &Value| m["workspaces"][0]["tabs"][0]["agent"].clone();
    for (data, expected) in [
        ("bash -c 'exec -a claude sleep 60'\r", json!("claude")),
        ("\u{3}", Value::Null),
    ] {
        // It says nothing about itself, and nobody asks for the list meanwhile.
        page.say(json!({"type": "keys", "tab_id": tab, "data": data}))
            .await;
        page.hears_that("state", |m| agent(m) == expected).await;
    }
}

fn device(id: &str, name: &str, user: u64, os: &str, online: bool) -> Value {
    json!({
        "ID": id, "DNSName": format!("{name}.example.ts.net."), "UserID": user, "OS": os,
        "Online": online, "TailscaleIPs": ["fd7a:115c:a1e0::2", "100.64.0.2"]
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_may_show_several_laptops() {
    let mut laptop = Laptop::new();
    let mac = |online| device("n2", "mac", 7, "macOS", online);
    let mut tagged = device("n5", "server", 7, "linux", true);
    tagged["Tags"] = json!(["tag:server"]);
    laptop.others(json!({
        "k1": mac(false),
        "k2": device("n3", "my-phone", 7, "android", true),
        "k3": device("n4", "colleague", 8, "linux", true),
        "k4": tagged
    }));
    laptop.ask(json!({"set_phone": {"enabled": true}}));
    laptop.until("the page is up", |phone| phone["addresses"][0].is_string());
    let (mut page, token) = laptop.allowed().await;
    let told = page.hears("laptops").await;
    let mac_as_told =
        |online| json!([{"id": "n2", "name": "mac", "address": "100.64.0.2", "online": online}]);
    assert_eq!(told["laptops"], mac_as_told(false));

    // The browser may connect to that one too, and to no other.
    let port = laptop.port;
    let answer = laptop.get("/", &format!("laptop:{port}")).await;
    let allowed = format!(
        "connect-src 'self' ws://laptop:{port} ws://100.64.0.2:{port} \
         http://laptop:{port}/file/ http://100.64.0.2:{port}/file/;"
    );
    assert!(answer.contains(&allowed), "{answer}");

    // It is the same the other way round: a page from the Mac connects to this one.
    for host in ["mac", "mac.example.ts.net", "100.64.0.2"] {
        let origin = format!("http://{host}:{port}");
        let mut page = laptop.dial(&origin).await.expect(host);
        page.say(json!({"type": "hello", "token": token})).await;
        page.hears("welcome").await;
    }
    for origin in [
        format!("http://my-phone:{port}"),
        format!("http://colleague:{port}"),
        format!("http://server:{port}"),
        format!("https://mac:{port}"),
        "http://mac:80".into(),
        "http://mac".into(),
    ] {
        assert!(laptop.dial(&origin).await.is_none(), "{origin}");
    }

    laptop.others(json!({"k1": mac(true)}));
    laptop.ask(json!({"set_phone": {"enabled": true}}));
    page.hears_that("laptops", |m| m["laptops"] == mac_as_told(true))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_can_look_without_asking() {
    let mut laptop = Laptop::switched_on();
    let mut page = laptop.page().await;
    page.say(json!({"type": "hello", "token": "forgotten", "ask": false}))
        .await;
    page.hears("refused").await;
    assert_eq!(laptop.state()["phone"]["requests"], json!([]));

    // Laptops may have different versions, so one gets requests it does not know.
    let (mut page, _) = laptop.allowed().await;
    page.say(json!({"type": "from_the_future", "id": "x"}))
        .await;
    page.say(json!({"type": "check", "id": "x"})).await;
    page.hears_that("unknown", |m| m["id"] == "x").await;
}

#[tokio::test]
async fn shows_a_file_and_what_its_page_loads() {
    let mut laptop = Laptop::switched_on();
    laptop.write("site/index.html", "<h1>Design</h1>", 100);
    laptop.write("site/a.css", "body{}", 50);
    laptop.write("notes.md", "# Notes", 10);
    let (mut page, _) = laptop.allowed().await;
    let tab = laptop.tab.clone();
    let ask =
        |id: &str, names: Value| json!({"type": "file", "id": id, "names": names, "tab_id": tab});
    page.say(ask(
        "1",
        json!(["gone.md", "site/index.html:12", "notes.md"]),
    ))
    .await;
    let file = page.hears("file").await;
    assert_eq!(
        (
            &file["id"],
            &file["name"],
            &file["folder"],
            &file["kind"],
            &file["size_bytes"]
        ),
        (
            &json!("1"),
            &json!("index.html"),
            &json!("~/site"),
            &json!("html"),
            &json!(15)
        )
    );
    let path = laptop.saved("site/index.html").canonicalize().unwrap();
    assert_eq!(file["path"], path.to_str().unwrap());

    let host = format!("laptop:{}", laptop.port);
    let address = file["address"].as_str().unwrap().to_string();
    let shown = laptop.get(&address, &host).await;
    assert!(shown.starts_with("HTTP/1.1 200 OK"), "{shown}");
    assert!(shown.contains("Content-Type: text/html; charset=utf-8"));
    assert!(shown.contains("Content-Security-Policy: sandbox allow-scripts\r\n"));
    assert!(shown.contains("<h1>Design</h1><script>"));
    let raw = laptop.get(&format!("{address}?raw"), &host).await;
    assert!(raw.ends_with("\r\n\r\n<h1>Design</h1>"), "{raw}");
    let css = address.replace("index.html", "a.css");
    assert!(laptop.get(&css, &host).await.ends_with("\r\n\r\nbody{}"));
    for closed in ["../notes.md", "%2e%2e/notes.md"] {
        let answer = laptop
            .get(&address.replace("index.html", closed), &host)
            .await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    }
    assert!(laptop
        .get("/file/0123/index.html", &host)
        .await
        .starts_with("HTTP/1.1 403"));
    assert!(laptop
        .get(&address, "evil.example")
        .await
        .starts_with("HTTP/1.1 421"));

    // Asking again tells whether something changed, styles included.
    page.say(ask("2", json!([path]))).await;
    let same = page.hears("file").await;
    assert_eq!(
        (&same["version"], &same["address"]),
        (&file["version"], &file["address"])
    );
    laptop.write("site/a.css", "body{color:red}", 0);
    page.say(ask("3", json!([path]))).await;
    assert!(page.hears("file").await["version"].as_u64() > file["version"].as_u64());

    // Links in a file start at its folder.
    page.say(json!({"type": "file", "id": "4", "names": ["../notes.md#x"], "beside": path}))
        .await;
    assert_eq!(page.hears("file").await["kind"], "markdown");
    page.say(ask("5", json!(["gone.md", "phone.json"]))).await;
    let none = page.hears("no_file").await;
    assert_eq!(
        (&none["id"], &none["reason"]),
        (&json!("5"), &json!("gone.md was not found."))
    );
}

#[tokio::test]
async fn only_the_page_may_read_files_as_text() {
    let mut laptop = Laptop::switched_on();
    laptop.others(json!({"b": device("n2", "macbook", 7, "macOS", true)}));
    laptop.ask(json!({"set_phone": {"enabled": true}}));
    laptop.write("notes.md", "# Notes", 0);
    let (mut page, _) = laptop.allowed().await;
    let names = json!([laptop.saved("notes.md")]);
    page.say(json!({"type": "file", "id": "1", "names": names}))
        .await;
    let address = page.hears("file").await["address"]
        .as_str()
        .unwrap()
        .to_string();
    let host = format!("laptop:{}", laptop.port);
    let own = format!("http://{host}");
    let other = format!("http://macbook:{}", laptop.port);
    for origin in [&own, &other] {
        let allowed = format!("\r\nAccess-Control-Allow-Origin: {origin}\r\n");
        let end = Instant::now() + PATIENCE;
        loop {
            let answer = laptop.get_from(&address, &host, Some(origin)).await;
            if answer.contains(&allowed) {
                break;
            }
            // Tailscale tells about the other laptop a moment later.
            assert!(Instant::now() < end, "{answer}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    // Pages that are shown have no origin.
    for origin in ["null", "http://evil.example"] {
        let answer = laptop.get_from(&address, &host, Some(origin)).await;
        assert!(!answer.contains("Access-Control"), "{answer}");
    }

    // The page may show and read files of all laptops, and nothing else.
    let index = laptop.get("/", &host).await;
    let policy = index
        .lines()
        .find(|l| l.starts_with("Content-Security-Policy"))
        .unwrap();
    let rule = |name: &str| {
        let mut rules = policy.split(';').map(str::trim);
        rules
            .find(|r| r.starts_with(name))
            .unwrap_or_default()
            .to_string()
    };
    let port = laptop.port;
    assert_eq!(
        rule("frame-src"),
        format!("frame-src {own}/file/ http://100.64.0.2:{port}/file/")
    );
    assert!(rule("connect-src").contains(&format!(" http://100.64.0.2:{port}/file/")));

    // A forgotten phone cannot use the address any more.
    let phone = laptop.state()["phone"].clone();
    laptop.ask(json!({"forget_phone": {"device_id": phone["devices"][0]["id"]}}));
    let answer = laptop.get(&address, &host).await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
}

#[tokio::test]
async fn lists_the_files_of_a_workspace() {
    let mut laptop = Laptop::switched_on();
    for (name, age) in [
        ("old.md", 900),
        ("shown/new.html", 5),
        ("open.md", 60),
        ("never.md", 1),
    ] {
        laptop.write(name, name, age);
    }
    laptop.write("a/folder/with/a/long/name/plan.md", "plan", 30);
    let (mut page, _) = laptop.allowed().await;
    let open = laptop.saved("open.md").canonicalize().unwrap();
    laptop.ask(json!({"open_preview_tab": {"file_path": open, "kind": "markdown", "source_tab_id": laptop.tab}}));
    let tab = laptop.tab.clone();
    page.open(&tab).await;
    // A program that uses the whole screen keeps no history.
    let script = "printf '\\033[?1049hsee shown/new.html and gone.md'; sleep 3; \
                  printf '\\033[2J\\033[?1049l'; echo old.md old.md a/folder/with/a/lo; echo '  ng/name/plan.md'; echo do''ne\n";
    page.say(json!({"type": "keys", "tab_id": tab, "data": script}))
        .await;
    page.sees("done").await;
    let workspace = laptop.state()["workspaces"][0]["id"].clone();
    page.say(json!({"type": "files", "id": "1", "workspace_id": workspace}))
        .await;
    let files = page.hears("files").await;
    assert_eq!(files["id"], "1");
    let files = files["files"].as_array().unwrap();
    let names: Vec<_> = files.iter().map(|f| f["name"].as_str().unwrap()).collect();
    // What was opened comes first.
    assert_eq!(names, ["open.md", "new.html", "plan.md", "old.md"]);
    let opened: Vec<_> = files.iter().map(|f| f["opened"] == true).collect();
    assert_eq!(opened, [true, false, false, false]);
    let new = &files[1];
    assert_eq!(
        (&new["folder"], &new["kind"]),
        (&json!("~/shown"), &json!("html"))
    );
    let path = laptop.saved("shown/new.html").canonicalize().unwrap();
    assert_eq!(new["path"], path.to_str().unwrap());
    assert!(new["modified_ms"].as_u64() > files[2]["modified_ms"].as_u64());
    // The page only marks names on its screen that lead somewhere.
    page.say(json!({"type": "find_files", "id": "3", "tab_id": tab, "names": ["gone.md", "shown/new.html:3"]}))
        .await;
    let found = page.hears("found").await;
    assert_eq!(found["id"], "3");
    let found: Vec<_> = found["files"].as_array().unwrap().iter().collect();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (&found[0]["raw"], &found[0]["canonical_path"]),
        (&json!("shown/new.html:3"), &new["path"])
    );
    page.say(json!({"type": "files", "id": "2", "workspace_id": "gone"}))
        .await;
    assert_eq!(page.hears("files").await["files"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_window_opens_a_tab_with_an_agent() {
    let mut laptop = Laptop::switched_on();
    assert_eq!(laptop.state()["supports_agent_tabs"], true);
    let (mut page, _) = laptop.allowed().await;
    let ws = laptop.state()["workspaces"][0]["id"].clone();
    let open =
        |agent: &str| json!({"create_tab": {"workspace_id": ws, "name": "Codex", "agent": agent}});
    let opened = laptop.ask(open("claude"));
    assert_eq!(
        (&opened["type"], &opened["tab"]["name"]),
        (&json!("tab_created"), &json!("Codex")),
        "{opened}"
    );
    let tab = opened["tab"]["id"].as_str().unwrap().to_string();
    assert_eq!(laptop.state()["workspaces"][0]["active_tab_id"], tab);
    page.open(&tab).await;
    page.sees("claude in ").await;
    assert_eq!(laptop.ask(open("rm -rf"))["type"], "error");
    assert_eq!(laptop.tabs().len(), 2);
}

#[tokio::test]
async fn the_files_opened_last_come_first() {
    let mut laptop = Laptop::switched_on();
    for (age, name) in ["a.md", "b.md", "c.md", "d.md", "e.md"].iter().enumerate() {
        laptop.write(name, name, 10 * age as u64 + 10);
    }
    let (mut page, _) = laptop.allowed().await;
    let tab = laptop.tab.clone();
    page.open(&tab).await;
    page.say(
        json!({"type": "keys", "tab_id": tab, "data": "echo a.md b.md c.md d.md e.md do''ne\n"}),
    )
    .await;
    page.sees("done").await;
    let workspace = laptop.state()["workspaces"][0]["id"].clone();
    let mut listed = Vec::new();
    // Asking for news of a file is not opening it.
    for (name, place) in [
        ("e.md", Some(&workspace)),
        ("b.md", None),
        ("c.md", Some(&workspace)),
        ("d.md", Some(&workspace)),
        ("a.md", Some(&workspace)),
        ("c.md", Some(&workspace)),
    ] {
        page.say(
            json!({"type": "file", "id": name, "names": [name], "tab_id": tab, "opened_in": place}),
        )
        .await;
        page.hears("file").await;
        listed = laptop.files(&workspace);
    }
    let shown = |name: &str, opened: bool| (name.to_string(), opened);
    let expected = [
        shown("c.md", true),
        shown("a.md", true),
        shown("d.md", true),
        shown("b.md", false),
        shown("e.md", false),
    ];
    assert_eq!(listed, expected);
    // The window's previews count too.
    let b = laptop.saved("b.md").canonicalize().unwrap();
    laptop.ask(
        json!({"open_preview_tab": {"file_path": b, "kind": "markdown", "source_tab_id": tab}}),
    );
    assert_eq!(
        laptop.files(&workspace)[..2],
        [shown("b.md", true), shown("c.md", true)]
    );
    // A file that is gone makes room for the one before it.
    std::fs::remove_file(&b).unwrap();
    assert_eq!(
        laptop.files(&workspace),
        expected
            .into_iter()
            .filter(|(n, _)| n != "b.md")
            .collect::<Vec<_>>()
    );
}

/// Pages from before there were images would show them as text.
#[tokio::test]
async fn shows_images_to_pages_that_know_them() {
    let mut laptop = Laptop::switched_on();
    laptop.write("shots/new.PNG", "\u{89}PNG", 5);
    laptop.write("plan.md", "![](shots/new.PNG)", 60);
    let shot = laptop.saved("shots/new.PNG").canonicalize().unwrap();
    laptop.ask(json!({"open_preview_tab": {"file_path": shot, "kind": "image", "source_tab_id": laptop.tab}}));
    let (mut old, token) = laptop.allowed().await;
    let mut new = laptop.page().await;
    new.say(json!({"type": "hello", "token": token, "images": true}))
        .await;
    let workspace = laptop.state()["workspaces"][0]["id"].clone();
    let tab = laptop.tab.clone();
    new.say(json!({"type": "open", "tab_id": tab})).await;
    new.say(json!({"type": "keys", "tab_id": tab, "data": "echo plan.md do''ne\n"}))
        .await;
    new.sees("plan.md done").await;

    let names = json!(["shots/new.PNG", "plan.md"]);
    let file = |id: &str| json!({"type": "file", "id": id, "names": names, "tab_id": tab});
    let find = json!({"type": "find_files", "id": "1", "names": names, "tab_id": tab});
    let list = json!({"type": "files", "id": "1", "workspace_id": workspace});
    let mut seen = Vec::new();
    for page in [&mut old, &mut new] {
        page.say(file("1")).await;
        let one = page.hears("file").await;
        page.say(find.clone()).await;
        let found = page.hears("found").await;
        page.say(list.clone()).await;
        let listed = page.hears("files").await;
        let names = |files: &Value, key: &str| {
            let files = files["files"].as_array().unwrap().iter();
            files
                .map(|f| f[key].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        seen.push((one, names(&found, "raw"), names(&listed, "name")));
    }
    let [(text, found, listed), (image, all_found, all_listed)] = &seen[..] else {
        panic!("{seen:?}");
    };
    assert_eq!(text["kind"], "markdown");
    assert_eq!(
        (&found[..], &listed[..]),
        (&["plan.md".to_string()][..], &["plan.md".to_string()][..])
    );
    assert_eq!(
        (&image["kind"], &image["name"]),
        (&json!("image"), &json!("new.PNG"))
    );
    assert_eq!(all_found, &["shots/new.PNG", "plan.md"]);
    assert_eq!(all_listed, &["new.PNG", "plan.md"]);

    let host = format!("laptop:{}", laptop.port);
    let answer = laptop.get(image["address"].as_str().unwrap(), &host).await;
    assert!(answer.contains("Content-Type: image/png\r\n"), "{answer}");
    assert!(answer.ends_with("\r\n\r\n\u{89}PNG"), "{answer}");
    let index = laptop.get("/", &host).await;
    let images = format!("img-src 'self' data: http://{host}/file/;");
    assert!(index.contains(&images), "{index}");
}

#[tokio::test]
async fn keeps_the_last_answer_of_an_agent() {
    let mut laptop = Laptop::switched_on();
    let (mut page, _) = laptop.allowed().await;
    let tab = laptop.tab.clone();
    page.open(&tab).await;
    let report = |pairs: &str| {
        let data = format!("printf '\\033]7501;{pairs}\\033\\\\'\n");
        json!({"type": "keys", "tab_id": tab, "data": data})
    };
    // "Made it blue." The phone looks at the tab, so nothing stays marked.
    page.say(report("state=done:msg=TWFkZSBpdCBibHVlLg=="))
        .await;
    let said = |state: &Value| state["workspaces"][0]["tabs"][0]["said"].clone();
    let state = page
        .hears_that("state", |s| said(s) == "Made it blue.")
        .await;
    assert_eq!(state["workspaces"][0]["tabs"][0]["attention"], Value::Null);
    page.say(report("state=working")).await;
    let state = page.hears_that("state", |s| said(s).is_null()).await;
    assert_eq!(state["workspaces"][0]["tabs"][0]["working"], true);
    let doing = |state: &Value| state["workspaces"][0]["tabs"][0]["doing"].clone();
    assert!(doing(&state).is_null());
    page.say(report("state=working:msg=UnVubmluZyB0aGUgdGVzdHM="))
        .await;
    page.hears_that("state", |s| doing(s) == "Running the tests")
        .await;
}
