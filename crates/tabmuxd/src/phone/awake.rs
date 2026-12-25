//! Keeps the computer from sleeping, always or while agents work.
use std::process::Stdio;
use std::time::{Duration, Instant};
use tabmux_protocol::{StayAwake, StaysAwake};
use tokio::process::{Child, Command};

/// Time to answer an agent that finished or asks something.
const AFTER_WORK: Duration = Duration::from_secs(30 * 60);
const TRY_AGAIN: Duration = Duration::from_secs(60);
/// A closed lid cannot be overruled on a Mac.
const CAN_IGNORE_LID: bool = cfg!(not(target_os = "macos"));

pub fn about(when: StayAwake) -> StaysAwake {
    StaysAwake {
        when,
        ignores_lid: CAN_IGNORE_LID,
    }
}

/// What must not send the computer to sleep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Against {
    /// That nobody uses it.
    Idling,
    /// A closed lid neither.
    Lid,
}

#[derive(Default)]
pub struct Awake {
    last_work: Option<Instant>,
    last_try: Option<(Against, Instant)>,
    /// Holds the computer awake for as long as it runs.
    helper: Option<(Against, Child)>,
}

impl Awake {
    /// Called every few seconds. Returns whether the computer is kept awake.
    pub fn update(&mut self, when: StayAwake, working: bool) -> bool {
        let now = Instant::now();
        if working {
            self.last_work = Some(now);
        }
        let has_work = self.last_work.is_some_and(|at| now - at < AFTER_WORK);
        let wanted = match when {
            StayAwake::Working | StayAwake::Always if has_work && CAN_IGNORE_LID => Against::Lid,
            StayAwake::Working if has_work => Against::Idling,
            StayAwake::Always => Against::Idling,
            StayAwake::Working | StayAwake::Off => {
                self.helper = None;
                self.last_try = None;
                return false;
            }
        };
        let ended = |helper: &mut Child| !matches!(helper.try_wait(), Ok(None));
        if self.helper.as_mut().is_some_and(|(_, h)| ended(h)) {
            self.helper = None;
        }
        let fits = self.helper.as_ref().is_some_and(|(has, _)| *has == wanted);
        let tried = |(what, at)| what == wanted && now - at < TRY_AGAIN;
        if !fits && !self.last_try.is_some_and(tried) {
            self.last_try = Some((wanted, now));
            // It takes the place of the one before, if there is one.
            match helper(wanted).spawn() {
                Ok(helper) => self.helper = Some((wanted, helper)),
                Err(e) => tracing::warn!("this computer cannot be kept awake: {e}"),
            }
        }
        self.helper.is_some()
    }
}

/// `cat` ends with its input, so nothing keeps the computer awake after `tabmuxd`,
/// however that ends.
#[cfg(not(target_os = "macos"))]
fn helper(against: Against) -> Command {
    let (what, why) = match against {
        Against::Idling => ("--what=idle:sleep", "--why=Always on"),
        Against::Lid => (
            "--what=idle:sleep:handle-lid-switch",
            "--why=Agents are working",
        ),
    };
    let mut command = Command::new("systemd-inhibit");
    command
        .args([what, "--mode=block"])
        .args(["--who=tabmux", why, "cat"]);
    prepare(command)
}

#[cfg(target_os = "macos")]
fn helper(_: Against) -> Command {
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
