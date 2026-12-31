use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use tabmux_protocol::{BrowserTab, DetectedAgent, TabKind};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedTab {
    pub id: String,
    pub name: String,
    pub cwd: String,
    #[serde(default)]
    pub kind: TabKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default)]
    pub scrollback: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<DetectedAgent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<BrowserTab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedWorkspace {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_profile_id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab_id: Option<String>,
    pub tabs: Vec<PersistedTab>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opened_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedSession {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_workspace_id: Option<String>,
    pub workspaces: Vec<PersistedWorkspace>,
}

pub fn session_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join("session.json")
}

pub fn save_session_atomic(data_dir: &Path, session: &PersistedSession) -> std::io::Result<()> {
    save_private(data_dir, "session.json", session)
}

/// Replaces a file in one step. Only the user can read it.
pub fn save_private(data_dir: &Path, name: &str, content: &impl Serialize) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let tmp = data_dir.join(format!("{name}.tmp"));
    let json = serde_json::to_vec_pretty(content)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    write_private(&tmp, &json)?;
    std::fs::rename(&tmp, data_dir.join(name))
}

/// Writes a file only the user can read, also when it already exists.
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(data)
}

/// Keeps one copy of the session from before browser tabs existed, because
/// older versions cannot read a session that contains one.
pub fn backup_before_browser_tabs(data_dir: &Path) -> std::io::Result<()> {
    let backup = data_dir.join("session.json.before-browser-tabs");
    if backup.exists() {
        return Ok(());
    }
    match std::fs::read(session_file_path(data_dir)) {
        Ok(session) => write_private(&backup, &session),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn load_session(data_dir: &Path) -> Option<PersistedSession> {
    let target = session_file_path(data_dir);
    let raw = std::fs::read_to_string(&target).ok()?;
    serde_json::from_str::<PersistedSession>(&raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let session = PersistedSession {
            version: 1,
            active_workspace_id: Some("ws-1".into()),
            workspaces: vec![PersistedWorkspace {
                id: "ws-1".into(),
                folder: Some("/tmp".into()),
                browser_profile_id: None,
                name: "Backend".into(),
                active_tab_id: Some("t-1".into()),
                tabs: vec![PersistedTab {
                    id: "t-1".into(),
                    name: "claude".into(),
                    cwd: "/tmp".into(),
                    kind: TabKind::Terminal,
                    file_path: None,
                    scrollback: "hello world\r\n".into(),
                    agent: Some(DetectedAgent {
                        tool: "claude".into(),
                        session_id: None,
                    }),
                    browser: None,
                    pinned: None,
                }],
                opened_files: Vec::new(),
            }],
        };

        save_session_atomic(dir.path(), &session).unwrap();
        let loaded = load_session(dir.path()).unwrap();
        assert_eq!(loaded, session);
        assert!(!dir.path().join("session.json.tmp").exists());
    }
}
