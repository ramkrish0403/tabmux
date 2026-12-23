//! Keeps the computer from sleeping while agents work.
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};

/// Time to answer an agent that finished or asks something.
const AFTER_WORK: Duration = Duration::from_secs(30 * 60);
const TRY_AGAIN: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Awake {
    last_work: Option<Instant>,
    last_try: Option<Instant>,
    /// Holds the computer awake for as long as it runs.
    helper: Option<Child>,
}

impl Awake {
    /// Called every few seconds. Returns whether the computer is kept awake.
    pub fn update(&mut self, switched_on: bool, working: bool) -> bool {
        let now = Instant::now();
        if working {
            self.last_work = Some(now);
        }
        let recently = |at: Option<Instant>, span| at.is_some_and(|at| now - at < span);
        if !switched_on || !recently(self.last_work, AFTER_WORK) {
            self.helper = None;
            self.last_try = None;
            return false;
        }
        let ended = |helper: &mut Child| !matches!(helper.try_wait(), Ok(None));
        if self.helper.as_mut().is_none_or(ended) {
            self.helper = None;
            if !recently(self.last_try, TRY_AGAIN) {
                self.last_try = Some(now);
                match helper().spawn() {
                    Ok(helper) => self.helper = Some(helper),
                    Err(e) => tracing::warn!("this computer cannot be kept awake: {e}"),
                }
            }
        }
        self.helper.is_some()
    }
}

/// `cat` ends with its input, so nothing keeps the computer awake after `tabmuxd`,
/// however that ends.
#[cfg(not(target_os = "macos"))]
fn helper() -> Command {
    let mut command = Command::new("systemd-inhibit");
    command
        .args(["--what=idle:sleep:handle-lid-switch", "--mode=block"])
        .args(["--who=tabmux", "--why=Agents are working", "cat"]);
    prepare(command)
}

/// A closed lid cannot be overruled on a Mac.
#[cfg(target_os = "macos")]
fn helper() -> Command {
    let mut command = Command::new("caffeinate");
    command.args(["-i", "-s", "-w", &std::process::id().to_string()]);
    prepare(command)
}

fn prepare(mut command: Command) -> Command {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}
