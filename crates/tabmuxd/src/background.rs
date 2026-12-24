//! What is different when the system starts `tabmuxd serve`, and not a window.
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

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

/// There is no window on this computer where somebody could answer.
pub fn is_server() -> bool {
    static IS_SERVER: OnceLock<bool> = OnceLock::new();
    *IS_SERVER.get_or_init(|| {
        let program = std::env::current_exe().and_then(|p| p.canonicalize());
        SERVES.load(Ordering::Relaxed) && !program.is_ok_and(|p| has_window(&p))
    })
}

/// The packages with a window have it beside `tabmuxd`. In the one for servers, `tabmux`
/// is `tabmuxd` itself.
fn has_window(program: &Path) -> bool {
    let window = program.with_file_name("tabmux");
    window != program && window.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_whether_there_is_a_window() {
        let dir = tempfile::tempdir().unwrap();
        let [daemon, window] = ["tabmuxd", "tabmux"].map(|name| dir.path().join(name));
        assert!(!has_window(&daemon));
        std::fs::write(&window, "").unwrap();
        assert!(has_window(&daemon));
        assert!(!has_window(&window));
    }
}
