mod daemon_client;
pub mod update;

use daemon_client::DaemonClient;
use std::process::Stdio;
use std::sync::Arc;
use tabmux_protocol::{ClientRequest, ResponsePayload, ServerEvent, StateSnapshot, TabDto, WorkspaceDto};
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tokio::sync::Mutex;

struct AppState {
    client: Arc<Mutex<Option<Arc<DaemonClient>>>>,
}

impl AppState {
    async fn existing_client(&self) -> Option<Arc<DaemonClient>> {
        self.client.lock().await.as_ref().map(Arc::clone)
    }

    async fn client(&self, app: &AppHandle) -> Result<Arc<DaemonClient>, String> {
        let mut guard = self.client.lock().await;
        if let Some(c) = guard.as_ref() {
            return Ok(Arc::clone(c));
        }
        let connected = Arc::new(DaemonClient::connect_or_spawn(app.clone()).await?);
        *guard = Some(Arc::clone(&connected));
        Ok(connected)
    }
}

#[tauri::command]
async fn connect_stream(
    app: AppHandle,
    state: State<'_, AppState>,
    on_event: Channel<ServerEvent>,
) -> Result<StateSnapshot, String> {
    let client = state.client(&app).await?;
    client.set_event_channel(on_event).await;
    match client.request(ClientRequest::GetState).await? {
        ResponsePayload::State { state } => Ok(state),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn attach_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
) -> Result<Vec<u8>, String> {
    let client = state.client(&app).await?;
    match client.request(ClientRequest::AttachTab { tab_id }).await? {
        ResponsePayload::TabSnapshot { data, .. } => Ok(data),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn create_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    name: Option<String>,
    cwd: Option<String>,
) -> Result<WorkspaceDto, String> {
    let client = state.client(&app).await?;
    match client
        .request(ClientRequest::CreateWorkspace { name, cwd })
        .await?
    {
        ResponsePayload::WorkspaceCreated { workspace } => Ok(workspace),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn rename_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    name: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::RenameWorkspace { workspace_id, name })
            .await?,
    )
}

#[tauri::command]
async fn close_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::CloseWorkspace { workspace_id })
            .await?,
    )
}

#[tauri::command]
async fn select_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::SelectWorkspace { workspace_id })
            .await?,
    )
}

#[tauri::command]
async fn create_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    name: Option<String>,
    cwd: Option<String>,
) -> Result<TabDto, String> {
    let client = state.client(&app).await?;
    match client
        .request(ClientRequest::CreateTab {
            workspace_id,
            name,
            cwd,
        })
        .await?
    {
        ResponsePayload::TabCreated { tab, .. } => Ok(tab),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn rename_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
    name: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::RenameTab { tab_id, name })
            .await?,
    )
}

#[tauri::command]
async fn close_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(client.request(ClientRequest::CloseTab { tab_id }).await?)
}

#[tauri::command]
async fn select_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    tab_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::SelectTab {
                workspace_id,
                tab_id,
            })
            .await?,
    )
}

#[tauri::command]
async fn restart_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(client.request(ClientRequest::RestartTab { tab_id }).await?)
}

#[tauri::command]
async fn write_input(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::WriteInput { tab_id, data })
            .await?,
    )
}

#[tauri::command]
async fn resize_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::ResizeTab { tab_id, cols, rows })
            .await?,
    )
}

/// Read plain text from the OS clipboard natively (avoids WebKitGTK navigator.clipboard blocks).
#[tauri::command]
async fn read_clipboard(app: AppHandle) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let clip = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
            let text = clip.wait_for_text().map(|s| s.to_string()).unwrap_or_default();
            let _ = tx.send(text);
        })
        .map_err(|e| format!("failed to schedule clipboard read: {e}"))?;
        rx.await
            .map_err(|_| "clipboard read cancelled".to_string())
    }

    #[cfg(target_os = "macos")]
    {
        let _ = app;
        let out = std::process::Command::new("pbpaste")
            .output()
            .map_err(|e| format!("pbpaste failed: {e}"))?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = app;
        Ok(String::new())
    }
}

/// Write plain text to the OS clipboard natively.
#[tauri::command]
async fn write_clipboard(app: AppHandle, text: String) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let clip = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
            clip.set_text(&text);
            clip.store();
            let _ = tx.send(());
        })
        .map_err(|e| format!("failed to schedule clipboard write: {e}"))?;
        rx.await
            .map_err(|_| "clipboard write cancelled".to_string())
    }

    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        let _ = app;
        let mut child = std::process::Command::new("pbcopy")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| format!("pbcopy failed: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (app, text);
        Ok(())
    }
}

/// Resolve the executable path to relaunch, stripping Linux's ` (deleted)` suffix
/// when the binary on disk has been replaced by an in-place package upgrade.
fn resolve_relaunch_exe() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("failed to locate current executable: {e}"))?;
    if let Some(raw) = exe.to_str() {
        if let Some(cleaned) = raw.strip_suffix(" (deleted)") {
            let p = std::path::PathBuf::from(cleaned);
            if p.exists() {
                return Ok(p);
            }
        }
    }
    Ok(exe)
}

/// Option 2 (Restart UI): spawn a fresh GUI instance and exit this one,
/// leaving tabmuxd and all live shells/agents running untouched.
#[tauri::command]
async fn restart_ui(app: AppHandle) -> Result<(), String> {
    let exe = resolve_relaunch_exe()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }

    cmd.spawn()
        .map_err(|e| format!("failed to spawn new tabmux window: {e}"))?;
    app.exit(0);
    Ok(())
}

/// Option 1 (Full Quit): snapshot scrollback/cwd/agents, shut down tabmuxd cleanly (0 MB RAM), exit.
#[tauri::command]
async fn full_quit(state: State<'_, AppState>, app: AppHandle) -> Result<(), String> {
    if let Some(client) = state.existing_client().await {
        let _ = client.request(ClientRequest::Shutdown).await;
    }
    app.exit(0);
    Ok(())
}

fn expect_ok(resp: ResponsePayload) -> Result<(), String> {
    match resp {
        ResponsePayload::Ok => Ok(()),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            client: Arc::new(Mutex::new(None)),
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let app = window.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = app.state::<AppState>();
                    if let Some(client) = state.existing_client().await {
                        let _ = client.request(ClientRequest::Shutdown).await;
                    }
                    app.exit(0);
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            connect_stream,
            attach_tab,
            create_workspace,
            rename_workspace,
            close_workspace,
            select_workspace,
            create_tab,
            rename_tab,
            close_tab,
            select_tab,
            restart_tab,
            write_input,
            resize_tab,
            read_clipboard,
            write_clipboard,
            restart_ui,
            full_quit,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tabmux");
}
