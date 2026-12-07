mod daemon_client;

use daemon_client::DaemonClient;
use std::sync::Arc;
use tabmux_protocol::{ClientRequest, ResponsePayload, ServerEvent, StateSnapshot, TabDto, WorkspaceDto};
use tauri::{ipc::Channel, AppHandle, State};
use tokio::sync::Mutex;

struct AppState {
    client: Arc<Mutex<Option<Arc<DaemonClient>>>>,
}

impl AppState {
    async fn client(&self) -> Result<Arc<DaemonClient>, String> {
        let mut guard = self.client.lock().await;
        if let Some(c) = guard.as_ref() {
            return Ok(Arc::clone(c));
        }
        let connected = Arc::new(DaemonClient::connect_or_spawn().await?);
        *guard = Some(Arc::clone(&connected));
        Ok(connected)
    }
}

#[tauri::command]
async fn connect_stream(
    state: State<'_, AppState>,
    on_event: Channel<ServerEvent>,
) -> Result<StateSnapshot, String> {
    let client = state.client().await?;
    client.set_event_channel(on_event).await;
    match client.request(ClientRequest::GetState).await? {
        ResponsePayload::State { state } => Ok(state),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn attach_tab(state: State<'_, AppState>, tab_id: String) -> Result<Vec<u8>, String> {
    let client = state.client().await?;
    match client.request(ClientRequest::AttachTab { tab_id }).await? {
        ResponsePayload::TabSnapshot { data, .. } => Ok(data),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn create_workspace(
    state: State<'_, AppState>,
    name: Option<String>,
    cwd: Option<String>,
) -> Result<WorkspaceDto, String> {
    let client = state.client().await?;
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
    state: State<'_, AppState>,
    workspace_id: String,
    name: String,
) -> Result<(), String> {
    let client = state.client().await?;
    expect_ok(
        client
            .request(ClientRequest::RenameWorkspace { workspace_id, name })
            .await?,
    )
}

#[tauri::command]
async fn close_workspace(
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<(), String> {
    let client = state.client().await?;
    expect_ok(
        client
            .request(ClientRequest::CloseWorkspace { workspace_id })
            .await?,
    )
}

#[tauri::command]
async fn select_workspace(
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<(), String> {
    let client = state.client().await?;
    expect_ok(
        client
            .request(ClientRequest::SelectWorkspace { workspace_id })
            .await?,
    )
}

#[tauri::command]
async fn create_tab(
    state: State<'_, AppState>,
    workspace_id: String,
    name: Option<String>,
    cwd: Option<String>,
) -> Result<TabDto, String> {
    let client = state.client().await?;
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
    state: State<'_, AppState>,
    tab_id: String,
    name: String,
) -> Result<(), String> {
    let client = state.client().await?;
    expect_ok(
        client
            .request(ClientRequest::RenameTab { tab_id, name })
            .await?,
    )
}

#[tauri::command]
async fn close_tab(state: State<'_, AppState>, tab_id: String) -> Result<(), String> {
    let client = state.client().await?;
    expect_ok(client.request(ClientRequest::CloseTab { tab_id }).await?)
}

#[tauri::command]
async fn select_tab(
    state: State<'_, AppState>,
    workspace_id: String,
    tab_id: String,
) -> Result<(), String> {
    let client = state.client().await?;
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
async fn restart_tab(state: State<'_, AppState>, tab_id: String) -> Result<(), String> {
    let client = state.client().await?;
    expect_ok(client.request(ClientRequest::RestartTab { tab_id }).await?)
}

#[tauri::command]
async fn write_input(
    state: State<'_, AppState>,
    tab_id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    let client = state.client().await?;
    expect_ok(
        client
            .request(ClientRequest::WriteInput { tab_id, data })
            .await?,
    )
}

#[tauri::command]
async fn resize_tab(
    state: State<'_, AppState>,
    tab_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let client = state.client().await?;
    expect_ok(
        client
            .request(ClientRequest::ResizeTab { tab_id, cols, rows })
            .await?,
    )
}

/// Option 2 (Detach / Restart): exit the GUI while leaving tabmuxd & live shells running.
#[tauri::command]
async fn detach_app(app: AppHandle) -> Result<(), String> {
    app.exit(0);
    Ok(())
}

/// Option 1 (Full Quit): snapshot scrollback/cwd/agents, shut down tabmuxd cleanly (0 MB RAM), exit.
#[tauri::command]
async fn full_quit(state: State<'_, AppState>, app: AppHandle) -> Result<(), String> {
    if let Ok(client) = state.client().await {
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
            detach_app,
            full_quit,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tabmux");
}
