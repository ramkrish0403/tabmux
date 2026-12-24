//! `tabmuxd` without a window: how the system stops it, and `tabmux server`.
mod common;

use common::{ask, connect, PATIENCE};
use futures_util::{SinkExt, StreamExt};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

const PROGRAM: &str = env!("CARGO_BIN_EXE_tabmuxd");

/// Keeps a note of what it was asked, and starts what the service says.
const SYSTEMCTL: &str = r#"#!/bin/sh
echo "systemctl $*" >> "$HOME/asked"
[ -e "$HOME/no-systemd" ] && { echo "Failed to connect to bus" >&2; exit 1; }
case "$*" in *" start "*) [ -e "$HOME/still-ends" ] && rm "$HOME/still-ends" && exit 0 ;; esac
case "$*" in
  *show-environment) echo WAYLAND_DISPLAY=wayland-7; echo SECRET=no ;;
  *--now*|*" start "*) eval "set -- $(sed -n 's/^ExecStart=//p' "$HOME/.config/systemd/user/tabmux.service")"
    perl -e 'use POSIX; fork and exit; setsid; open STDOUT, ">/dev/null"; open STDERR, ">/dev/null"; exec @ARGV' "$@" ;;
esac
"#;

const LOGINCTL: &str = r#"#!/bin/sh
echo "loginctl $1" >> "$HOME/asked"
case "$1" in
  show-user) [ -e "$HOME/lingers" ] && echo yes || echo no ;;
  enable-linger) [ -e "$HOME/no-polkit" ] && { echo "Access denied" >&2; exit 1; }; touch "$HOME/lingers" ;;
  disable-linger) rm "$HOME/lingers" ;;
esac
"#;

const LAUNCHCTL: &str = r#"#!/bin/sh
echo "launchctl $*" >> "$HOME/asked"
case "$1" in bootstrap|kickstart) ;; *) exit 0 ;; esac
[ "$1" = kickstart ] && [ -e "$HOME/still-ends" ] && rm "$HOME/still-ends" && exit 0
set -- "$1" "$2" "$HOME/Library/LaunchAgents/dev.tabmux.server.plist"
program=$(/usr/libexec/PlistBuddy -c "Print :ProgramArguments:0" "$3")
argument=$(/usr/libexec/PlistBuddy -c "Print :ProgramArguments:1" "$3")
perl -e 'use POSIX; fork and exit; setsid; open STDOUT, ">/dev/null"; open STDERR, ">/dev/null"; exec @ARGV' "$program" "$argument"
"#;

const TAILSCALE: &str = r#"#!/bin/sh
cat "$HOME/$1.json"
"#;

const SERVICE: &str = if cfg!(target_os = "macos") {
    "Library/LaunchAgents/dev.tabmux.server.plist"
} else {
    ".config/systemd/user/tabmux.service"
};

/// Until something is there.
fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + PATIENCE;
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// A computer with a home folder of its own.
struct Computer {
    home: tempfile::TempDir,
    daemon: Option<Child>,
    port: u16,
}

impl Computer {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("bin")).unwrap();
        let computer = Self {
            home,
            daemon: None,
            port: common::free_port(),
        };
        computer.write("bin/systemctl", SYSTEMCTL);
        computer.write("bin/loginctl", LOGINCTL);
        computer.write("bin/launchctl", LAUNCHCTL);
        computer.write("bin/tailscale", TAILSCALE);
        computer.write("phone.json", &json!({"port": computer.port}).to_string());
        computer.write("status.json", &json!({
            "BackendState": "Running",
            "CurrentTailnet": {"MagicDNSEnabled": true},
            "Self": {"UserID": 7, "DNSName": "server.example.ts.net.", "TailscaleIPs": ["127.0.0.1"]}
        }).to_string());
        computer.write(
            "whois.json",
            &json!({
                "Node": {"StableID": "n1", "Name": "my-phone.example.ts.net."},
                "UserProfile": {"ID": 7}
            })
            .to_string(),
        );
        computer
    }

    fn path(&self, name: &str) -> PathBuf {
        self.home.path().join(name)
    }

    fn environment(&self) -> Vec<(&str, String)> {
        let text = |path: PathBuf| path.to_str().unwrap().to_string();
        let home = text(self.home.path().into());
        vec![
            ("SHELL", "/bin/sh".into()),
            ("PS1", "$ ".into()),
            ("PATH", format!("{home}/bin:/usr/bin:/bin")),
            ("TABMUX_SOCKET", text(self.path("sock"))),
            ("TABMUX_DATA_DIR", home.clone()),
            ("TABMUX_CONFIG_DIR", home.clone()),
            ("HOME", home),
        ]
    }

    fn start(&mut self, arguments: &[&str]) {
        let mut command = Command::new(PROGRAM);
        command.env_clear().envs(self.environment()).args(arguments);
        self.daemon = Some(command.spawn().unwrap());
        self.connect();
    }

    /// Runs `tabmux server` in a terminal, as a person does.
    fn server(&self, arguments: &[&str]) -> Terminal {
        let mut command = CommandBuilder::new(PROGRAM);
        command.env_clear();
        for (name, value) in self.environment() {
            command.env(name, value);
        }
        command.arg("server");
        command.args(arguments);
        Terminal::new(command)
    }

    /// What `tabmux server` says when nobody can answer.
    fn told(&self, arguments: &[&str]) -> (bool, String) {
        self.says(PROGRAM.as_ref(), &[&["server"], arguments].concat())
    }

    fn says(&self, program: &Path, arguments: &[&str]) -> (bool, String) {
        let mut command = Command::new(program);
        command.env_clear().envs(self.environment()).args(arguments);
        let done = command.stdin(Stdio::null()).output().unwrap();
        let text = [done.stdout, done.stderr].concat();
        (done.status.success(), String::from_utf8(text).unwrap())
    }

    fn runs(&self) -> bool {
        UnixStream::connect(self.path("sock")).is_ok()
    }

    /// A phone that opens the page.
    async fn phone(&self) -> Phone {
        let mut phone = Phone::new(self.port).await;
        phone.say(json!({"type": "hello"})).await;
        phone
    }

    fn connect(&self) -> UnixStream {
        connect(&self.path("sock"))
    }

    fn write(&self, name: &str, script: &str) {
        std::fs::write(self.path(name), script).unwrap();
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.path(name), executable).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    /// Types into the first tab.
    fn enter(&self, line: &str) {
        type_into(self.connect(), line);
    }
}

fn type_into(mut window: UnixStream, line: &str) {
    let state = ask(&mut window, json!("get_state"));
    let tab = &state["state"]["workspaces"][0]["tabs"][0]["id"];
    let data = format!("{line}\n").into_bytes();
    ask(
        &mut window,
        json!({"write_input": {"tab_id": tab, "data": data}}),
    );
}

impl Drop for Computer {
    fn drop(&mut self) {
        if let Ok(mut daemon) = UnixStream::connect(self.path("sock")) {
            let request = json!({"id": 1, "request": {"type": "shutdown"}}).to_string();
            let _ = daemon.write_all(&(request.len() as u32).to_be_bytes());
            let _ = daemon.write_all(request.as_bytes());
            let _ = daemon.read_to_end(&mut Vec::new());
        }
        if let Some(daemon) = &mut self.daemon {
            let _ = daemon.kill();
            let _ = daemon.wait();
        }
    }
}

struct Terminal {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    keys: Box<dyn Write + Send>,
    screen: Arc<Mutex<String>>,
}

impl Terminal {
    fn new(command: CommandBuilder) -> Self {
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let child = pair.slave.spawn_command(command).unwrap();
        let mut output = pair.master.try_clone_reader().unwrap();
        let keys = pair.master.take_writer().unwrap();
        let screen = Arc::new(Mutex::new(String::new()));
        let shown = Arc::clone(&screen);
        std::thread::spawn(move || {
            let _master = pair.master;
            let mut some = [0; 1024];
            while let Ok(n @ 1..) = output.read(&mut some) {
                shown
                    .lock()
                    .unwrap()
                    .push_str(&String::from_utf8_lossy(&some[..n]));
            }
        });
        Self {
            child,
            keys,
            screen,
        }
    }

    fn text(&self) -> String {
        self.screen.lock().unwrap().replace("\r\n", "\n")
    }

    fn sees(&self, text: &str) {
        let end = Instant::now() + PATIENCE;
        while !self.text().contains(text) {
            assert!(Instant::now() < end, "timed out: {text}\n{}", self.text());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn answer(&mut self, line: &str) {
        self.keys.write_all(format!("{line}\n").as_bytes()).unwrap();
    }

    /// Everything it said, once it has ended.
    fn ends(&mut self) -> String {
        let status = until("the end of the command", || self.child.try_wait().unwrap());
        assert!(status.success(), "{}", self.text());
        // The rest of its output may still be on the way.
        std::thread::sleep(Duration::from_millis(50));
        self.text()
    }
}

struct Phone(WebSocketStream<TcpStream>);

impl Phone {
    async fn new(port: u16) -> Self {
        let end = Instant::now() + PATIENCE;
        let stream = loop {
            if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
                break stream;
            }
            assert!(Instant::now() < end, "timed out: the page");
            tokio::time::sleep(Duration::from_millis(30)).await;
        };
        let address = format!("server:{port}");
        let request = tokio_tungstenite::tungstenite::http::Request::builder()
            .uri(format!("ws://{address}/ws"))
            .header("Host", &address)
            .header("Origin", format!("http://{address}"))
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
            .body(())
            .unwrap();
        let connected = tokio_tungstenite::client_async(request, stream).await;
        Self(connected.unwrap().0)
    }

    async fn say(&mut self, message: Value) {
        let text = Message::text(message.to_string());
        self.0.send(text).await.unwrap();
    }

    async fn hears(&mut self, what: &str) -> Value {
        let listen = async {
            loop {
                let message = self.0.next().await.expect("a message").unwrap();
                let Message::Text(text) = message else {
                    continue;
                };
                let message: Value = serde_json::from_str(text.as_str()).unwrap();
                if message["type"] == what {
                    return message;
                }
            }
        };
        let heard = tokio::time::timeout(PATIENCE, listen).await;
        heard.unwrap_or_else(|_| panic!("timed out: {what}"))
    }
}

#[test]
fn a_stop_signal_saves_and_ends_programs_gently() {
    for signal in [libc::SIGTERM, libc::SIGINT] {
        let mut computer = Computer::new();
        // Stands in for an agent, which writes its chat down when it is told to end.
        computer.write(
            "bin/agent",
            "#!/bin/sh\ntrap 'echo saved > ended; exit 0' HUP\necho ready > ready\nwhile :; do sleep 0.05; done\n",
        );
        computer.start(&[]);
        computer.enter("cd; echo 7 + 8 is $((7 + 8)); agent");
        until("the agent", || {
            computer.path("ready").exists().then_some(())
        });

        let mut daemon = computer.daemon.take().unwrap();
        unsafe { libc::kill(daemon.id() as libc::pid_t, signal) };
        let status = until("the end", || daemon.try_wait().unwrap());
        assert!(status.success(), "{status}");
        assert_eq!(computer.read("ended"), "saved\n");
        assert!(computer.read("session.json").contains("7 + 8 is 15"));
        assert!(!computer.path("sock").exists());
    }
}

#[test]
fn it_stops_even_while_others_connect() {
    // It used to miss about every second one.
    for _ in 0..6 {
        let mut computer = Computer::new();
        computer.start(&[]);
        let socket = computer.path("sock");
        let knocking = std::thread::spawn(move || {
            let end = Instant::now() + PATIENCE;
            while UnixStream::connect(&socket).is_ok() && Instant::now() < end {}
        });
        ask(&mut computer.connect(), json!("shutdown"));
        let mut daemon = computer.daemon.take().unwrap();
        until("the end", || daemon.try_wait().unwrap());
        knocking.join().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_command_starts_it_and_lets_a_phone_in() {
    let computer = Computer::new();
    let mut terminal = computer.server(&["on"]);
    terminal.sees(&format!("http://server:{}", computer.port));
    let mut phone = computer.phone().await;
    let compare = phone.hears("compare").await;
    assert_eq!(compare["server"], true);
    let code = compare["code"].as_str().unwrap();
    terminal.sees(&format!(
        "my-phone asks to connect. It shows {code}. Is that your phone?"
    ));

    terminal.answer("y");
    phone.hears("allowed").await;
    assert_eq!(phone.hears("welcome").await["server"], true);
    let said = terminal.ends();
    assert!(
        said.contains("my-phone is allowed. You can close this terminal."),
        "{said}"
    );
    assert!(computer.runs());
    let when = match cfg!(target_os = "macos") {
        true => "starts when you sign in.",
        false => "starts with this computer.",
    };
    assert!(said.contains(when), "{said}");
    assert!(computer.read(SERVICE).contains(PROGRAM));

    // Nothing more to do the second time.
    let said = computer.server(&["on"]).ends();
    assert!(said.contains("my-phone"), "{said}");
    let said = computer.server(&[]).ends();
    assert!(said.contains(when) && said.contains("my-phone"), "{said}");
    assert!(said.contains("connected"), "{said}");

    let (fine, said) = computer.told(&["remove", "nobody"]);
    assert!(!fine && said.contains("nobody"), "{said}");
    let (fine, _) = computer.told(&["remove", "My-Phone"]);
    assert!(fine);
    let mut window = computer.connect();
    let state = ask(&mut window, json!("get_state"));
    assert_eq!(state["state"]["phone"]["devices"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_yes_lets_a_device_in() {
    let computer = Computer::new();
    let mut terminal = computer.server(&["on"]);
    for answer in ["n", "", "yellow"] {
        let mut phone = computer.phone().await;
        let code = phone.hears("compare").await["code"]
            .as_str()
            .unwrap()
            .to_string();
        terminal.sees(&code);
        terminal.answer(answer);
        phone.hears("refused").await;
    }
    // It still waits for the right one.
    let mut phone = computer.phone().await;
    let code = phone.hears("compare").await["code"]
        .as_str()
        .unwrap()
        .to_string();
    terminal.sees(&code);
    terminal.answer("yes");
    phone.hears("allowed").await;
    terminal.ends();

    let mut terminal = computer.server(&["allow"]);
    let mut other = computer.phone().await;
    let code = other.hears("compare").await["code"]
        .as_str()
        .unwrap()
        .to_string();
    terminal.sees(&code);
    terminal.answer("y");
    other.hears("allowed").await;
    terminal.ends();
}

#[test]
fn switching_it_off_asks_before_it_stops_what_runs() {
    let computer = Computer::new();
    let (fine, said) = computer.told(&["on"]);
    assert!(fine && said.contains("tabmux server allow"), "{said}");
    assert!(computer.path(SERVICE).exists());

    let mut terminal = computer.server(&["off"]);
    terminal.sees("Stop it now?");
    terminal.answer("");
    terminal.ends();
    assert!(!computer.path(SERVICE).exists());
    assert!(computer.runs());

    let mut terminal = computer.server(&["off"]);
    terminal.sees("Stop it now?");
    terminal.answer("y");
    terminal.ends();
    assert!(!computer.runs());
    assert!(computer.path("session.json").exists());

    let (fine, said) = computer.told(&[]);
    assert!(fine && said.contains("tabmux server on"), "{said}");
    let (fine, said) = computer.told(&["allow"]);
    assert!(!fine && said.contains("tabmux server on"), "{said}");
}

#[test]
fn starts_again_even_from_its_own_terminal() {
    let computer = Computer::new();
    computer.told(&["on"]);
    computer.enter("cd; echo $$ > first");
    until("the shell", || {
        computer.path("first").exists().then_some(())
    });
    computer.enter(&format!("{PROGRAM} server restart"));
    let first = computer.read("first");
    until("another shell", || {
        if let Ok(window) = UnixStream::connect(computer.path("sock")) {
            type_into(window, "cd; echo $$ > second");
        }
        std::thread::sleep(Duration::from_millis(200));
        let second = computer.read("second");
        (!second.is_empty() && second != first).then_some(())
    });
    assert!(computer.told(&["restart"]).0);
    assert!(computer.runs());
}

#[test]
fn the_service_starts_it_again_even_if_the_old_one_takes_long_to_end() {
    let computer = Computer::new();
    computer.told(&["on"]);
    // The system thinks that it still runs, and does nothing.
    computer.write("still-ends", "");
    computer.write("asked", "");
    assert!(computer.told(&["restart"]).0);
    assert!(!computer.path("still-ends").exists());
    let asked = computer.read("asked");
    let starts = asked.matches(" start ").count() + asked.matches("kickstart").count();
    assert_eq!(starts, 2, "{asked}");
    assert!(computer.runs());
}

#[test]
fn a_window_uses_the_service_if_it_is_on() {
    let mut computer = Computer::new();
    computer.told(&["on"]);
    ask(&mut computer.connect(), json!("shutdown"));
    until("the end", || (!computer.runs()).then_some(()));
    // What the window does when it finds none.
    computer.start(&[]);
    let mut started = computer.daemon.take().unwrap();
    let status = until("the hand-over", || started.try_wait().unwrap());
    assert!(status.success() && computer.runs());
}

#[test]
fn windows_hear_that_it_stays_on() {
    let mut computer = Computer::new();
    computer.start(&[]);
    let mut window = computer.connect();
    let mut stays = || ask(&mut window, json!("get_state"))["state"]["phone"]["stays_on"] == true;
    assert!(!stays());
    assert!(computer.told(&["on"]).0);
    assert!(stays());
    assert!(computer.told(&["off"]).0);
    assert!(!stays());
}

#[test]
fn says_what_is_missing_from_tailscale() {
    let computer = Computer::new();
    let status = json!({"BackendState": "NeedsLogin"}).to_string();
    computer.write("status.json", &status);
    let (fine, said) = computer.told(&["on"]);
    assert!(!fine, "{said}");
    assert!(said.contains("tabmux server on"), "{said}");
    let help = match cfg!(target_os = "macos") {
        true => "Open the Tailscale app",
        false => "sudo tailscale up",
    };
    assert!(said.contains(help), "{said}");
    // It runs already, and has the page as soon as that is done.
    assert!(computer.runs());
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    /// Everything is one file there, called `tabmux`.
    fn package() -> Computer {
        let computer = Computer::new();
        std::fs::copy(PROGRAM, computer.path("bin/tabmux")).unwrap();
        computer
    }

    fn tabmux(computer: &Computer, arguments: &[&str]) -> (bool, String) {
        computer.says(&computer.path("bin/tabmux"), arguments)
    }

    #[test]
    fn the_package_for_servers_explains_itself() {
        let computer = package();
        for arguments in [&[][..], &["--help"]] {
            let (fine, said) = tabmux(&computer, arguments);
            assert!(fine && said.contains("tabmux server on"), "{said}");
        }
        assert!(!computer.runs());
        let version = concat!("tabmux ", env!("CARGO_PKG_VERSION"), "\n");
        assert_eq!(tabmux(&computer, &["--version"]), (true, version.into()));
        let (fine, said) = tabmux(&computer, &["open", "a.md"]);
        assert!(!fine && said.contains("tabmux server on"), "{said}");
    }

    const CURL: &str = r#"#!/bin/sh
case "$*" in *api.github.com*) cat "$HOME/release.json"; exit ;; esac
echo "curl $*" >> "$HOME/asked"
while [ "$1" != -o ]; do shift; done
cp "$HOME/new.tar.gz" "$2"
"#;

    #[test]
    fn the_package_for_servers_updates_itself() {
        let computer = package();
        computer.write("bin/curl", CURL);
        let release = |version: &str| {
            let name = format!("tabmux-server-linux-{}.tar.gz", std::env::consts::ARCH);
            let assets = [("tabmux_9.9.9_amd64.deb", "deb"), (&name, "server")];
            let assets = assets.map(|(name, at)| {
                json!({"name": name, "browser_download_url": format!("https://example.com/{at}")})
            });
            let release = json!({"tag_name": version, "assets": assets});
            computer.write("release.json", &release.to_string());
        };
        release(concat!("v", env!("CARGO_PKG_VERSION")));
        let (fine, said) = tabmux(&computer, &["update"]);
        assert!(fine && said.contains("up to date"), "{said}");

        let pack = |content: &[u8]| {
            std::fs::create_dir_all(computer.path("new")).unwrap();
            std::fs::write(computer.path("new/tabmux"), content).unwrap();
            let executable = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(computer.path("new/tabmux"), executable).unwrap();
            let mut tar = Command::new("tar");
            tar.current_dir(computer.path("new"));
            let packed = tar.args(["czf", "../new.tar.gz", "tabmux"]).status();
            assert!(packed.unwrap().success());
        };
        let installed = || std::fs::read(computer.path("bin/tabmux")).unwrap();
        release("v99.0.0");
        let (fine, said) = tabmux(&computer, &["update", "--check"]);
        assert!(fine && said.contains("v99.0.0"), "{said}");

        // Something that does not run must not replace what works.
        let old = installed();
        pack(b"not a program");
        let (fine, said) = tabmux(&computer, &["update"]);
        assert!(!fine && said.contains("Nothing was changed"), "{said}");
        assert!(installed() == old);

        // The new version is the same program with something behind it.
        let new = [&old[..], b"new"].concat();
        pack(&new);
        assert!(tabmux(&computer, &["server", "on"]).0);
        let (fine, said) = tabmux(&computer, &["update", "--restart"]);
        assert!(fine && said.contains("It runs again."), "{said}");
        let asked = computer.read("asked");
        assert!(asked.contains("https://example.com/server"), "{asked}");
        assert!(installed() == new);
        assert!(tabmux(&computer, &["--version"]).0);
        assert!(computer.runs());
        // Nothing is left behind.
        let files = std::fs::read_dir(computer.path("bin")).unwrap();
        let names = files.map(|f| f.unwrap().file_name().into_string().unwrap());
        assert_eq!(names.filter(|n| n.contains("tabmux")).count(), 1);
    }

    #[test]
    fn it_also_runs_while_nobody_is_signed_in() {
        let computer = Computer::new();
        computer.told(&["on"]);
        assert!(computer.path("lingers").exists());
        computer.told(&["on"]);
        computer.told(&["off"]);
        assert!(!computer.path("lingers").exists());

        // Somebody else switched that on, so it stays.
        computer.write("lingers", "");
        computer.told(&["on"]);
        computer.told(&["off"]);
        assert!(computer.path("lingers").exists());
    }

    #[test]
    fn says_so_if_that_is_not_allowed() {
        let computer = Computer::new();
        computer.write("no-polkit", "");
        for arguments in [&["on"][..], &[]] {
            let (_, said) = computer.told(arguments);
            assert!(said.contains("while you are signed in"), "{said}");
            assert!(said.contains("sudo loginctl enable-linger $USER"), "{said}");
        }
    }

    #[test]
    fn works_without_systemd_until_the_next_restart() {
        let computer = Computer::new();
        computer.write("no-systemd", "");
        let (fine, said) = computer.told(&["on"]);
        assert!(fine && said.contains("does not start by itself"), "{said}");
        assert!(computer.runs());
        assert!(!computer.path(SERVICE).exists());
        let (_, said) = computer.told(&[]);
        assert!(said.contains("does not start by itself"), "{said}");
    }

    #[test]
    fn terminals_of_a_server_know_what_belongs_to_a_login() {
        let mut computer = Computer::new();
        computer.write(".profile", "export FROM_PROFILE=here");
        computer.start(&["serve"]);
        computer
            .enter("cd; echo \"$FROM_PROFILE $LANG $WAYLAND_DISPLAY$SECRET\" > new; mv new found");
        until("the terminal", || {
            computer.path("found").exists().then_some(())
        });
        assert_eq!(computer.read("found"), "here C.UTF-8 wayland-7\n");
    }
}
