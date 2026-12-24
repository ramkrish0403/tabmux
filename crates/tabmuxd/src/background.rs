//! What is different when the system starts `tabmuxd serve`, and not a window.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

const DESKTOP: [&str; 6] = [
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "DBUS_SESSION_BUS_ADDRESS",
];

static SERVES: AtomicBool = AtomicBool::new(false);

/// Call once, before anything else runs.
pub fn start() {
    SERVES.store(true, Ordering::Relaxed);
    is_server();
    let languages = ["LC_ALL", "LC_CTYPE", "LANG"];
    if cfg!(target_os = "linux") && languages.iter().all(|l| std::env::var_os(l).is_none()) {
        // Without any, programs show other letters than English ones as question marks.
        std::env::set_var("LANG", "C.UTF-8");
    }
}

/// Nobody has signed in where this was started, so shells have to read what belongs to that.
pub fn starts_login_shells() -> bool {
    cfg!(target_os = "macos") || SERVES.load(Ordering::Relaxed)
}

/// What programs need to open windows. The system may have started this before anybody
/// signed in at the desktop, and the desktop tells systemd later.
pub fn desktop() -> Vec<(String, String)> {
    if !cfg!(target_os = "linux") || !SERVES.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let mut asked = std::process::Command::new("systemctl");
    let told = asked.args(["--user", "show-environment"]).output();
    let told = told.map(|done| done.stdout).unwrap_or_default();
    let told = String::from_utf8_lossy(&told);
    let variables = told.lines().filter_map(|line| line.split_once('='));
    let known = variables.filter(|(name, _)| DESKTOP.contains(name));
    known.map(|(name, is)| (name.into(), is.into())).collect()
}

/// This computer has no desktop, so there is no window where somebody could answer.
pub fn is_server() -> bool {
    static IS_SERVER: OnceLock<bool> = OnceLock::new();
    *IS_SERVER.get_or_init(|| SERVES.load(Ordering::Relaxed) && !has_desktop())
}

/// Every Linux gives its sign-in screen this name. A Mac always has one.
fn has_desktop() -> bool {
    let mut asked = std::process::Command::new("systemctl");
    asked.args(["show", "--property=LoadState", "display-manager.service"]);
    cfg!(target_os = "macos")
        || asked
            .output()
            .is_ok_and(|told| told.stdout.starts_with(b"LoadState=loaded"))
}
