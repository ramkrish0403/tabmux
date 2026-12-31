//! Moving and pinning tabs. See `src/manager/arrange.rs`.
use std::time::{Duration, Instant};
use tabmux_protocol::{ServerEvent, StateSnapshot, TabKind};
use tabmuxd::manager::SessionManager;
use tokio::sync::broadcast;

struct Fixture {
    tmp: tempfile::TempDir,
    mgr: SessionManager,
    events: broadcast::Receiver<ServerEvent>,
}

impl Fixture {
    /// Two workspaces. The first has the tabs a, b and c, the second has d. Selected are b
    /// in the first and the first itself.
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let (mgr, events) = Self::start(&tmp);
        let mut fx = Self { tmp, mgr, events };
        let first = fx.state().workspaces[0].id.clone();
        fx.mgr.rename_workspace(&first, "one".into()).unwrap();
        let a = fx.state().workspaces[0].tabs[0].id.clone();
        fx.mgr.rename_tab(&a, "a".into()).unwrap();
        for name in ["b", "c"] {
            fx.mgr.create_tab(&first, Some(name.into()), None).unwrap();
        }
        let two = fx.mgr.create_workspace(Some("two".into()), None).unwrap();
        fx.mgr.rename_tab(&two.tabs[0].id, "d".into()).unwrap();
        let b = fx.id("b");
        fx.mgr.select_tab(&first, &b).unwrap();
        fx
    }

    fn start(tmp: &tempfile::TempDir) -> (SessionManager, broadcast::Receiver<ServerEvent>) {
        let (sender, events) = broadcast::channel(256);
        let (data, cfg) = (tmp.path().join("data"), tmp.path().join("cfg"));
        (SessionManager::new(data, cfg, sender), events)
    }

    fn restart(&mut self) {
        self.mgr.shutdown_all();
        (self.mgr, self.events) = Self::start(&self.tmp);
    }

    fn state(&mut self) -> StateSnapshot {
        self.mgr.snapshot()
    }

    fn id(&mut self, name: &str) -> String {
        let all = self.state().workspaces.into_iter();
        let mut tabs = all.flat_map(|ws| ws.tabs);
        tabs.find(|t| t.name == name).unwrap().id
    }

    fn workspace(&mut self, name: &str) -> String {
        let mut all = self.state().workspaces.into_iter();
        all.find(|ws| ws.name == name).unwrap().id
    }

    fn move_tab(&mut self, tab: &str, to: &str, before: Option<&str>) -> Result<(), String> {
        let (tab, to) = (self.id(tab), self.workspace(to));
        let before = before.map(|name| self.id(name));
        self.mgr.move_tab(&tab, &to, before.as_deref())
    }

    fn pin(&mut self, tab: &str, rank: Option<u64>) {
        let tab = self.id(tab);
        self.mgr.pin_tab(&tab, rank).unwrap();
    }

    /// All tabs by workspace, for example `>one: a >b c | two: >d`. What is selected has
    /// an arrow.
    fn shows(&mut self) -> String {
        let state = self.state();
        let arrow = |on: bool| if on { ">" } else { "" };
        let all = state.workspaces.iter().map(|ws| {
            let tabs = ws.tabs.iter().map(|t| {
                let is_active = Some(&t.id) == ws.active_tab_id.as_ref();
                format!("{}{}", arrow(is_active), t.name)
            });
            let tabs: Vec<_> = tabs.collect();
            let is_active = Some(&ws.id) == state.active_workspace_id.as_ref();
            format!("{}{}: {}", arrow(is_active), ws.name, tabs.join(" "))
        });
        all.collect::<Vec<_>>().join(" | ")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.mgr.shutdown_all();
    }
}

#[test]
fn a_tab_gets_another_place_in_its_workspace() {
    let mut fx = Fixture::new();
    assert_eq!(fx.shows(), ">one: a >b c | two: >d");
    fx.move_tab("c", "one", Some("a")).unwrap();
    assert_eq!(fx.shows(), ">one: c a >b | two: >d");
    fx.move_tab("c", "one", Some("b")).unwrap();
    assert_eq!(fx.shows(), ">one: a c >b | two: >d");
    fx.move_tab("a", "one", None).unwrap();
    assert_eq!(fx.shows(), ">one: c >b a | two: >d");
    // Where it is already.
    fx.move_tab("b", "one", Some("b")).unwrap();
    fx.move_tab("a", "one", None).unwrap();
    assert_eq!(fx.shows(), ">one: c >b a | two: >d");
    // The other tab was closed meanwhile.
    let (tab, ws) = (fx.id("c"), fx.workspace("one"));
    fx.mgr.move_tab(&tab, &ws, Some("gone")).unwrap();
    assert_eq!(fx.shows(), ">one: >b a c | two: >d");
}

#[test]
fn moving_a_tab_leaves_the_view_alone() {
    let mut fx = Fixture::new();
    fx.move_tab("a", "two", None).unwrap();
    assert_eq!(fx.shows(), ">one: >b c | two: >d a");
    fx.move_tab("c", "two", Some("d")).unwrap();
    assert_eq!(fx.shows(), ">one: >b | two: c >d a");
    // The one selected in a workspace that is not on the screen.
    fx.move_tab("d", "one", None).unwrap();
    assert_eq!(fx.shows(), ">one: >b d | two: c >a");
}

#[test]
fn the_view_goes_along_with_the_tab_it_shows() {
    let mut fx = Fixture::new();
    fx.move_tab("b", "two", Some("d")).unwrap();
    assert_eq!(fx.shows(), "one: a >c | >two: >b d");
}

#[test]
fn a_workspace_closes_with_its_last_tab() {
    let mut fx = Fixture::new();
    fx.move_tab("d", "one", Some("a")).unwrap();
    assert_eq!(fx.shows(), ">one: d a >b c");

    // Also if it is the one on the screen.
    let three = fx.mgr.create_workspace(Some("three".into()), None).unwrap();
    fx.mgr.rename_tab(&three.tabs[0].id, "e".into()).unwrap();
    fx.move_tab("e", "one", None).unwrap();
    assert_eq!(fx.shows(), ">one: d a b c >e");
}

#[test]
fn what_runs_in_a_moved_tab_goes_on() {
    let mut fx = Fixture::new();
    let file = fx.tmp.path().join("said");
    let tab = fx.id("b");
    let write = |fx: &mut Fixture, text: String| {
        let _ = std::fs::remove_file(&file);
        fx.mgr.write_input(&tab, text.as_bytes()).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while !std::fs::read_to_string(&file).is_ok_and(|said| said.ends_with('\n')) {
            assert!(Instant::now() < end, "the shell does not answer");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::read_to_string(&file).unwrap()
    };
    let path = file.display();
    write(&mut fx, format!("MARK=still-here; echo set > {path}\n"));
    fx.move_tab("b", "two", None).unwrap();
    let said = write(&mut fx, format!("echo $MARK > {path}\n"));
    assert_eq!(said, "still-here\n");
}

#[test]
fn refuses_what_does_not_exist() {
    let mut fx = Fixture::new();
    let (tab, one) = (fx.id("a"), fx.workspace("one"));
    assert!(fx.mgr.move_tab(&tab, "gone", None).is_err());
    assert!(fx.mgr.move_tab("gone", &one, None).is_err());
    assert!(fx.mgr.pin_tab("gone", Some(1)).is_err());
    assert_eq!(fx.shows(), ">one: a >b c | two: >d");
}

#[test]
fn a_pin_goes_where_its_tab_goes() {
    let mut fx = Fixture::new();
    let pins = |fx: &mut Fixture| {
        let all = fx.state().workspaces.into_iter().flat_map(|ws| ws.tabs);
        all.filter_map(|t| Some((t.name, t.pinned?)))
            .collect::<Vec<_>>()
    };
    fx.pin("c", Some(1_800_000_000_000_000));
    fx.pin("d", Some(7));
    let both = [("c".to_string(), 1_800_000_000_000_000), ("d".into(), 7)];
    assert_eq!(pins(&mut fx), both);
    fx.move_tab("c", "two", Some("d")).unwrap();
    assert_eq!(pins(&mut fx), both);
    fx.pin("d", None);
    assert_eq!(pins(&mut fx), both[..1]);
}

#[test]
fn everything_is_the_same_after_a_restart() {
    let mut fx = Fixture::new();
    let one = fx.workspace("one");
    let page = ("https://example.com/".to_string(), None, false);
    let open = fx
        .mgr
        .open_browser_tab(Some(one.clone()), None, page.0, page.1, page.2);
    fx.mgr
        .rename_tab(&open.unwrap().1.id, "page".into())
        .unwrap();
    let file = fx.tmp.path().join("notes.md");
    std::fs::write(&file, "# Notes").unwrap();
    let file = file.to_str().unwrap().to_string();
    fx.mgr
        .open_preview_tab(
            Some(one),
            None,
            file,
            TabKind::Markdown,
            Some("file".into()),
        )
        .unwrap();
    for (rank, name) in ["a", "page", "file"].into_iter().enumerate() {
        fx.pin(name, Some(rank as u64 + 1));
    }
    fx.move_tab("page", "two", Some("d")).unwrap();
    fx.move_tab("c", "one", Some("a")).unwrap();
    let before = fx.shows();
    let pins = |fx: &mut Fixture| {
        let all = fx.state().workspaces.into_iter().flat_map(|ws| ws.tabs);
        all.map(|t| (t.name, t.pinned)).collect::<Vec<_>>()
    };
    let pinned = pins(&mut fx);
    assert_eq!(pinned.iter().filter(|(_, rank)| rank.is_some()).count(), 3);

    fx.restart();
    assert_eq!(fx.shows(), before);
    assert_eq!(pins(&mut fx), pinned);
}

/// Everybody hears about it once, and nobody if nothing changed.
#[test]
fn says_so_once() {
    let mut fx = Fixture::new();
    let states = |fx: &mut Fixture| {
        let mut count = 0;
        while let Ok(event) = fx.events.try_recv() {
            count += usize::from(matches!(event, ServerEvent::StateChanged { .. }));
        }
        count
    };
    states(&mut fx);
    fx.move_tab("a", "two", None).unwrap();
    assert_eq!(states(&mut fx), 1);
    fx.pin("a", Some(5));
    assert_eq!(states(&mut fx), 1);
    fx.pin("a", Some(5));
    fx.move_tab("a", "two", None).unwrap();
    assert_eq!(states(&mut fx), 0);
    assert!(fx.state().supports_arranging_tabs);
}
