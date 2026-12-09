use std::time::Duration;
use tabmux_protocol::{
    read_frame, write_frame, ClientRequest, RequestEnvelope, ResponsePayload, ServerMessage,
    TabKind,
};
use tokio::net::UnixStream;

async fn rpc(
    reader: &mut tokio::net::unix::OwnedReadHalf,
    writer: &mut tokio::net::unix::OwnedWriteHalf,
    id: u64,
    request: ClientRequest,
) -> ResponsePayload {
    write_frame(writer, &RequestEnvelope { id, request })
        .await
        .unwrap();
    loop {
        let msg: ServerMessage = read_frame(reader).await.unwrap().expect("unexpected EOF");
        if let ServerMessage::Response { id: rid, payload } = msg {
            if rid == id {
                return payload;
            }
        }
    }
}

async fn connect_retry(sock: &std::path::Path) -> UnixStream {
    for _ in 0..40 {
        if let Ok(s) = UnixStream::connect(sock).await {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("could not connect to daemon at {}", sock.display());
}

#[tokio::test]
async fn detach_keeps_live_session_and_shutdown_restores_scrollback() {
    let tmp = tempfile::tempdir().unwrap();
    let sock = tmp.path().join("tabmux.sock");
    let data = tmp.path().join("data");
    let cfg = tmp.path().join("cfg");

    // 1. Start daemon #1
    let d1 = tokio::spawn(tabmuxd::server::run_daemon(
        sock.clone(),
        data.clone(),
        cfg.clone(),
    ));

    let stream = connect_retry(&sock).await;
    let (mut r, mut w) = stream.into_split();

    // Verify initial state has 1 workspace + 1 tab
    let state = match rpc(&mut r, &mut w, 1, ClientRequest::GetState).await {
        ResponsePayload::State { state } => state,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(state.workspaces.len(), 1);
    let ws_id = state.workspaces[0].id.clone();
    let tab_id = state.workspaces[0].tabs[0].id.clone();

    // Rename workspace & tab, add a second tab
    assert!(matches!(
        rpc(
            &mut r,
            &mut w,
            2,
            ClientRequest::RenameWorkspace {
                workspace_id: ws_id.clone(),
                name: "Backend".into(),
            }
        )
        .await,
        ResponsePayload::Ok
    ));
    assert!(matches!(
        rpc(
            &mut r,
            &mut w,
            3,
            ClientRequest::RenameTab {
                tab_id: tab_id.clone(),
                name: "api".into(),
            }
        )
        .await,
        ResponsePayload::Ok
    ));

    // Write a unique marker to the shell
    assert!(matches!(
        rpc(
            &mut r,
            &mut w,
            4,
            ClientRequest::WriteInput {
                tab_id: tab_id.clone(),
                data: b"echo TABMUX_LIVE_MARKER_123\n".to_vec(),
            }
        )
        .await,
        ResponsePayload::Ok
    ));

    // Wait briefly for shell to echo
    tokio::time::sleep(Duration::from_millis(350)).await;

    // 2. Detach (Option 2): drop connection completely without shutting down daemon
    drop(r);
    drop(w);
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Reconnect a brand new client to the same live daemon
    let stream2 = connect_retry(&sock).await;
    let (mut r2, mut w2) = stream2.into_split();
    let snap = match rpc(
        &mut r2,
        &mut w2,
        10,
        ClientRequest::AttachTab {
            tab_id: tab_id.clone(),
        },
    )
    .await
    {
        ResponsePayload::TabSnapshot { data, .. } => String::from_utf8_lossy(&data).into_owned(),
        other => panic!("unexpected attach response: {other:?}"),
    };
    assert!(
        snap.contains("TABMUX_LIVE_MARKER_123"),
        "expected marker in live reattach snapshot, got: {snap:?}"
    );

    // 3. Full Quit (Option 1): send Shutdown
    assert!(matches!(
        rpc(&mut r2, &mut w2, 11, ClientRequest::Shutdown).await,
        ResponsePayload::Ok
    ));
    drop(r2);
    drop(w2);
    d1.await.unwrap().unwrap();
    assert!(!sock.exists(), "socket should be cleaned up after Shutdown");

    // 4. Start daemon #2 on the same data_dir and verify Option 1 restore
    let d2 = tokio::spawn(tabmuxd::server::run_daemon(
        sock.clone(),
        data.clone(),
        cfg.clone(),
    ));
    let stream3 = connect_retry(&sock).await;
    let (mut r3, mut w3) = stream3.into_split();

    let restored = match rpc(&mut r3, &mut w3, 20, ClientRequest::GetState).await {
        ResponsePayload::State { state } => state,
        other => panic!("unexpected state: {other:?}"),
    };
    assert_eq!(restored.workspaces.len(), 1);
    assert_eq!(restored.workspaces[0].name, "Backend");
    assert_eq!(restored.workspaces[0].tabs[0].name, "api");

    let restored_snap = match rpc(
        &mut r3,
        &mut w3,
        21,
        ClientRequest::AttachTab {
            tab_id: restored.workspaces[0].tabs[0].id.clone(),
        },
    )
    .await
    {
        ResponsePayload::TabSnapshot { data, .. } => String::from_utf8_lossy(&data).into_owned(),
        other => panic!("unexpected attach response: {other:?}"),
    };
    assert!(
        restored_snap.contains("TABMUX_LIVE_MARKER_123"),
        "expected saved scrollback marker after full quit restore, got: {restored_snap:?}"
    );

    // Clean shutdown of daemon #2
    let _ = rpc(&mut r3, &mut w3, 22, ClientRequest::Shutdown).await;
    drop(r3);
    drop(w3);
    d2.await.unwrap().unwrap();
}

#[tokio::test]
async fn preview_tab_opens_beside_active_deduplicates_and_persists() {
    let tmp = tempfile::tempdir().unwrap();
    let sock = tmp.path().join("tabmux-preview.sock");
    let data = tmp.path().join("data");
    let cfg = tmp.path().join("cfg");
    let md_file = tmp.path().join("spec.md");
    std::fs::write(&md_file, "# Hello\n").unwrap();
    let md_path = md_file.to_string_lossy().into_owned();

    let d1 = tokio::spawn(tabmuxd::server::run_daemon(
        sock.clone(),
        data.clone(),
        cfg.clone(),
    ));
    let stream = connect_retry(&sock).await;
    let (mut r, mut w) = stream.into_split();

    let state = match rpc(&mut r, &mut w, 1, ClientRequest::GetState).await {
        ResponsePayload::State { state } => state,
        other => panic!("unexpected: {other:?}"),
    };
    let ws_id = state.workspaces[0].id.clone();
    let first_tab = state.workspaces[0].tabs[0].id.clone();

    // Open preview tab beside first_tab
    let created = match rpc(
        &mut r,
        &mut w,
        2,
        ClientRequest::OpenPreviewTab {
            workspace_id: Some(ws_id.clone()),
            source_tab_id: Some(first_tab.clone()),
            file_path: md_path.clone(),
            kind: TabKind::Markdown,
            name: None,
        },
    )
    .await
    {
        ResponsePayload::TabCreated { tab, .. } => tab,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(created.name, "spec.md");
    assert_eq!(created.kind, TabKind::Markdown);
    assert_eq!(created.file_path.as_deref(), Some(md_path.as_str()));

    // Opening the exact same file again reuses the existing tab instead of duplicating
    let reopened = match rpc(
        &mut r,
        &mut w,
        3,
        ClientRequest::OpenPreviewTab {
            workspace_id: Some(ws_id.clone()),
            source_tab_id: Some(first_tab.clone()),
            file_path: md_path.clone(),
            kind: TabKind::Markdown,
            name: None,
        },
    )
    .await
    {
        ResponsePayload::TabCreated { tab, .. } => tab,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(reopened.id, created.id);

    // Shutdown and verify preview tab restores cleanly on daemon #2
    let _ = rpc(&mut r, &mut w, 4, ClientRequest::Shutdown).await;
    drop(r);
    drop(w);
    d1.await.unwrap().unwrap();

    let d2 = tokio::spawn(tabmuxd::server::run_daemon(
        sock.clone(),
        data.clone(),
        cfg.clone(),
    ));
    let stream2 = connect_retry(&sock).await;
    let (mut r2, mut w2) = stream2.into_split();
    let restored = match rpc(&mut r2, &mut w2, 5, ClientRequest::GetState).await {
        ResponsePayload::State { state } => state,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(restored.workspaces[0].tabs.len(), 2);
    assert_eq!(restored.workspaces[0].tabs[1].kind, TabKind::Markdown);
    assert_eq!(
        restored.workspaces[0].tabs[1].file_path.as_deref(),
        Some(md_path.as_str())
    );

    let _ = rpc(&mut r2, &mut w2, 6, ClientRequest::Shutdown).await;
    drop(r2);
    drop(w2);
    d2.await.unwrap().unwrap();
}
