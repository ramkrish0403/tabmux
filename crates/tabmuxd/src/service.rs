//! Starts `tabmuxd serve` with the computer: a systemd service of the user on Linux, a
//! LaunchAgent on macOS. Its file is the only place that says whether that is on.
use std::path::{Path, PathBuf};
use std::process::Command;

/// When it starts by itself.
#[derive(Debug, PartialEq, Eq)]
pub enum Starts {
    WithTheComputer,
    WhenSignedIn,
    /// And why.
    Never(String),
}

/// Whether tabmux runs in the background, with or without a window.
pub fn is_on() -> bool {
    file().is_some_and(|file| file.exists())
}

/// Runs a command and returns what it says, or why it failed.
fn run(program: &str, arguments: &[&str]) -> Result<String, String> {
    let done = Command::new(program).args(arguments).output();
    let done = done.map_err(|e| format!("{program}: {e}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    match done.status.success() {
        true => Ok(text(&done.stdout)),
        false => Err(format!("{program}: {}", text(&done.stderr))),
    }
}

fn write(file: &Path, content: &str) -> Result<(), String> {
    let folder = file.parent().unwrap_or(file);
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(file, content))
        .map_err(|e| format!("{}: {e}", file.display()))
}

fn remove(file: &Path) -> Result<(), String> {
    std::fs::remove_file(file).map_err(|e| format!("{}: {e}", file.display()))
}

fn user_id() -> String {
    unsafe { libc::getuid() }.to_string()
}

#[cfg(not(target_os = "macos"))]
mod system {
    use super::*;

    const NAME: &str = "tabmux.service";
    /// Says that `off` has to switch that off again.
    const LINGERS: &str = "# tabmux also runs while this user is not signed in.\n";

    pub fn file() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("systemd/user").join(NAME))
    }

    pub fn switch_on(program: &Path) -> Result<Starts, String> {
        if let Err(reason) = systemctl(&["daemon-reload"]) {
            return Ok(Starts::Never(reason));
        }
        let file = file().ok_or("There is no home folder.")?;
        let before = std::fs::read_to_string(&file).unwrap_or_default();
        let mut lingers_for_us = before.starts_with(LINGERS);
        let is_allowed = lingers() || {
            lingers_for_us = run("loginctl", &["enable-linger", &user_id()]).is_ok();
            lingers_for_us
        };
        let note = if lingers_for_us { LINGERS } else { "" };
        write(&file, &format!("{note}{}", unit(program)))?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", "--now", NAME])?;
        Ok(match is_allowed {
            true => Starts::WithTheComputer,
            false => Starts::WhenSignedIn,
        })
    }

    pub fn switch_off() -> Result<(), String> {
        let file = file().ok_or("There is no home folder.")?;
        let lingers_for_us = std::fs::read_to_string(&file).is_ok_and(|s| s.starts_with(LINGERS));
        systemctl(&["disable", NAME])?;
        remove(&file)?;
        systemctl(&["daemon-reload"])?;
        if lingers_for_us {
            run("loginctl", &["disable-linger", &user_id()])?;
        }
        Ok(())
    }

    pub fn starts() -> Starts {
        match (is_on(), lingers()) {
            (false, _) => Starts::Never(String::new()),
            (true, true) => Starts::WithTheComputer,
            (true, false) => Starts::WhenSignedIn,
        }
    }

    /// Starts it now, if it does not run already.
    pub fn start() -> Result<(), String> {
        systemctl(&["start", NAME]).map(drop)
    }

    /// `tabmuxd` ends programs itself, after it saved what they show. What users sent to
    /// the background goes on, as it does when a window is closed.
    pub fn unit(program: &Path) -> String {
        format!(
            "[Unit]\n\
             Description=tabmux: terminals and agents in the background\n\
             \n\
             [Service]\n\
             ExecStart={} serve\n\
             KillMode=process\n\
             TimeoutStopSec=60\n\
             Restart=on-failure\n\
             RestartSec=2\n\
             \n\
             [Install]\n\
             WantedBy=default.target\n",
            quoted(program)
        )
    }

    /// As systemd reads it.
    fn quoted(program: &Path) -> String {
        let path = program.display().to_string();
        let path = path.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{}\"", path.replace('%', "%%").replace('$', "$$"))
    }

    fn systemctl(arguments: &[&str]) -> Result<String, String> {
        run("systemctl", &[&["--user"], arguments].concat())
    }

    /// Whether services of this user run while nobody is signed in.
    fn lingers() -> bool {
        let user = user_id();
        let asked = ["show-user", &user, "--property=Linger", "--value"];
        run("loginctl", &asked).is_ok_and(|answer| answer == "yes")
    }

    #[cfg(test)]
    #[test]
    fn paths_reach_systemd_as_they_are() {
        let text = unit(Path::new("/opt/100% \"mine\"/$x/tabmux"));
        let line = r#"ExecStart="/opt/100%% \"mine\"/$$x/tabmux" serve"#;
        assert!(text.contains(line), "{text}");
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::*;

    const NAME: &str = "dev.tabmux.server";

    pub fn file() -> Option<PathBuf> {
        let folder = dirs::home_dir()?.join("Library/LaunchAgents");
        Some(folder.join(format!("{NAME}.plist")))
    }

    pub fn switch_on(program: &Path) -> Result<Starts, String> {
        let file = file().ok_or("There is no home folder.")?;
        write(&file, &agent(program))?;
        let path = file.to_str().ok_or("invalid home folder")?;
        // Fails if it is there already, and through SSH while nobody is signed in at the
        // screen. Then it starts the next time somebody is.
        let _ = run("launchctl", &["bootstrap", &domain(), path]);
        Ok(Starts::WhenSignedIn)
    }

    /// What runs goes on, but macOS ends it with the agent. So that has to wait until the
    /// user signs out.
    pub fn switch_off() -> Result<(), String> {
        remove(&file().ok_or("There is no home folder.")?)
    }

    pub fn starts() -> Starts {
        match is_on() {
            true => Starts::WhenSignedIn,
            false => Starts::Never(String::new()),
        }
    }

    /// Starts it now, if it does not run already.
    pub fn start() -> Result<(), String> {
        let service = format!("{}/{NAME}", domain());
        run("launchctl", &["kickstart", &service]).map(drop)
    }

    fn domain() -> String {
        format!("gui/{}", user_id())
    }

    pub fn agent(program: &Path) -> String {
        let path = program.display().to_string();
        let path = path.replace('&', "&amp;").replace('<', "&lt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{NAME}</string>
  <key>ProgramArguments</key>
  <array><string>{path}</string><string>serve</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ProcessType</key><string>Interactive</string>
  <key>ExitTimeOut</key><integer>60</integer>
</dict>
</plist>
"#
        )
    }
}

pub use system::{file, start, starts, switch_off, switch_on};
