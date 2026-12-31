pub mod files;

use files::ResolvedPreview;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_FRAME_LEN: usize = 16 * 1024 * 1024; // 16 MiB

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("frame too large: {0} bytes")]
    FrameTooLarge(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabKind {
    #[default]
    Terminal,
    Markdown,
    Html,
    /// Older versions do not know this one, and end the connection when they hear of it.
    Image,
    Browser,
}

/// Pages can give themselves any address, and every state message carries it.
pub const MAX_BROWSER_URL_LEN: usize = 64 * 1024;

/// The built-in login profile. It always exists and cannot be renamed or deleted.
pub const DEFAULT_BROWSER_PROFILE_ID: &str = "6f0c1f5e-3f0b-4b8e-9d57-1f2a7c9e4d10";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserTab {
    /// The address the tab was opened with, before any redirect.
    pub requested_url: String,
    pub url: String,
    pub profile_id: String,
    /// The user named this tab, so page titles no longer change it.
    #[serde(default)]
    pub renamed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedAgent {
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// Why a tab wants the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionReason {
    Permission,
    Question,
    SignIn,
    /// Waiting for the user without saying what for.
    Waiting,
    Error,
    Finished,
}

/// What a program in a tab reported and the user has not dealt with yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attention {
    pub reason: AttentionReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Milliseconds since 1970.
    pub since_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
}

/// The size a terminal had from a place in its output on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeChange {
    pub at: usize,
    pub size: TermSize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabDto {
    pub id: String,
    pub name: String,
    pub cwd: String,
    #[serde(default)]
    pub kind: TabKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exited_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<DetectedAgent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<BrowserTab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention: Option<Attention>,
    /// A program in the tab reported that it is working.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub working: bool,
    /// What it said it is working on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// Missing for tabs without a terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<TermSize>,
    /// Another device decides the size at the moment.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_phone: bool,
    /// That device is a laptop. It also answers when programs ask the terminal something.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_laptop: bool,
    /// Where it is among the pinned tabs of all computers, the lowest first. Missing if it
    /// is not pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<u64>,
    /// The connection of that device. Only `tabmuxd` knows it.
    #[serde(skip)]
    pub sized_by: Option<u64>,
    /// The last answer of its agent, for the phone.
    #[serde(skip)]
    pub said: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDto {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_profile_id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab_id: Option<String>,
    pub tabs: Vec<TabDto>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateSnapshot {
    /// Of `tabmuxd`, which can be older than the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default)]
    pub supports_workspace_folders: bool,
    #[serde(default)]
    pub supports_session_binding: bool,
    #[serde(default)]
    pub supports_browser_tabs: bool,
    #[serde(default)]
    pub supports_images: bool,
    #[serde(default)]
    pub supports_file_lists: bool,
    #[serde(default)]
    pub supports_agent_tabs: bool,
    /// Tabs can be pinned and moved.
    #[serde(default)]
    pub supports_arranging_tabs: bool,
    /// What this computer is called.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<String>,
    /// Missing from a daemon that cannot serve the phone page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<PhoneState>,
    /// The user's other laptops. Missing from a daemon that cannot connect to them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laptops: Option<Vec<LaptopDto>>,
    /// Can be one of another laptop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_workspace_id: Option<String>,
    pub workspaces: Vec<WorkspaceDto>,
}

/// Another laptop of the user that runs tabmux.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaptopDto {
    /// Stays the same, whatever its name or address.
    pub id: String,
    pub name: String,
    pub status: LaptopStatus,
    /// The number both show while the user has to allow it there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Their IDs, and those of their tabs, are made by `far_id`.
    pub workspaces: Vec<WorkspaceDto>,
    /// Its version can show its files here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shows_files: bool,
    /// Its version can pin and move tabs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub arranges_tabs: bool,
    /// It has no desktop, so somebody has to answer in a terminal there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub server: bool,
    /// Missing while it is not connected, and if its version cannot be asked for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stays_awake: Option<StaysAwake>,
}

/// A file of another laptop that can be shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDto {
    pub path: String,
    pub name: String,
    pub kind: TabKind,
    pub size_bytes: u64,
    /// Changes when the file does, or something its page loaded.
    pub version: u64,
    /// Where it can be loaded. With `?raw` it comes exactly as it is on the disk.
    pub url: String,
}

/// A file that a workspace has to do with, as it is listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedFile {
    pub path: String,
    pub name: String,
    /// The folder as people write it.
    pub folder: String,
    pub kind: TabKind,
    pub modified_ms: u64,
    /// It is one of those the user opened last, which come first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opened: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaptopStatus {
    /// It does not know this one yet.
    Found,
    /// The user has to allow it there.
    Asking,
    /// Its version cannot connect.
    TooOld,
    /// Being connected for the first time since `tabmuxd` started.
    Connecting,
    Open,
    /// It does not answer.
    Asleep,
    /// It is awake, but tabmux does not run there.
    Closed,
}

/// The ID of something on another laptop. Own IDs never contain a slash.
pub fn far_id(laptop: &str, id: &str) -> String {
    format!("{laptop}/{id}")
}

/// The laptop and the ID there, or nothing for something on this one.
pub fn split_far_id(id: &str) -> Option<(&str, &str)> {
    id.split_once('/')
}

/// A folder of another laptop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderDto {
    pub path: String,
    /// The path as people write it.
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The names of the folders in it.
    pub folders: Vec<String>,
}

/// When the user wants a computer to stay awake.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StayAwake {
    #[default]
    Off,
    /// While agents work, and for a while after that.
    Working,
    Always,
}

/// What a computer says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaysAwake {
    pub when: StayAwake,
    /// While agents work, it stays awake even with the lid closed.
    #[serde(default)]
    pub ignores_lid: bool,
}

/// The phone page as the interface shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneState {
    pub enabled: bool,
    /// Missing from a daemon that cannot be asked for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stays_awake: Option<StaysAwake>,
    /// This computer is being kept awake right now.
    pub awake: bool,
    /// Where the page can be opened, the best address first. Empty while it cannot.
    pub addresses: Vec<String>,
    /// Why it cannot be opened although it is switched on.
    pub problem: Option<String>,
    /// What the user can do about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<PhoneFix>,
    pub devices: Vec<PhoneDevice>,
    pub requests: Vec<PhoneRequest>,
    /// It also runs without a window, so closing the window stops nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stays_on: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneFix {
    /// A command for a terminal.
    Run(String),
    /// A website.
    Open(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneDevice {
    pub id: String,
    pub name: String,
    pub connected: bool,
    /// It is a laptop that uses the terminals in its own sidebar.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub laptop: bool,
    /// It is one without a desktop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub server: bool,
}

/// A device that waits to be allowed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneRequest {
    pub id: String,
    pub name: String,
    /// The number the device shows too.
    pub code: String,
    /// It is a laptop, and the permission counts for both directions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub laptop: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestEnvelope {
    pub id: u64,
    pub request: ClientRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientRequest {
    Ping,
    GetState,
    AttachTab {
        tab_id: String,
    },
    CreateWorkspace {
        name: Option<String>,
        cwd: Option<String>,
        /// Opens it on another laptop, where `cwd` has to be a folder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        laptop_id: Option<String>,
    },
    SetWorkspaceFolder {
        workspace_id: String,
        folder: String,
    },
    RenameWorkspace {
        workspace_id: String,
        name: String,
    },
    CloseWorkspace {
        workspace_id: String,
    },
    SelectWorkspace {
        workspace_id: String,
    },
    CreateTab {
        workspace_id: String,
        name: Option<String>,
        cwd: Option<String>,
        /// Starts this agent in it. Needs `supports_agent_tabs`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    OpenPreviewTab {
        #[serde(default)]
        workspace_id: Option<String>,
        #[serde(default)]
        source_tab_id: Option<String>,
        file_path: String,
        kind: TabKind,
        #[serde(default)]
        name: Option<String>,
    },
    OpenBrowserTab {
        #[serde(default)]
        workspace_id: Option<String>,
        #[serde(default)]
        source_tab_id: Option<String>,
        url: String,
        #[serde(default)]
        profile_id: Option<String>,
        /// Select a tab already showing this address instead of adding another.
        #[serde(default)]
        reuse: bool,
    },
    UpdateBrowserTab {
        tab_id: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    SetWorkspaceBrowserProfile {
        workspace_id: String,
        #[serde(default)]
        profile_id: Option<String>,
    },
    ReportSession {
        tab_id: String,
        tool: String,
        session_id: String,
    },
    BindSession {
        tab_id: String,
        session_id: String,
    },
    RenameTab {
        tab_id: String,
        name: String,
    },
    CloseTab {
        tab_id: String,
    },
    /// Needs `supports_arranging_tabs`, like `MoveTab`.
    PinTab {
        tab_id: String,
        /// See `TabDto::pinned`. Without it the tab is no longer pinned.
        #[serde(default)]
        rank: Option<u64>,
    },
    /// Puts a tab into a workspace on the same computer, which can be the one it is in.
    MoveTab {
        tab_id: String,
        workspace_id: String,
        /// The tab that comes after it. Without one it is the last.
        #[serde(default)]
        before: Option<String>,
    },
    SelectTab {
        workspace_id: String,
        tab_id: String,
    },
    RestartTab {
        tab_id: String,
    },
    WriteInput {
        tab_id: String,
        data: Vec<u8>,
    },
    ResizeTab {
        tab_id: String,
        cols: u16,
        rows: u16,
    },
    /// Gives a terminal its size on this computer back.
    UseTabHere {
        tab_id: String,
    },
    /// Results in the selected tab count as seen only while the window has the focus.
    SetWindowFocus {
        focused: bool,
    },
    SetPhone {
        #[serde(default)]
        enabled: Option<bool>,
    },
    /// On this computer if no other is named.
    SetStayAwake {
        #[serde(default)]
        laptop_id: Option<String>,
        when: StayAwake,
    },
    AnswerPhone {
        request_id: String,
        allow: bool,
    },
    ForgetPhone {
        device_id: String,
    },
    /// Asks another laptop to be allowed there.
    ConnectLaptop {
        laptop_id: String,
    },
    StopConnecting {
        laptop_id: String,
    },
    ForgetLaptop {
        laptop_id: String,
    },
    /// Lists a folder there. Without a path that laptop chooses it.
    ListFolder {
        laptop_id: String,
        #[serde(default)]
        path: Option<String>,
    },
    /// Finds out which of these names are files there that can be previewed.
    FindFiles {
        laptop_id: String,
        /// Where relative names start.
        folder: String,
        names: Vec<String>,
    },
    /// Asks for a file there. Asking again tells whether it has changed.
    GetFile {
        laptop_id: String,
        path: String,
    },
    /// Asks which files there are to show in a workspace.
    ListFiles {
        workspace_id: String,
    },
    SaveSession,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServerMessage {
    Response { id: u64, payload: ResponsePayload },
    Event { event: ServerEvent },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponsePayload {
    Ok,
    Pong,
    State {
        state: StateSnapshot,
    },
    WorkspaceCreated {
        workspace: WorkspaceDto,
    },
    TabCreated {
        workspace_id: String,
        tab: TabDto,
    },
    TabSnapshot {
        tab_id: String,
        data: Vec<u8>,
        /// The size each part of the data was printed for, in order.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sizes: Vec<SizeChange>,
    },
    Folder {
        folder: FolderDto,
    },
    Files {
        files: Vec<ResolvedPreview>,
    },
    File {
        file: FileDto,
    },
    ListedFiles {
        files: Vec<ListedFile>,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    StateChanged {
        state: StateSnapshot,
    },
    TabOutput {
        tab_id: String,
        data: Vec<u8>,
    },
    TabExited {
        tab_id: String,
        code: i32,
    },
    /// A terminal of another laptop starts over. Only sent for tabs that a window has
    /// attached, so older windows never get it.
    TabPicture {
        tab_id: String,
        data: Vec<u8>,
        /// The size each part of the data was printed for, in order.
        sizes: Vec<SizeChange>,
    },
}

pub async fn write_frame<W, T>(writer: &mut W, msg: &T) -> Result<(), ProtocolError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let bytes = serde_json::to_vec(msg)?;
    if bytes.len() > MAX_FRAME_LEN {
        return Err(ProtocolError::FrameTooLarge(bytes.len()));
    }
    let len = (bytes.len() as u32).to_be_bytes();
    writer.write_all(&len).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_frame<R, T>(reader: &mut R) -> Result<Option<T>, ProtocolError>
where
    R: AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(ProtocolError::Io(e)),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME_LEN {
        return Err(ProtocolError::FrameTooLarge(len));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    let parsed = serde_json::from_slice(&payload)?;
    Ok(Some(parsed))
}

pub fn default_socket_path() -> PathBuf {
    if let Ok(p) = std::env::var("TABMUX_SOCKET") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    if cfg!(target_os = "linux") {
        // Small systems have no such folder. Everybody may write to the temporary one there,
        // so somebody else could wait at a name that is easy to guess.
        let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
        let folder = match runtime.trim() {
            "" => default_data_dir(),
            _ => PathBuf::from(runtime),
        };
        return folder.join("tabmux.sock");
    }
    // The temporary folder belongs to the user on a Mac.
    let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
    std::env::temp_dir().join(format!("tabmux-{user}.sock"))
}

pub fn default_data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("TABMUX_DATA_DIR") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("tabmux")
}

pub fn default_config_dir() -> PathBuf {
    if let Ok(p) = std::env::var("TABMUX_CONFIG_DIR") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("tabmux")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frame_roundtrip_request_and_response() {
        let mut buf: Vec<u8> = Vec::new();
        let req = RequestEnvelope {
            id: 42,
            request: ClientRequest::WriteInput {
                tab_id: "tab-1".into(),
                data: b"echo hi\n".to_vec(),
            },
        };
        write_frame(&mut buf, &req).await.unwrap();

        let mut cursor = std::io::Cursor::new(buf);
        let decoded: RequestEnvelope = read_frame(&mut cursor).await.unwrap().unwrap();
        assert_eq!(decoded.id, 42);
        match decoded.request {
            ClientRequest::WriteInput { tab_id, data } => {
                assert_eq!(tab_id, "tab-1");
                assert_eq!(data, b"echo hi\n");
            }
            other => panic!("unexpected request: {other:?}"),
        }

        // EOF returns Ok(None)
        let eof: Option<RequestEnvelope> = read_frame(&mut cursor).await.unwrap();
        assert!(eof.is_none());
    }

    #[tokio::test]
    async fn rejects_oversized_frame_header() {
        let mut bad = ((MAX_FRAME_LEN + 1) as u32).to_be_bytes().to_vec();
        bad.extend_from_slice(&[0u8; 16]);
        let mut cursor = std::io::Cursor::new(bad);
        let err = read_frame::<_, ServerMessage>(&mut cursor)
            .await
            .unwrap_err();
        assert!(matches!(err, ProtocolError::FrameTooLarge(_)));
    }

    #[tokio::test]
    async fn browser_requests_roundtrip() {
        let requests = [
            (
                ClientRequest::OpenBrowserTab {
                    workspace_id: Some("w".into()),
                    source_tab_id: None,
                    url: "https://example.com/".into(),
                    profile_id: Some("p".into()),
                    reuse: true,
                },
                serde_json::json!({
                    "type": "open_browser_tab", "workspace_id": "w", "source_tab_id": null,
                    "url": "https://example.com/", "profile_id": "p", "reuse": true
                }),
            ),
            (
                ClientRequest::UpdateBrowserTab {
                    tab_id: "t".into(),
                    url: None,
                    title: Some("Docs".into()),
                },
                serde_json::json!({
                    "type": "update_browser_tab", "tab_id": "t", "url": null, "title": "Docs"
                }),
            ),
            (
                ClientRequest::SetWorkspaceBrowserProfile {
                    workspace_id: "w".into(),
                    profile_id: None,
                },
                serde_json::json!({
                    "type": "set_workspace_browser_profile", "workspace_id": "w", "profile_id": null
                }),
            ),
        ];
        for (request, wire) in requests {
            let mut buf: Vec<u8> = Vec::new();
            write_frame(&mut buf, &RequestEnvelope { id: 1, request })
                .await
                .unwrap();
            let decoded: RequestEnvelope = read_frame(&mut std::io::Cursor::new(buf))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(serde_json::to_value(&decoded.request).unwrap(), wire);
        }
    }

    // A daemon from v0.1.12 can outlive a UI update, so its state must still parse
    // and must not look like it supports browser tabs.
    #[test]
    fn old_state_without_browser_fields_still_parses() {
        let state: StateSnapshot = serde_json::from_str(
            r#"{"supports_workspace_folders":true,"supports_session_binding":true,
                "active_workspace_id":"w","workspaces":[{"id":"w","name":"api",
                "active_tab_id":"t","tabs":[{"id":"t","name":"zsh","cwd":"/tmp",
                "kind":"terminal"}]}]}"#,
        )
        .unwrap();
        assert!(!state.supports_browser_tabs && !state.supports_images);
        assert_eq!(state.workspaces[0].browser_profile_id, None);
        assert_eq!(state.workspaces[0].tabs[0].browser, None);
        assert_eq!(state.workspaces[0].tabs[0].attention, None);
        assert_eq!(state.phone, None);
    }
}
