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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedAgent {
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDto {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab_id: Option<String>,
    pub tabs: Vec<TabDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateSnapshot {
    #[serde(default)]
    pub supports_workspace_folders: bool,
    #[serde(default)]
    pub supports_session_binding: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_workspace_id: Option<String>,
    pub workspaces: Vec<WorkspaceDto>,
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
    State { state: StateSnapshot },
    WorkspaceCreated { workspace: WorkspaceDto },
    TabCreated { workspace_id: String, tab: TabDto },
    TabSnapshot { tab_id: String, data: Vec<u8> },
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    StateChanged { state: StateSnapshot },
    TabOutput { tab_id: String, data: Vec<u8> },
    TabExited { tab_id: String, code: i32 },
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
    #[cfg(target_os = "linux")]
    {
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
            if !runtime.trim().is_empty() {
                return PathBuf::from(runtime).join("tabmux.sock");
            }
        }
    }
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
}
