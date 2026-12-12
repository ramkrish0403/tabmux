use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tabmux_protocol::{DetectedAgent, TabKind};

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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedWorkspace {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab_id: Option<String>,
    pub tabs: Vec<PersistedTab>,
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
    std::fs::create_dir_all(data_dir)?;
    let target = session_file_path(data_dir);
    let tmp = data_dir.join("session.json.tmp");
    let json = serde_json::to_vec_pretty(session)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &target)?;
    Ok(())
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
                }],
            }],
        };

        save_session_atomic(dir.path(), &session).unwrap();
        let loaded = load_session(dir.path()).unwrap();
        assert_eq!(loaded, session);
        assert!(!dir.path().join("session.json.tmp").exists());
    }
}
