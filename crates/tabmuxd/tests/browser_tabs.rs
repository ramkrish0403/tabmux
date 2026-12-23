use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tabmux_protocol::{
    read_frame, write_frame, BrowserTab, ClientRequest, RequestEnvelope, ResponsePayload,
    ServerMessage, TabDto, TabKind, WorkspaceDto, DEFAULT_BROWSER_PROFILE_ID, MAX_BROWSER_URL_LEN,
};
use tabmuxd::manager::SessionManager;
use tokio::sync::broadcast;

struct Fixture {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    cfg: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("data")).unwrap();
        Self {
            data: root.join("data"),
            cfg: root.join("cfg"),
            _tmp: tmp,
        }
    }

    fn start(&self) -> SessionManager {
        SessionManager::new(
            self.data.clone(),
            self.cfg.clone(),
            broadcast::channel(256).0,
        )
    }
}

fn open(mgr: &mut SessionManager, ws: &str, source: Option<&str>, url: &str) -> TabDto {
    mgr.open_browser_tab(
        Some(ws.into()),
        source.map(str::to_string),
        url.into(),
        None,
        false,
    )
    .unwrap()
    .1
}

fn workspace(mgr: &mut SessionManager, id: &str) -> WorkspaceDto {
    let state = mgr.snapshot();
    state.workspaces.into_iter().find(|w| w.id == id).unwrap()
}

fn tab(mgr: &mut SessionManager, id: &str) -> TabDto {
    let state = mgr.snapshot();
    let mut tabs = state.workspaces.into_iter().flat_map(|w| w.tabs);
    tabs.find(|t| t.id == id).unwrap()
}

fn profile(tab: &TabDto) -> &str {
    &tab.browser.as_ref().unwrap().profile_id
}

#[test]
fn opens_beside_source_without_a_pty() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    assert!(mgr.snapshot().supports_browser_tabs);
    let ws = mgr.create_workspace(None, None).unwrap();
    let folder = fx.data.to_str().unwrap().to_string();
    let first = mgr.create_tab(&ws.id, None, Some(folder.clone())).unwrap();
    let last = mgr.create_tab(&ws.id, None, None).unwrap();

    let page = open(
        &mut mgr,
        &ws.id,
        Some(&first.id),
        "HTTP://LocalHost:3000/a?b=C#d",
    );
    assert_eq!(page.kind, TabKind::Browser);
    assert_eq!(page.name, "localhost:3000");
    let browser = page.browser.clone().unwrap();
    assert_eq!(browser.url, "http://localhost:3000/a?b=C#d");

    let now = workspace(&mut mgr, &ws.id);
    let order: Vec<_> = now.tabs.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(order, [&ws.tabs[0].id, &first.id, &page.id, &last.id]);
    assert_eq!(now.active_tab_id.as_deref(), Some(page.id.as_str()));
    assert_eq!(now.tabs[2].browser, page.browser);
    assert!(mgr.attach_tab(&page.id).unwrap().data.is_empty());

    // A shell opened from a page starts where the page's own source tab was.
    assert_eq!(mgr.create_tab(&ws.id, None, None).unwrap().cwd, folder);
    mgr.shutdown_all();
}

#[test]
fn profile_choice_order() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.create_workspace(None, None).unwrap();
    let shell = ws.tabs[0].id.clone();
    let url = "https://example.com/";

    let plain = open(&mut mgr, &ws.id, Some(&shell), url);
    assert_eq!(profile(&plain), DEFAULT_BROWSER_PROFILE_ID);

    mgr.set_workspace_browser_profile(&ws.id, Some("work".into()))
        .unwrap();
    assert_eq!(
        workspace(&mut mgr, &ws.id).browser_profile_id.as_deref(),
        Some("work")
    );
    let preferred = open(&mut mgr, &ws.id, Some(&shell), url);
    assert_eq!(profile(&preferred), "work");

    // A link inside a page stays in that page's profile.
    let linked = open(&mut mgr, &ws.id, Some(&plain.id), url);
    assert_eq!(profile(&linked), DEFAULT_BROWSER_PROFILE_ID);

    let explicit = mgr
        .open_browser_tab(
            Some(ws.id.clone()),
            Some(plain.id.clone()),
            url.into(),
            Some("client".into()),
            false,
        )
        .unwrap()
        .1;
    assert_eq!(profile(&explicit), "client");

    mgr.set_workspace_browser_profile(&ws.id, Some(DEFAULT_BROWSER_PROFILE_ID.into()))
        .unwrap();
    assert_eq!(workspace(&mut mgr, &ws.id).browser_profile_id, None);
    assert!(mgr.set_workspace_browser_profile("gone", None).is_err());
    mgr.shutdown_all();
}

#[test]
fn reuse_matches_requested_or_current_address() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.create_workspace(None, None).unwrap();
    let other_ws = mgr.create_workspace(None, None).unwrap();
    let mut again = |ws: &str, url: &str, profile: Option<&str>, reuse: bool| {
        let (ws_id, tab) = mgr
            .open_browser_tab(
                Some(ws.into()),
                None,
                url.into(),
                profile.map(str::to_string),
                reuse,
            )
            .unwrap();
        assert_eq!(ws_id, ws);
        let now = workspace(&mut mgr, ws);
        assert_eq!(now.active_tab_id.as_deref(), Some(tab.id.as_str()));
        if url == "http://localhost:3000" && !reuse && profile.is_none() {
            mgr.update_browser_tab(&tab.id, Some("http://localhost:3000/login".into()), None)
                .unwrap();
        }
        tab.id
    };
    let first = again(&ws.id, "http://localhost:3000", None, false);
    let elsewhere = again(&ws.id, "https://example.com/", None, false);
    assert_eq!(again(&ws.id, "http://localhost:3000/", None, true), first);
    assert_eq!(again(&ws.id, "https://example.com", None, true), elsewhere);
    assert_eq!(
        again(&ws.id, "http://localhost:3000/login", None, true),
        first
    );

    let fresh = [
        again(&ws.id, "http://localhost:3000/login", None, false),
        again(&ws.id, "http://localhost:3000/", Some("work"), true),
        again(&other_ws.id, "http://localhost:3000/", None, true),
        again(&ws.id, "http://localhost:3000/other", None, true),
    ];
    assert!(!fresh.contains(&first), "{fresh:?}");
    let blank = again(&ws.id, "about:blank", None, true);
    assert_ne!(again(&ws.id, "about:blank", None, true), blank);
    mgr.shutdown_all();
}

#[test]
fn rejects_non_web_addresses() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.snapshot().workspaces[0].id.clone();
    let page = open(&mut mgr, &ws, None, "about:blank");
    assert_eq!(page.name, "New tab");
    for bad in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "tauri://localhost",
        "about:config",
        "https://",
        "http:///x",
        "example.com",
        "",
    ] {
        let opened = mgr.open_browser_tab(Some(ws.clone()), None, bad.into(), None, false);
        assert!(opened.is_err(), "{bad}");
        assert!(
            mgr.update_browser_tab(&page.id, Some(bad.into()), None)
                .is_err(),
            "{bad}"
        );
    }
    assert_eq!(tab(&mut mgr, &page.id), page);
    mgr.shutdown_all();
}

#[test]
fn title_becomes_one_clean_line() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.snapshot().workspaces[0].id.clone();
    let page = open(&mut mgr, &ws, None, "about:blank").id;
    let mut named = |url: Option<&str>, title: Option<&str>| {
        mgr.update_browser_tab(&page, url.map(str::to_string), title.map(str::to_string))
            .unwrap();
        tab(&mut mgr, &page).name
    };
    // An untitled page is named after its site, also when only the address changes.
    assert_eq!(
        named(Some("http://localhost:3000/x"), None),
        "localhost:3000"
    );
    assert_eq!(named(Some("https://u:p@a.example/"), None), "a.example");
    assert_eq!(named(None, Some("  A\n\u{7}B ")), "A B");
    assert_eq!(named(Some("https://b.example/"), None), "A B");
    assert_eq!(named(None, Some(" \n ")), "b.example");
    assert_eq!(named(None, Some(&"é".repeat(500))), "é".repeat(200));
    assert_eq!(named(Some("about:blank"), Some("")), "New tab");
    assert!(mgr.update_browser_tab("gone", None, None).is_err());
    let shell = mgr.snapshot().workspaces[0].tabs[0].id.clone();
    assert!(mgr
        .update_browser_tab(&shell, None, Some("x".into()))
        .is_err());
    mgr.shutdown_all();
}

#[test]
fn renamed_tab_keeps_its_name() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.snapshot().workspaces[0].id.clone();
    let page = open(&mut mgr, &ws, None, "https://example.com/").id;
    mgr.rename_tab(&page, "Docs".into()).unwrap();
    mgr.update_browser_tab(
        &page,
        Some("https://example.com/2".into()),
        Some("Other".into()),
    )
    .unwrap();
    let now = tab(&mut mgr, &page);
    assert_eq!(now.name, "Docs");
    assert_eq!(now.browser.unwrap().url, "https://example.com/2");
    mgr.shutdown_all();
}

#[test]
fn unchanged_page_details_send_nothing() {
    let fx = Fixture::new();
    let events = broadcast::channel(256).0;
    let mut mgr = SessionManager::new(fx.data.clone(), fx.cfg.clone(), events.clone());
    let ws = mgr.snapshot().workspaces[0].id.clone();
    let page = open(&mut mgr, &ws, None, "https://example.com/").id;
    let details = || {
        (
            Some("https://example.com/".to_string()),
            Some("Example".to_string()),
        )
    };
    let states = |rx: &mut broadcast::Receiver<_>| {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|e| matches!(e, tabmux_protocol::ServerEvent::StateChanged { .. }))
            .count()
    };
    let mut rx = events.subscribe();
    let (url, title) = details();
    mgr.update_browser_tab(&page, url, title).unwrap();
    assert_eq!(states(&mut rx), 1);
    let (url, title) = details();
    mgr.update_browser_tab(&page, url, title).unwrap();
    assert_eq!(states(&mut rx), 0);
    mgr.shutdown_all();
}

#[test]
fn survives_restart_in_order() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.create_workspace(None, None).unwrap();
    let page = mgr
        .open_browser_tab(
            Some(ws.id.clone()),
            None,
            "http://localhost:3000/".into(),
            Some("client".into()),
            false,
        )
        .unwrap()
        .1;
    mgr.update_browser_tab(&page.id, Some("http://localhost:3000/login".into()), None)
        .unwrap();
    mgr.rename_tab(&page.id, "App".into()).unwrap();
    let last = mgr.create_tab(&ws.id, None, None).unwrap();
    mgr.set_workspace_browser_profile(&ws.id, Some("work".into()))
        .unwrap();
    mgr.shutdown_all();

    let mut mgr = fx.start();
    let now = workspace(&mut mgr, &ws.id);
    let order: Vec<_> = now.tabs.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(order, [&ws.tabs[0].id, &page.id, &last.id]);
    assert_eq!(now.browser_profile_id.as_deref(), Some("work"));
    assert_eq!(now.tabs[1].name, "App");
    assert_eq!(
        now.tabs[1].browser,
        Some(BrowserTab {
            requested_url: "http://localhost:3000/".into(),
            url: "http://localhost:3000/login".into(),
            profile_id: "client".into(),
            renamed: true,
        })
    );
    mgr.shutdown_all();
}

#[test]
fn browser_only_workspace_survives_restart() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.create_workspace(Some("Reading".into()), None).unwrap();
    let page = open(&mut mgr, &ws.id, None, "https://example.com/");
    mgr.close_tab(&ws.tabs[0].id).unwrap();
    mgr.shutdown_all();

    let mut mgr = fx.start();
    let now = workspace(&mut mgr, &ws.id);
    assert_eq!(now.name, "Reading");
    assert_eq!(now.tabs, [page]);
    mgr.shutdown_all();
}

#[test]
fn closing_the_last_tab_opens_a_shell() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.snapshot().workspaces[0].clone();
    let page = open(&mut mgr, &ws.id, None, "https://example.com/");
    mgr.close_tab(&ws.tabs[0].id).unwrap();
    mgr.close_tab(&page.id).unwrap();
    let now = workspace(&mut mgr, &ws.id);
    assert_eq!(now.tabs.len(), 1);
    assert_eq!(now.tabs[0].kind, TabKind::Terminal);
    assert!(mgr.write_input(&page.id, b"x").is_err());
    assert!(mgr.write_input(&now.tabs[0].id, b"x").is_ok());
    mgr.shutdown_all();
}

/// A page can give itself an address of many megabytes. Saving it would make every
/// state message too large to send, also after a restart.
#[test]
fn refuses_addresses_that_are_too_long() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.snapshot().workspaces[0].id.clone();
    let address = |len: usize| format!("https://example.com/{}", "x".repeat(len - 20));
    let longest = open(&mut mgr, &ws, None, &address(MAX_BROWSER_URL_LEN));
    let too_long = address(MAX_BROWSER_URL_LEN + 1);

    let opened = mgr.open_browser_tab(Some(ws), None, too_long.clone(), None, false);
    let refused = opened.unwrap_err();
    assert!(refused.len() < 200, "the message repeats the address");
    let updated = mgr.update_browser_tab(&longest.id, Some(too_long), None);
    assert!(updated.is_err());
    assert_eq!(tab(&mut mgr, &longest.id), longest);
    mgr.shutdown_all();
}

#[test]
fn preview_tabs_cannot_be_browser_tabs() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let opened = mgr.open_preview_tab(None, None, "/tmp/x.md".into(), TabKind::Browser, None);
    assert!(opened.is_err());
    mgr.shutdown_all();
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn session_file_is_private() {
    let fx = Fixture::new();
    // A leftover from an interrupted save by an older version.
    let leftover = fx.data.join("session.json.tmp");
    std::fs::write(&leftover, "old").unwrap();
    std::fs::set_permissions(&leftover, std::fs::Permissions::from_mode(0o644)).unwrap();
    fx.start().shutdown_all();
    assert_eq!(mode(&fx.data.join("session.json")), 0o600);
}

#[test]
fn backs_up_old_session_once() {
    let fx = Fixture::new();
    fx.start().shutdown_all();
    let backup = fx.data.join("session.json.before-browser-tabs");
    assert!(!backup.exists(), "nothing to back up on a fresh install");
    let old = std::fs::read(fx.data.join("session.json")).unwrap();

    let mut mgr = fx.start();
    let ws = mgr.snapshot().workspaces[0].id.clone();
    open(&mut mgr, &ws, None, "https://example.com/");
    mgr.shutdown_all();
    assert_eq!(std::fs::read(&backup).unwrap(), old);
    assert_eq!(mode(&backup), 0o600);

    fx.start().shutdown_all();
    assert_eq!(std::fs::read(&backup).unwrap(), old);
}

#[tokio::test]
async fn requests_reach_the_manager_over_the_socket() {
    let fx = Fixture::new();
    let sock = fx.data.join("t.sock");
    let daemon = tokio::spawn(tabmuxd::server::run_daemon(
        sock.clone(),
        fx.data.clone(),
        fx.cfg.clone(),
    ));
    let stream = loop {
        match tokio::net::UnixStream::connect(&sock).await {
            Ok(s) => break s,
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
        }
    };
    let (mut r, mut w) = stream.into_split();
    let mut next = 0;
    let mut ask = async |request: ClientRequest| {
        next += 1;
        write_frame(&mut w, &RequestEnvelope { id: next, request })
            .await
            .unwrap();
        loop {
            match read_frame::<_, ServerMessage>(&mut r).await.unwrap() {
                Some(ServerMessage::Response { id, payload }) if id == next => return payload,
                Some(_) => {}
                None => panic!("daemon closed the connection"),
            }
        }
    };
    let opened = ask(ClientRequest::OpenBrowserTab {
        workspace_id: None,
        source_tab_id: None,
        url: "https://example.com/".into(),
        profile_id: None,
        reuse: false,
    })
    .await;
    let ResponsePayload::TabCreated { workspace_id, tab } = opened else {
        panic!("{opened:?}");
    };
    let saved = std::fs::read_to_string(fx.data.join("session.json")).unwrap();
    assert!(saved.contains(&tab.id), "a new tab is saved right away");
    let updated = ask(ClientRequest::UpdateBrowserTab {
        tab_id: tab.id.clone(),
        url: None,
        title: Some("Docs".into()),
    })
    .await;
    assert!(matches!(updated, ResponsePayload::Ok), "{updated:?}");
    let set = ask(ClientRequest::SetWorkspaceBrowserProfile {
        workspace_id,
        profile_id: Some("work".into()),
    })
    .await;
    assert!(matches!(set, ResponsePayload::Ok), "{set:?}");
    let ResponsePayload::State { state } = ask(ClientRequest::GetState).await else {
        panic!("no state");
    };
    let ws = &state.workspaces[0];
    assert_eq!(ws.browser_profile_id.as_deref(), Some("work"));
    assert!(ws.tabs.iter().any(|t| t.id == tab.id && t.name == "Docs"));
    // A state that does not fit in one message must not cost the connection.
    for ws in 0..2 {
        if ws == 1 {
            ask(ClientRequest::CreateWorkspace {
                name: None,
                cwd: None,
                laptop_id: None,
            })
            .await;
        }
        let ResponsePayload::State { state } = ask(ClientRequest::GetState).await else {
            panic!("no state");
        };
        ask(ClientRequest::RenameWorkspace {
            workspace_id: state.workspaces[ws].id.clone(),
            name: "x".repeat(9 * 1024 * 1024),
        })
        .await;
    }
    let refused = ask(ClientRequest::GetState).await;
    assert!(matches!(refused, ResponsePayload::Error { .. }));
    let alive = ask(ClientRequest::Ping).await;
    assert!(matches!(alive, ResponsePayload::Pong));
    ask(ClientRequest::Shutdown).await;
    daemon.await.unwrap().unwrap();
}
