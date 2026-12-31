use crate::laptops::{Errand, Laptops};
use crate::manager::SessionManager;
use crate::phone::messages::Reader;
use crate::phone::{Phone, Tailscale};
use crate::pty::Snapshot;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tabmux_protocol::{
    read_frame, write_frame, ClientRequest, ProtocolError, RequestEnvelope, ResponsePayload,
    ServerEvent, ServerMessage,
};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::{broadcast, mpsc, Mutex, Notify};

pub async fn run_daemon(
    socket_path: PathBuf,
    data_dir: PathBuf,
    config_dir: PathBuf,
) -> std::io::Result<()> {
    // Probe existing socket: if a live daemon responds, exit cleanly; otherwise unlink stale socket.
    if socket_path.exists() {
        match UnixStream::connect(&socket_path).await {
            Ok(_) => {
                tracing::info!("tabmuxd already running at {}", socket_path.display());
                return Ok(());
            }
            Err(_) => {
                let _ = std::fs::remove_file(&socket_path);
            }
        }
    }

    if let Some(parent) = socket_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    // The system stops a service this way, and everything when it shuts down.
    let mut terminated = signal(SignalKind::terminate())?;
    let mut interrupted = signal(SignalKind::interrupt())?;

    let listener = UnixListener::bind(&socket_path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));
    }

    let (events_tx, _) = broadcast::channel::<ServerEvent>(1024);
    let manager = Arc::new(Mutex::new(SessionManager::new(
        data_dir.clone(),
        config_dir,
        events_tx.clone(),
    )));
    let autosave_secs = manager.lock().await.autosave_interval_secs();
    let shutdown_notify = Arc::new(Notify::new());
    let phone = Phone::start(Arc::clone(&manager), data_dir, Tailscale::find());
    let laptops = Laptops::start(Arc::clone(&manager), Arc::clone(&phone)).await;
    let mut windows = 0;

    // Periodic autosave task for crash/reboot resilience
    {
        let mgr = Arc::clone(&manager);
        let notify = Arc::clone(&shutdown_notify);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(autosave_secs));
            interval.tick().await;
            loop {
                tokio::select! {
                    _ = interval.tick() => {
                        let mut guard = mgr.lock().await;
                        if let Err(e) = guard.save_session() {
                            tracing::warn!("autosave failed: {e}");
                        }
                    }
                    _ = notify.notified() => break,
                }
            }
        });
    }

    // Tells the windows when a program asks for the user or stops asking.
    {
        let mgr = Arc::clone(&manager);
        let changed = manager.lock().await.attention_changed();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = changed.notified() => {
                        mgr.lock().await.emit_state();
                        // A program can report as fast as it can write.
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                    _ = interval.tick() => {
                        let mut mgr = mgr.lock().await;
                        mgr.drop_ended_reports();
                        mgr.notice_agents();
                        mgr.notice_names();
                    }
                }
            }
        });
    }

    // Listens all the time. Otherwise it would miss this while somebody connects.
    let shutdown = shutdown_notify.notified();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            accept_res = listener.accept() => {
                match accept_res {
                    Ok((stream, _)) => {
                        let mgr = Arc::clone(&manager);
                        let tx = events_tx.clone();
                        let notify = Arc::clone(&shutdown_notify);
                        let phone = Arc::clone(&phone);
                        let laptops = Arc::clone(&laptops);
                        windows += 1;
                        let window = windows;
                        tokio::spawn(async move {
                            let others = (phone, Arc::clone(&laptops));
                            handle_client(stream, window, Arc::clone(&mgr), others, tx, notify).await;
                            // Nobody looks at a window that is gone.
                            laptops.close_window(window);
                            mgr.lock().await.close_window(window);
                        });
                    }
                    Err(e) => {
                        tracing::error!("accept error: {e}");
                    }
                }
            }
            () = &mut shutdown => break,
            _ = terminated.recv() => {
                manager.lock().await.shutdown_all();
                break;
            }
            _ = interrupted.recv() => {
                manager.lock().await.shutdown_all();
                break;
            }
        }
    }

    cleanup_socket(&socket_path);
    Ok(())
}

fn done(result: Result<(), String>) -> ResponsePayload {
    match result {
        Ok(()) => ResponsePayload::Ok,
        Err(message) => ResponsePayload::Error { message },
    }
}

fn cleanup_socket(path: &Path) {
    let _ = std::fs::remove_file(path);
}

async fn handle_client(
    stream: UnixStream,
    window: u64,
    manager: Arc<Mutex<SessionManager>>,
    (phone, laptops): (Arc<Phone>, Arc<Laptops>),
    events_tx: broadcast::Sender<ServerEvent>,
    shutdown_notify: Arc<Notify>,
) {
    let peer_pid = stream
        .peer_cred()
        .ok()
        .and_then(|cred| cred.pid())
        .and_then(|pid| u32::try_from(pid).ok());
    let (mut reader, mut writer) = stream.into_split();
    let (out_tx, mut out_rx) = mpsc::channel::<ServerMessage>(256);

    // Writer task
    let writer_handle = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let mut sent = write_frame(&mut writer, &msg).await;
            // Nothing was sent, so only this message is lost.
            if let Err(e @ ProtocolError::FrameTooLarge(_)) = &sent {
                tracing::warn!("message not sent: {e}");
                let ServerMessage::Response { id, .. } = msg else {
                    continue;
                };
                let message = e.to_string();
                let payload = ResponsePayload::Error { message };
                sent = write_frame(&mut writer, &ServerMessage::Response { id, payload }).await;
            }
            if sent.is_err() {
                break;
            }
        }
    });

    // Event forwarder task
    let mut events_rx = events_tx.subscribe();
    let event_out_tx = out_tx.clone();
    let event_handle = tokio::spawn(async move {
        loop {
            match events_rx.recv().await {
                Ok(event) => {
                    if event_out_tx
                        .send(ServerMessage::Event { event })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    // Request reader loop
    while let Ok(Some(envelope)) = read_frame::<_, RequestEnvelope>(&mut reader).await {
        let mut trigger_shutdown = false;
        let id = envelope.id;
        let request = match Errand::from(envelope.request) {
            Err(own) => own,
            Ok(Errand::Quick(request)) => {
                let payload = laptops.quick(window, request).await;
                let _ = out_tx.send(ServerMessage::Response { id, payload }).await;
                continue;
            }
            Ok(Errand::Slow(request)) => {
                let (laptops, out_tx) = (Arc::clone(&laptops), out_tx.clone());
                tokio::spawn(async move {
                    let payload = laptops.slow(request).await;
                    let _ = out_tx.send(ServerMessage::Response { id, payload }).await;
                });
                continue;
            }
        };
        let payload = match request {
            // Looks at the disk, and nothing should wait for that.
            ClientRequest::ListFiles { workspace_id } => {
                let (phone, out_tx) = (Arc::clone(&phone), out_tx.clone());
                tokio::spawn(async move {
                    let payload = match phone.files_of(Reader::WINDOW, &workspace_id).await {
                        Ok(files) => ResponsePayload::ListedFiles { files },
                        Err(message) => ResponsePayload::Error { message },
                    };
                    let _ = out_tx.send(ServerMessage::Response { id, payload }).await;
                });
                continue;
            }
            ClientRequest::CreateTab {
                workspace_id,
                name,
                agent: Some(agent),
                ..
            } => match phone.open_agent(&workspace_id, name, &agent).await {
                Ok(tab) => ResponsePayload::TabCreated { workspace_id, tab },
                Err(message) => ResponsePayload::Error { message },
            },
            ClientRequest::SetPhone { enabled } => done(phone.set(enabled).await),
            ClientRequest::SetStayAwake { when, .. } => done(phone.stay_awake_when(when).await),
            ClientRequest::AnswerPhone { request_id, allow } => {
                done(phone.answer(&request_id, allow).await)
            }
            ClientRequest::ForgetPhone { device_id } => done(phone.forget(&device_id).await),
            request => {
                let mut mgr = manager.lock().await;
                match request {
                    ClientRequest::Ping => ResponsePayload::Pong,
                    ClientRequest::GetState => ResponsePayload::State {
                        state: mgr.snapshot(),
                    },
                    ClientRequest::AttachTab { tab_id } => match mgr.attach_tab(&tab_id) {
                        Ok(Snapshot { data, sizes }) => ResponsePayload::TabSnapshot {
                            tab_id,
                            data,
                            sizes,
                        },
                        Err(message) => ResponsePayload::Error { message },
                    },
                    ClientRequest::CreateWorkspace { name, cwd, .. } => {
                        match mgr.create_workspace(name, cwd) {
                            Ok(workspace) => {
                                let _ = mgr.save_session();
                                ResponsePayload::WorkspaceCreated { workspace }
                            }
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::SetWorkspaceFolder {
                        workspace_id,
                        folder,
                    } => {
                        match mgr
                            .set_workspace_folder(&workspace_id, folder)
                            .and_then(|_| mgr.save_session())
                        {
                            Ok(()) => ResponsePayload::Ok,
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::RenameWorkspace { workspace_id, name } => {
                        match mgr.rename_workspace(&workspace_id, name) {
                            Ok(()) => {
                                let _ = mgr.save_session();
                                ResponsePayload::Ok
                            }
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::CloseWorkspace { workspace_id } => {
                        match mgr.close_workspace(&workspace_id) {
                            Ok(()) => {
                                let _ = mgr.save_session();
                                ResponsePayload::Ok
                            }
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::SelectWorkspace { workspace_id } => {
                        match mgr.select_workspace(&workspace_id) {
                            Ok(()) => ResponsePayload::Ok,
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::CreateTab {
                        workspace_id,
                        name,
                        cwd,
                        ..
                    } => match mgr.create_tab(&workspace_id, name, cwd) {
                        Ok(tab) => {
                            let _ = mgr.save_session();
                            ResponsePayload::TabCreated { workspace_id, tab }
                        }
                        Err(message) => ResponsePayload::Error { message },
                    },
                    ClientRequest::OpenPreviewTab {
                        workspace_id,
                        source_tab_id,
                        file_path,
                        kind,
                        name,
                    } => match mgr.open_preview_tab(
                        workspace_id,
                        source_tab_id,
                        file_path,
                        kind,
                        name,
                    ) {
                        Ok((workspace_id, tab)) => {
                            let _ = mgr.save_session();
                            ResponsePayload::TabCreated { workspace_id, tab }
                        }
                        Err(message) => ResponsePayload::Error { message },
                    },
                    ClientRequest::OpenBrowserTab {
                        workspace_id,
                        source_tab_id,
                        url,
                        profile_id,
                        reuse,
                    } => match mgr.open_browser_tab(
                        workspace_id,
                        source_tab_id,
                        url,
                        profile_id,
                        reuse,
                    ) {
                        Ok((workspace_id, tab)) => {
                            let _ = mgr.save_session();
                            ResponsePayload::TabCreated { workspace_id, tab }
                        }
                        Err(message) => ResponsePayload::Error { message },
                    },
                    // Pages can update often, so these are saved with the next autosave or quit.
                    ClientRequest::UpdateBrowserTab { tab_id, url, title } => {
                        match mgr.update_browser_tab(&tab_id, url, title) {
                            Ok(()) => ResponsePayload::Ok,
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::SetWorkspaceBrowserProfile {
                        workspace_id,
                        profile_id,
                    } => match mgr.set_workspace_browser_profile(&workspace_id, profile_id) {
                        Ok(()) => {
                            let _ = mgr.save_session();
                            ResponsePayload::Ok
                        }
                        Err(message) => ResponsePayload::Error { message },
                    },
                    ClientRequest::ReportSession {
                        tab_id,
                        tool,
                        session_id,
                    } => {
                        let result = peer_pid
                            .ok_or_else(|| "Missing hook process ID".to_string())
                            .and_then(|pid| mgr.report_session(&tab_id, &session_id, &tool, pid));
                        match result {
                            Ok(()) => ResponsePayload::Ok,
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::BindSession { tab_id, session_id } => {
                        match mgr.bind_session(&tab_id, &session_id) {
                            Ok(()) => ResponsePayload::Ok,
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::RenameTab { tab_id, name } => {
                        match mgr.rename_tab(&tab_id, name) {
                            Ok(()) => {
                                let _ = mgr.save_session();
                                ResponsePayload::Ok
                            }
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::CloseTab { tab_id } => match mgr.close_tab(&tab_id) {
                        Ok(()) => {
                            let _ = mgr.save_session();
                            ResponsePayload::Ok
                        }
                        Err(message) => ResponsePayload::Error { message },
                    },
                    ClientRequest::PinTab { tab_id, rank } => {
                        done(mgr.pin_tab(&tab_id, rank).and_then(|()| mgr.save_session()))
                    }
                    ClientRequest::MoveTab {
                        tab_id,
                        workspace_id,
                        before,
                    } => done(
                        mgr.move_tab(&tab_id, &workspace_id, before.as_deref())
                            .and_then(|()| mgr.save_session()),
                    ),
                    ClientRequest::SelectTab {
                        workspace_id,
                        tab_id,
                    } => match mgr.select_tab(&workspace_id, &tab_id) {
                        Ok(()) => ResponsePayload::Ok,
                        Err(message) => ResponsePayload::Error { message },
                    },
                    ClientRequest::RestartTab { tab_id } => match mgr.restart_tab(&tab_id) {
                        Ok(()) => ResponsePayload::Ok,
                        Err(message) => ResponsePayload::Error { message },
                    },
                    ClientRequest::WriteInput { tab_id, data } => {
                        match mgr.write_input(&tab_id, &data) {
                            Ok(()) => ResponsePayload::Ok,
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::ResizeTab { tab_id, cols, rows } => {
                        match mgr.resize_tab(&tab_id, cols, rows) {
                            Ok(()) => ResponsePayload::Ok,
                            Err(message) => ResponsePayload::Error { message },
                        }
                    }
                    ClientRequest::UseTabHere { tab_id } => match mgr.use_tab_here(&tab_id) {
                        Ok(()) => ResponsePayload::Ok,
                        Err(message) => ResponsePayload::Error { message },
                    },
                    ClientRequest::SetWindowFocus { focused } => {
                        mgr.set_window_focus(window, focused);
                        ResponsePayload::Ok
                    }
                    ClientRequest::SetPhone { .. }
                    | ClientRequest::SetStayAwake { .. }
                    | ClientRequest::AnswerPhone { .. }
                    | ClientRequest::ForgetPhone { .. }
                    | ClientRequest::ConnectLaptop { .. }
                    | ClientRequest::StopConnecting { .. }
                    | ClientRequest::ForgetLaptop { .. }
                    | ClientRequest::ListFolder { .. }
                    | ClientRequest::ListFiles { .. }
                    | ClientRequest::FindFiles { .. }
                    | ClientRequest::GetFile { .. } => unreachable!("answered above"),
                    ClientRequest::SaveSession => match mgr.save_session() {
                        Ok(()) => ResponsePayload::Ok,
                        Err(message) => ResponsePayload::Error { message },
                    },
                    ClientRequest::Shutdown => {
                        mgr.shutdown_all();
                        trigger_shutdown = true;
                        ResponsePayload::Ok
                    }
                }
            }
        };

        let _ = out_tx.send(ServerMessage::Response { id, payload }).await;

        if trigger_shutdown {
            // Brief yield so the Ok response flushes to the client before socket closes.
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            shutdown_notify.notify_waiters();
            break;
        }
    }

    drop(out_tx);
    event_handle.abort();
    let _ = writer_handle.await;
}
