mod browser;
#[cfg(target_os = "macos")]
mod cli_install;
mod daemon_client;
#[cfg(target_os = "macos")]
mod menu;
pub mod preview;
pub mod update;

use daemon_client::DaemonClient;
use preview::{PreviewFileContent, PreviewHttpServer};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tabmux_protocol::files::{resolve_preview_path, ResolvedPreview};
use tabmux_protocol::{
    ClientRequest, FileDto, FolderDto, ListedFile, ResponsePayload, ServerEvent, SizeChange, StateSnapshot, StayAwake, TabDto,
    WorkspaceDto,
};
use tauri::{ipc::Channel, AppHandle, Emitter, EventTarget, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::Mutex;

/// `args` start with a command that `tabmuxd` knows.
pub fn run_daemon_command(args: &[String]) -> Result<std::process::ExitStatus, String> {
    std::process::Command::new(daemon_client::find_daemon_binary()?)
        .args(args)
        .status()
        .map_err(|e| e.to_string())
}

struct AppState {
    client: Arc<Mutex<Option<Arc<DaemonClient>>>>,
    preview_server: PreviewHttpServer,
    /// The window should close, and nobody has said yet that it asks the user first.
    is_closing: AtomicBool,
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

#[derive(serde::Serialize)]
struct TabSnapshot {
    data: Vec<u8>,
    sizes: Vec<SizeChange>,
}

#[tauri::command]
async fn attach_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
) -> Result<TabSnapshot, String> {
    let client = state.client(&app).await?;
    match client.request(ClientRequest::AttachTab { tab_id }).await? {
        ResponsePayload::TabSnapshot { data, sizes, .. } => Ok(TabSnapshot { data, sizes }),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn tab_cwd(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
) -> Result<String, String> {
    let client = state.client(&app).await?;
    match client.request(ClientRequest::GetState).await? {
        ResponsePayload::State { state } => state
            .workspaces
            .into_iter()
            .chain(
                state
                    .laptops
                    .into_iter()
                    .flatten()
                    .flat_map(|l| l.workspaces),
            )
            .flat_map(|ws| ws.tabs)
            .find(|tab| tab.id == tab_id)
            .map(|tab| tab.cwd)
            .ok_or_else(|| "Tab no longer exists".into()),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn pick_workspace_folder(
    // Not `WebviewWindow`: that fails once the window also holds a web page.
    window: tauri::Window,
    initial: Option<String>,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let mut picker = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose workspace folder");
    if let Some(path) = initial.filter(|p| Path::new(p).is_dir()) {
        picker = picker.set_directory(path);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    picker.pick_folder(move |path| {
        let _ = tx.send(path);
    });
    let Some(path) = rx.await.map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    path.into_path()
        .map_err(|e| e.to_string())?
        .into_os_string()
        .into_string()
        .map(Some)
        .map_err(|_| "Folder path must be UTF-8".into())
}

/// Shows a native message. One drawn by the interface could be hidden under a web page.
#[tauri::command]
fn show_message(window: tauri::Window, text: String) {
    use tauri_plugin_dialog::DialogExt;
    window
        .dialog()
        .message(text)
        .title("tabmux")
        .parent(&window)
        .show(|_| {});
}

/// Asks a yes-or-no question in a native window.
#[tauri::command]
async fn confirm_message(
    window: tauri::Window,
    text: String,
    confirm: String,
) -> Result<bool, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
    let (tx, rx) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .message(text)
        .title("tabmux")
        .buttons(MessageDialogButtons::OkCancelCustom(
            confirm,
            "Cancel".into(),
        ))
        .parent(&window)
        .show(move |yes| {
            let _ = tx.send(yes);
        });
    rx.await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_workspace_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    folder: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::SetWorkspaceFolder {
                workspace_id,
                folder,
            })
            .await?,
    )
}

#[tauri::command]
async fn create_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    name: Option<String>,
    cwd: Option<String>,
    laptop_id: Option<String>,
) -> Result<WorkspaceDto, String> {
    let client = state.client(&app).await?;
    let request = ClientRequest::CreateWorkspace {
        name,
        cwd,
        laptop_id,
    };
    match client.request(request).await? {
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
    agent: Option<String>,
) -> Result<TabDto, String> {
    let client = state.client(&app).await?;
    match client
        .request(ClientRequest::CreateTab {
            workspace_id,
            name,
            cwd,
            agent,
        })
        .await?
    {
        ResponsePayload::TabCreated { tab, .. } => Ok(tab),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

/// Which of the names are files that can be previewed, here or on another laptop.
#[tauri::command]
async fn resolve_preview_paths(
    app: AppHandle,
    state: State<'_, AppState>,
    base_cwd: String,
    candidates: Vec<String>,
    laptop_id: Option<String>,
) -> Result<Vec<ResolvedPreview>, String> {
    let Some(laptop_id) = laptop_id else {
        let candidates = candidates.iter();
        return Ok(candidates.filter_map(|raw| resolve_preview_path(raw, &base_cwd)).collect());
    };
    let request = ClientRequest::FindFiles { laptop_id, folder: base_cwd, names: candidates };
    match state.client(&app).await?.request(request).await? {
        ResponsePayload::Files { files } => Ok(files),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

/// Opens a file that `resolve_preview_paths` found.
#[tauri::command]
async fn open_preview_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: Option<String>,
    source_tab_id: Option<String>,
    file: ResolvedPreview,
) -> Result<TabDto, String> {
    let request = ClientRequest::OpenPreviewTab {
        workspace_id,
        source_tab_id,
        file_path: file.canonical_path,
        kind: file.kind,
        name: Some(file.file_name),
    };
    match state.client(&app).await?.request(request).await? {
        ResponsePayload::TabCreated { tab, .. } => Ok(tab),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn read_preview_file(
    app: AppHandle,
    state: State<'_, AppState>,
    file_path: String,
    laptop_id: Option<String>,
) -> Result<PreviewFileContent, String> {
    match laptop_id {
        Some(laptop) => {
            let file = far_file(&*state.client(&app).await?, laptop, file_path).await?;
            state.preview_server.read_far(file).await
        }
        None => state.preview_server.read_own(&file_path).await,
    }
}

/// Changes when the file does, or something its page loaded.
#[tauri::command]
async fn preview_version(
    app: AppHandle,
    state: State<'_, AppState>,
    file_path: String,
    laptop_id: Option<String>,
) -> Result<Option<u64>, String> {
    match laptop_id {
        Some(laptop) => {
            let file = far_file(&*state.client(&app).await?, laptop, file_path).await?;
            Ok(Some(file.version))
        }
        None => Ok(state.preview_server.own_version(&file_path)),
    }
}

async fn far_file(
    client: &DaemonClient,
    laptop_id: String,
    path: String,
) -> Result<FileDto, String> {
    match client.request(ClientRequest::GetFile { laptop_id, path }).await? {
        ResponsePayload::File { file } => Ok(file),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("only http:// and https:// URLs can be opened externally".into());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| format!("failed to open URL: {e}"))
}

#[tauri::command]
async fn bind_session(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    let session_id = read_clipboard(app).await?;
    if session_id.len() > 64 {
        return Err("Copy only the chat ID (UUID) and try again.".into());
    }
    expect_ok(
        client
            .request(ClientRequest::BindSession { tab_id, session_id })
            .await?,
    )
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
async fn pin_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
    rank: Option<u64>,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    let request = ClientRequest::PinTab { tab_id, rank };
    expect_ok(client.request(request).await?)
}

#[tauri::command]
async fn move_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
    workspace_id: String,
    before: Option<String>,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    let request = ClientRequest::MoveTab {
        tab_id,
        workspace_id,
        before,
    };
    expect_ok(client.request(request).await?)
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

// The next ones need a daemon that knows about phones. An older one drops the connection.

/// Takes a terminal's size back from a phone.
#[tauri::command]
async fn use_tab_here(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(client.request(ClientRequest::UseTabHere { tab_id }).await?)
}

#[tauri::command]
async fn set_window_focus(
    app: AppHandle,
    state: State<'_, AppState>,
    focused: bool,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::SetWindowFocus { focused })
            .await?,
    )
}

#[tauri::command]
async fn set_phone(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: Option<bool>,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(client.request(ClientRequest::SetPhone { enabled }).await?)
}

/// On this computer if no other is named.
#[tauri::command]
async fn set_stay_awake(
    app: AppHandle,
    state: State<'_, AppState>,
    laptop_id: Option<String>,
    when: StayAwake,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    let request = ClientRequest::SetStayAwake { laptop_id, when };
    expect_ok(client.request(request).await?)
}

#[tauri::command]
async fn answer_phone(
    app: AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    allow: bool,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::AnswerPhone { request_id, allow })
            .await?,
    )
}

#[tauri::command]
async fn connect_laptop(
    app: AppHandle,
    state: State<'_, AppState>,
    laptop_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    let request = ClientRequest::ConnectLaptop { laptop_id };
    expect_ok(client.request(request).await?)
}

#[tauri::command]
async fn stop_connecting(
    app: AppHandle,
    state: State<'_, AppState>,
    laptop_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    let request = ClientRequest::StopConnecting { laptop_id };
    expect_ok(client.request(request).await?)
}

#[tauri::command]
async fn forget_laptop(
    app: AppHandle,
    state: State<'_, AppState>,
    laptop_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    let request = ClientRequest::ForgetLaptop { laptop_id };
    expect_ok(client.request(request).await?)
}

/// The files to show in a workspace, those opened last first.
#[tauri::command]
async fn list_files(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<Vec<ListedFile>, String> {
    let client = state.client(&app).await?;
    match client.request(ClientRequest::ListFiles { workspace_id }).await? {
        ResponsePayload::ListedFiles { files } => Ok(files),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn list_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    laptop_id: String,
    path: Option<String>,
) -> Result<FolderDto, String> {
    let client = state.client(&app).await?;
    let request = ClientRequest::ListFolder { laptop_id, path };
    match client.request(request).await? {
        ResponsePayload::Folder { folder } => Ok(folder),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
async fn forget_phone(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
) -> Result<(), String> {
    let client = state.client(&app).await?;
    expect_ok(
        client
            .request(ClientRequest::ForgetPhone { device_id })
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
            let text = clip
                .wait_for_text()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let _ = tx.send(text);
        })
        .map_err(|e| format!("failed to schedule clipboard read: {e}"))?;
        rx.await.map_err(|_| "clipboard read cancelled".to_string())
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
    let exe =
        std::env::current_exe().map_err(|e| format!("failed to locate current executable: {e}"))?;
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
    // The new window needs the login folders, so stop using them first.
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let browser = handle.state::<browser::Browser>();
        browser.pages.close_all(&handle);
        browser.release();
        let _ = tx.send(());
    })
    .map_err(|e| e.to_string())?;
    let _ = rx.await;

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
async fn full_quit(app: AppHandle) {
    if let Some(client) = app.state::<AppState>().existing_client().await {
        let _ = client.request(ClientRequest::Shutdown).await;
    }
    app.exit(0);
}

/// Closes the window and nothing else. `tabmuxd` and everything in the terminals goes on.
#[tauri::command]
fn close_window(app: AppHandle) {
    app.exit(0);
}

/// Lets the interface ask whether everything may go on without the window. If it does not
/// react, only the window closes: that loses nothing.
async fn ask_to_close(app: AppHandle) {
    let is_closing = &app.state::<AppState>().is_closing;
    is_closing.store(true, Ordering::Relaxed);
    if let Some(window) = app.get_window("main") {
        // From the menu bar or a dock it can be asked while nobody sees it.
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    let _ = app.emit_to(EventTarget::webview("main"), "close-window", ());
    tokio::time::sleep(Duration::from_secs(2)).await;
    if is_closing.load(Ordering::Relaxed) {
        app.exit(0);
    }
}

#[tauri::command]
fn asks_before_closing(state: State<'_, AppState>) {
    state.is_closing.store(false, Ordering::Relaxed);
}

fn expect_ok(resp: ResponsePayload) -> Result<(), String> {
    match resp {
        ResponsePayload::Ok => Ok(()),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

/// Whether closing this window closes the app, after asking about the shells. Login
/// popups are windows too, and closing one must only close that popup.
fn quits_app(window_label: &str) -> bool {
    window_label == "main"
}

/// Makes `tabmux` a command in every terminal, and tells how that went. macOS may ask for the
/// password, so this must not hold up the window.
#[cfg(target_os = "macos")]
fn install_cli(app: AppHandle) {
    use cli_install::InstallOutcome;
    std::thread::spawn(move || {
        let text = match cli_install::install_cli() {
            Ok(InstallOutcome::Installed(path)) => {
                format!("Shell command 'tabmux' installed at {}.", path.display())
            }
            Ok(InstallOutcome::AlreadyInstalled(path)) => {
                format!("Shell command 'tabmux' is already installed at {}.", path.display())
            }
            Ok(InstallOutcome::Canceled) => return,
            Err(err) => err,
        };
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(window) = handle.get_window("main") {
                show_message(window, text);
            }
        });
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "macos")]
    cli_install::leave_link();
    #[cfg(target_os = "linux")]
    if gtk::init().is_err() {
        eprintln!(
            "There is no screen here for the window of tabmux.\n\
             To use tabmux here from your phone or laptop: tabmux server on"
        );
        std::process::exit(1);
    }
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder
        .on_web_content_process_terminate(browser::view_stopped)
        .menu(menu::build)
        .on_menu_event(|app, event| {
            if event.id() == menu::QUIT {
                tauri::async_runtime::spawn(ask_to_close(app.clone()));
            } else if event.id() == menu::INSTALL_CLI {
                install_cli(app.clone());
            }
        });
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            client: Arc::new(Mutex::new(None)),
            preview_server: PreviewHttpServer::default(),
            is_closing: AtomicBool::new(false),
        })
        .manage(browser::Browser::new(
            tabmux_protocol::default_data_dir().join("browser"),
        ))
        .setup(|app| Ok(browser::start(app.handle())?))
        .on_window_event(|window, event| {
            if !quits_app(window.label()) {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                tauri::async_runtime::spawn(ask_to_close(window.app_handle().clone()));
            }
        })
        .invoke_handler(tauri::generate_handler![
            connect_stream,
            attach_tab,
            tab_cwd,
            pick_workspace_folder,
            show_message,
            confirm_message,
            set_workspace_folder,
            create_workspace,
            rename_workspace,
            close_workspace,
            select_workspace,
            create_tab,
            resolve_preview_paths,
            open_preview_tab,
            read_preview_file,
            preview_version,
            open_external_url,
            bind_session,
            rename_tab,
            pin_tab,
            move_tab,
            close_tab,
            select_tab,
            restart_tab,
            write_input,
            resize_tab,
            use_tab_here,
            set_window_focus,
            set_phone,
            set_stay_awake,
            answer_phone,
            forget_phone,
            connect_laptop,
            stop_connecting,
            forget_laptop,
            list_folder,
            list_files,
            read_clipboard,
            write_clipboard,
            restart_ui,
            full_quit,
            close_window,
            asks_before_closing,
            browser::browser_availability,
            browser::browser_show,
            browser::browser_set_rect,
            #[cfg(target_os = "linux")]
            browser::browser_cut_out,
            browser::browser_hide_all,
            browser::browser_retain,
            browser::browser_navigate,
            browser::browser_go,
            browser::browser_zoom,
            browser::browser_focus,
            browser::browser_profiles,
            browser::browser_icons,
            browser::browser_profile_create,
            browser::browser_profile_rename,
            browser::browser_profile_delete,
            browser::open_browser_tab,
            browser::set_workspace_browser_profile,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tabmux")
        .run(|_, event| {
            if let tauri::RunEvent::Exit = event {
                browser::save_logins();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    // Closing a login popup must never stop the user's shells.
    #[test]
    fn only_main_window_quits() {
        assert!(quits_app("main"));
        for other in ["popup-0", "main-2", ""] {
            assert!(!quits_app(other), "{other:?}");
        }
    }

    // A `windows` entry would cover web pages too, since they live in the main window.
    #[test]
    fn capability_covers_only_the_interface() {
        let raw = include_str!("../capabilities/default.json");
        let capability: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert_eq!(capability["webviews"], serde_json::json!(["main"]));
        assert!(capability.get("windows").is_none());
        assert!(capability.get("remote").is_none());
    }
}
