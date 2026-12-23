use std::time::{Duration, Instant};
use tabmuxd::{
    config::shell_quote,
    manager::SessionManager,
    persistence::{load_session, save_session_atomic},
};
use tokio::sync::broadcast;

#[test]
fn same_folder_agents_save_independent_ids_and_bindings_expire_with_the_process() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let data = root.join("data");
    let cfg = root.join("cfg");
    let mut mgr = SessionManager::new(data.clone(), cfg, broadcast::channel(64).0);
    let ws = mgr
        .create_workspace(None, Some(root.display().to_string()))
        .unwrap();
    let first = &ws.tabs[0].id;
    let second = mgr.create_tab(&ws.id, None, None).unwrap().id;
    let presence = root.join("antigravity-cli/presence");
    std::fs::create_dir_all(&presence).unwrap();
    // Mock the client with a shell process holding a UUID lock, without launching a real agent.
    let script = root.join("agy");
    std::fs::write(&script, "exec 7<\"$1\"\nread -r done\n").unwrap();
    let ids = [
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    ];
    for (tab, id) in [first, &second].into_iter().zip(&ids) {
        let lock = presence.join(format!("{id}.lock"));
        std::fs::write(&lock, "").unwrap();
        let cmd = format!(
            "/bin/sh {} {}\n",
            shell_quote(script.to_str().unwrap()),
            shell_quote(lock.to_str().unwrap())
        );
        mgr.write_input(tab, cmd.as_bytes()).unwrap();
    }

    let saved_ids = || {
        load_session(&data).unwrap().workspaces[1]
            .tabs
            .iter()
            .map(|t| t.agent.as_ref().and_then(|a| a.session_id.clone()))
            .collect::<Vec<_>>()
    };
    let wait_for = |mgr: &mut SessionManager, expected: [Option<String>; 2]| {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            mgr.save_session().unwrap();
            let actual = saved_ids();
            if actual == expected {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "expected {expected:?}, got {actual:?}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    wait_for(&mut mgr, ids.clone().map(Some));
    assert!(mgr.bind_session(first, "bad input").is_err());
    let pinned = uuid::Uuid::new_v4().to_string();
    mgr.bind_session(first, &pinned).unwrap();
    assert_eq!(saved_ids(), [Some(pinned), Some(ids[1].clone())]);
    mgr.write_input(first, b"done\n").unwrap();
    wait_for(&mut mgr, [None, Some(ids[1].clone())]);
    mgr.shutdown_all();
}

#[test]
fn restore_only_runs_distinct_exact_sessions_across_workspaces() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let cfg = tmp.path().join("cfg");
    let start = || SessionManager::new(data.clone(), cfg.clone(), broadcast::channel(64).0);
    let mut mgr = start();
    let ws = mgr.snapshot().workspaces.remove(0);
    let second = mgr.create_tab(&ws.id, None, None).unwrap();
    let unknown = mgr.create_tab(&ws.id, None, None).unwrap();
    let other = mgr
        .create_workspace(None, Some(tmp.path().display().to_string()))
        .unwrap();
    mgr.shutdown_all();

    // Use a harmless shell builtin in place of a real coding agent.
    std::fs::write(
        cfg.join("config.json"),
        r#"{"agent_resume_rules":[{"name":"echo","continue_args":["latest"],"resume_id_args":["session","{id}"]}]}"#,
    )
    .unwrap();
    let mut saved = load_session(&data).unwrap();
    for (tab, id) in saved.workspaces.iter_mut().flat_map(|w| &mut w.tabs).zip([
        Some("first"),
        Some("second"),
        None,
        Some("first"),
    ]) {
        tab.agent = Some(tabmux_protocol::DetectedAgent {
            tool: "echo".into(),
            session_id: id.map(str::to_owned),
        });
    }
    save_session_atomic(&data, &saved).unwrap();
    let mut restored = start();
    for (tab, expected) in [
        (&ws.tabs[0], "resuming session: echo session first"),
        (&second, "resuming session: echo session second"),
        (&unknown, "Select a session manually"),
        (&other.tabs[0], "Select a session manually"),
    ] {
        let bytes = restored.attach_tab(&tab.id).unwrap();
        let output = String::from_utf8_lossy(&bytes.data);
        assert!(output.contains(expected), "{output}");
        assert!(!output.contains("echo latest"));
        if expected.starts_with("Select") {
            assert!(!output.contains("resuming session:"));
        }
    }
    restored.shutdown_all();
}
