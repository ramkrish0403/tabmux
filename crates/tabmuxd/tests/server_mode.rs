//! `tabmuxd` without a window: how the system stops it, and `tabmuxd server`.
mod common;

use common::{ask, connect, PATIENCE};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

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
}

impl Computer {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("bin")).unwrap();
        Self { home, daemon: None }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.home.path().join(name)
    }

    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("SHELL", "/bin/sh")
            .env("PS1", "$ ")
            .env("HOME", self.home.path())
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.path("bin").display()),
            )
            .env("TABMUX_SOCKET", self.path("sock"))
            .env("TABMUX_DATA_DIR", self.home.path())
            .env("TABMUX_CONFIG_DIR", self.home.path());
        command
    }

    fn start(&mut self, arguments: &[&str]) {
        let program = Path::new(env!("CARGO_BIN_EXE_tabmuxd"));
        let daemon = self.command(program).args(arguments).spawn().unwrap();
        self.daemon = Some(daemon);
        self.connect();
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
        let mut window = self.connect();
        let state = ask(&mut window, json!("get_state"));
        let tab = &state["state"]["workspaces"][0]["tabs"][0]["id"];
        let data = format!("{line}\n").into_bytes();
        ask(
            &mut window,
            json!({"write_input": {"tab_id": tab, "data": data}}),
        );
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        if let Some(daemon) = &mut self.daemon {
            let _ = daemon.kill();
            let _ = daemon.wait();
        }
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
