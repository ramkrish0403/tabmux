use tabmux_protocol::TabKind;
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
fn remembers_which_files_were_opened_last() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (data, cfg) = (root.join("data"), root.join("cfg"));
    let start = || SessionManager::new(data.clone(), cfg.clone(), broadcast::channel(64).0);
    let mut mgr = start();
    let ws = mgr.create_workspace(None, None).unwrap();
    let mut open = |name: &str| {
        let kind = TabKind::Markdown;
        let opened = mgr.open_preview_tab(Some(ws.id.clone()), None, name.into(), kind, None);
        opened.unwrap().1.id
    };
    let tab = open("/a.md");
    open("/b.md");
    assert_eq!(open("/a.md"), tab);
    mgr.close_tab(&tab).unwrap();
    mgr.shutdown_all();
    let mut restored = start();
    assert_eq!(restored.traces_of(&ws.id).opened, ["/a.md", "/b.md"]);
    for n in 0..50 {
        restored.remember_opened(&ws.id, format!("/{n}.md"));
    }
    assert_eq!(restored.traces_of(&ws.id).opened.len(), 10);
    restored.shutdown_all();
}
