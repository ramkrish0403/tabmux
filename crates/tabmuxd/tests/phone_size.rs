//! One terminal shown on this computer and on a phone. See `src/manager/phone.rs`.
use std::time::{Duration, Instant};
use tabmux_protocol::{AttentionReason, StateSnapshot, TabDto, TermSize};
use tabmuxd::manager::{Device, SessionManager};
use tokio::sync::broadcast;

const LAPTOP: TermSize = TermSize {
    cols: 120,
    rows: 40,
};
const PHONE: TermSize = TermSize { cols: 50, rows: 30 };

fn phone(connection: u64) -> Device {
    Device {
        connection,
        is_laptop: false,
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    mgr: SessionManager,
    tab: String,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let (data, cfg) = (tmp.path().join("data"), tmp.path().join("cfg"));
        let mut mgr = SessionManager::new(data, cfg, broadcast::channel(256).0);
        let tab = mgr.snapshot().workspaces[0].tabs[0].id.clone();
        mgr.resize_tab(&tab, LAPTOP.cols, LAPTOP.rows).unwrap();
        Self {
            _tmp: tmp,
            mgr,
            tab,
        }
    }

    fn tab(&mut self) -> TabDto {
        find(&self.mgr.snapshot(), &self.tab)
    }

    /// The size as the program in the terminal sees it.
    fn program_sees(&mut self) -> String {
        let file = self._tmp.path().join("size");
        let _ = std::fs::remove_file(&file);
        let line = format!("stty size > {0}.new; mv {0}.new {0}\n", file.display());
        self.mgr.write_input(&self.tab, line.as_bytes()).unwrap();
        wait("the size", || file.exists());
        std::fs::read_to_string(file).unwrap().trim().to_string()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.mgr.shutdown_all();
    }
}

fn find(state: &StateSnapshot, id: &str) -> TabDto {
    let mut tabs = state.workspaces.iter().flat_map(|w| &w.tabs);
    tabs.find(|t| t.id == id).unwrap().clone()
}

fn wait(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn the_screen_used_last_decides_the_size() {
    let mut fx = Fixture::new();
    let id = fx.tab.clone();
    assert_eq!(fx.tab().size, Some(LAPTOP));

    fx.mgr.hold_tab(&id, phone(1), PHONE).unwrap();
    assert_eq!((fx.tab().size, fx.tab().on_phone), (Some(PHONE), true));
    assert_eq!(fx.program_sees(), "30 50");

    // Resizing the window counts once the terminal is used there again.
    fx.mgr.resize_tab(&id, 100, 36).unwrap();
    assert_eq!(fx.tab().size, Some(PHONE));
    fx.mgr.use_tab_here(&id).unwrap();
    let here = TermSize {
        cols: 100,
        rows: 36,
    };
    assert_eq!((fx.tab().size, fx.tab().on_phone), (Some(here), false));
    assert_eq!(fx.program_sees(), "36 100");
}

#[test]
fn a_phone_that_leaves_gives_the_size_back() {
    let mut fx = Fixture::new();
    let id = fx.tab.clone();
    fx.mgr.hold_tab(&id, phone(1), PHONE).unwrap();
    // The same phone came back over a new connection before the old one was given up.
    fx.mgr.hold_tab(&id, phone(2), PHONE).unwrap();
    fx.mgr.leave_tab(&id, 1);
    assert!(fx.tab().on_phone);
    fx.mgr.leave_tab(&id, 2);
    assert_eq!((fx.tab().size, fx.tab().on_phone), (Some(LAPTOP), false));
}

#[test]
fn a_phone_never_makes_a_terminal_larger() {
    let mut fx = Fixture::new();
    let id = fx.tab.clone();
    let wide = TermSize {
        cols: 200,
        rows: 90,
    };
    fx.mgr.hold_tab(&id, phone(1), wide).unwrap();
    assert_eq!(fx.tab().size, Some(LAPTOP));
    let tiny = TermSize { cols: 1, rows: 0 };
    fx.mgr.hold_tab(&id, phone(1), tiny).unwrap();
    assert_eq!(fx.tab().size, Some(TermSize { cols: 20, rows: 8 }));
}

#[test]
fn holding_a_tab_leaves_the_selection_alone() {
    let mut fx = Fixture::new();
    let ws = fx.mgr.snapshot().workspaces[0].id.clone();
    let second = fx.mgr.create_tab(&ws, None, None).unwrap().id;
    fx.mgr.hold_tab(&fx.tab.clone(), phone(1), PHONE).unwrap();
    let active = fx.mgr.snapshot().workspaces[0].active_tab_id.clone();
    assert_eq!(active, Some(second));
}

fn report(fx: &mut Fixture, state: &str) {
    let line = format!("printf '\\033]7501;state={state}\\007'\n");
    let id = fx.tab.clone();
    fx.mgr.write_input(&id, line.as_bytes()).unwrap();
}

#[test]
fn results_are_seen_where_somebody_looks() {
    let mut fx = Fixture::new();
    let id = fx.tab.clone();
    let finished = |tab: TabDto| {
        tab.attention
            .is_some_and(|a| a.reason == AttentionReason::Finished)
    };
    // Selected on the laptop, but the window is in the background.
    fx.mgr.set_window_focus(1, false);
    report(&mut fx, "done");
    wait("the result", || finished(fx.tab()));
    fx.mgr.view_tab(&id, phone(1), true).unwrap();
    assert!(!finished(fx.tab()), "a phone shows the tab");
    fx.mgr.leave_tab(&id, 1);

    report(&mut fx, "done");
    wait("the second result", || finished(fx.tab()));
    fx.mgr.set_window_focus(2, true);
    assert!(!finished(fx.tab()), "a window has the focus again");

    // The old window went away after the new one had taken over.
    fx.mgr.set_window_focus(1, false);
    report(&mut fx, "done");
    std::thread::sleep(Duration::from_millis(600));
    assert!(!finished(fx.tab()));
}

#[test]
fn a_tab_says_that_its_program_works() {
    let mut fx = Fixture::new();
    assert!(!fx.tab().working);
    report(&mut fx, "working");
    wait("working", || fx.tab().working);
    report(&mut fx, "done");
    wait("no longer working", || !fx.tab().working);
}

/// The screen after replaying a picture.
fn drawn(picture: &[tabmuxd::history::Part]) -> String {
    let mut parser = vt100::Parser::default();
    for part in picture {
        let TermSize { cols, rows } = part.size;
        parser.set_size(rows.try_into().unwrap(), cols.try_into().unwrap());
        parser.process(&part.bytes);
    }
    parser.screen().contents()
}

#[test]
fn a_picture_shows_what_was_printed_in_other_widths() {
    let mut term = tabmuxd::pty::TerminalState::new(120, 10, Some("from before"));
    let line = "x".repeat(70);
    // Goes back up over both lines and replaces them, as agents do.
    let redraw = |lines: u16| format!("\x1b[{lines}A\r\x1b[J");
    term.process_output(format!("{line}\r\nend\r\n").as_bytes());
    term.resize(50, 10);
    term.process_output(format!("{line}\r\nend\r\n{}new\r\n", redraw(3)).as_bytes());
    let screen = drawn(&term.picture(usize::MAX));
    assert_eq!(
        screen.lines().filter(|l| l.starts_with('x')).count(),
        1,
        "{screen}"
    );
    assert!(
        screen.starts_with("from before") && screen.ends_with("new"),
        "{screen}"
    );

    term.process_output(b"\x1b[?1049h\x1b[2J\x1b[Hfull screen");
    assert_eq!(drawn(&term.picture(usize::MAX)), "full screen");
    term.process_output(b"\x1b[?1049l");
    assert!(drawn(&term.picture(usize::MAX)).ends_with("new"));
}

/// Full-screen programs redraw after every change, and the picture must survive that.
#[test]
fn any_output_survives_a_change_of_width() {
    for full_screen in [false, true] {
        let mut term = tabmuxd::pty::TerminalState::new(150, 45, None);
        if full_screen {
            term.process_output(b"\x1b[?1049h");
        }
        for round in 0..60u16 {
            let (cols, rows) = [(150, 45), (46, 31), (20, 8), (151, 12)][usize::from(round) % 4];
            term.resize(cols, rows);
            for row in 0..50 {
                let text = "wide 漢字 🙂 e\u{301} text ".repeat(9);
                let col = (row * 7 + round) % 160;
                term.process_output(format!("\x1b[{row};{col}H{text}\x1b[K\r\n").as_bytes());
            }
            term.snapshot_for_attach();
            term.snapshot_scrollback_text(500);
            assert_eq!(
                drawn(&term.picture(usize::MAX)),
                drawn(&term.picture(usize::MAX))
            );
        }
    }
}
