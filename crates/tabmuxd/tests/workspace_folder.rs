use tabmuxd::manager::SessionManager;
use tabmuxd::persistence::{load_session, save_session_atomic};
use tokio::sync::broadcast;

#[test]
fn workspace_folder_survives_restore_without_duplicating_tabs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let data = root.join("data");
    let cfg = root.join("cfg");
    let start = || SessionManager::new(data.clone(), cfg.clone(), broadcast::channel(64).0);
    let project = root.to_str().unwrap().to_owned();
    let nested = root.join("nested");
    std::fs::create_dir(&nested).unwrap();
    let nested = nested.to_str().unwrap().to_owned();

    let mut mgr = start();
    let ws = mgr.create_workspace(None, Some(project.clone())).unwrap();
    assert_eq!(ws.tabs[0].cwd, project);
    let other = mgr
        .create_tab(&ws.id, Some("shell".into()), Some(nested.clone()))
        .unwrap();
    assert_eq!(other.cwd, nested);
    assert_eq!(mgr.create_tab(&ws.id, None, None).unwrap().cwd, project);
    mgr.set_workspace_folder(&ws.id, nested.clone()).unwrap();
    assert!(mgr.set_workspace_folder(&ws.id, "relative".into()).is_err());
    mgr.shutdown_all();

    let mut saved = load_session(&data).unwrap();
    let tabs = &mut saved.workspaces[1].tabs;
    assert_eq!(tabs[0].cwd, project);
    tabs.push(tabs[0].clone());
    save_session_atomic(&data, &saved).unwrap();
    let mut restored = start();
    let snapshot = restored.snapshot();
    let restored_ws = &snapshot.workspaces[1];
    assert_eq!(restored_ws.tabs.len(), 3);
    assert_eq!(restored_ws.tabs[1].id, other.id);
    assert_eq!(restored_ws.folder.as_ref(), Some(&nested));
    assert_eq!(restored.create_tab(&ws.id, None, None).unwrap().cwd, nested);
    restored.shutdown_all();
}

#[test]
fn repeated_agent_command_runs_once_but_both_shells_are_restored() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let cfg = tmp.path().join("cfg");
    let start = || SessionManager::new(data.clone(), cfg.clone(), broadcast::channel(64).0);
    let mut mgr = start();
    let ws = mgr.snapshot().workspaces.remove(0);
    let second = mgr.create_tab(&ws.id, None, None).unwrap();
    mgr.shutdown_all();

    // Use a harmless shell builtin in place of a real coding agent.
    std::fs::write(
        cfg.join("config.json"),
        r#"{"agent_resume_rules":[{"name":"echo","continue_args":["test"]}]}"#,
    )
    .unwrap();
    let mut saved = load_session(&data).unwrap();
    for tab in &mut saved.workspaces[0].tabs {
        tab.agent = Some(tabmux_protocol::DetectedAgent {
            tool: "echo".into(),
            session_id: None,
        });
    }
    save_session_atomic(&data, &saved).unwrap();
    let mut restored = start();
    let first_output = restored.attach_tab(&ws.tabs[0].id).unwrap();
    let second_output = restored.attach_tab(&second.id).unwrap();
    assert!(String::from_utf8_lossy(&first_output).contains("resuming session: echo test"));
    assert!(String::from_utf8_lossy(&second_output).contains("Select a session manually"));
    restored.shutdown_all();
}
