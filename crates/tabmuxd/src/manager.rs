use crate::config::AppConfig;
use crate::persistence::{
    load_session, save_session_atomic, PersistedSession, PersistedTab, PersistedWorkspace,
};
use crate::pty::PtySession;
use std::path::{Path, PathBuf};
use tabmux_protocol::{
    DetectedAgent, ServerEvent, StateSnapshot, TabDto, WorkspaceDto,
};
use tokio::sync::broadcast;
use uuid::Uuid;

struct TabEntry {
    id: String,
    name: String,
    cwd: String,
    agent: Option<DetectedAgent>,
    pty: PtySession,
}

struct WorkspaceEntry {
    id: String,
    name: String,
    active_tab_id: Option<String>,
    tabs: Vec<TabEntry>,
}

pub struct SessionManager {
    workspaces: Vec<WorkspaceEntry>,
    active_workspace_id: Option<String>,
    events: broadcast::Sender<ServerEvent>,
    config: AppConfig,
    data_dir: PathBuf,
    workspace_counter: usize,
    tab_counter: usize,
    last_cols: u16,
    last_rows: u16,
}

impl SessionManager {
    pub fn new(
        data_dir: PathBuf,
        config_dir: PathBuf,
        events: broadcast::Sender<ServerEvent>,
    ) -> Self {
        let config = AppConfig::load_or_create(&config_dir);
        let mut mgr = Self {
            workspaces: Vec::new(),
            active_workspace_id: None,
            events,
            config,
            data_dir,
            workspace_counter: 0,
            tab_counter: 0,
            last_cols: 120,
            last_rows: 34,
        };

        if let Some(saved) = load_session(&mgr.data_dir) {
            if !saved.workspaces.is_empty() {
                mgr.restore_from_persisted(saved);
                return mgr;
            }
        }

        let _ = mgr.create_workspace(Some("Workspace 1".into()), None);
        mgr
    }

    fn default_home_dir() -> String {
        dirs::home_dir()
            .and_then(|p| p.to_str().map(str::to_string))
            .unwrap_or_else(|| "/".to_string())
    }

    fn resolve_cwd_with_notice(requested: Option<&str>) -> (String, Option<String>) {
        if let Some(raw) = requested {
            if !raw.trim().is_empty() {
                if Path::new(raw).is_dir() {
                    return (raw.to_string(), None);
                }
                let home = Self::default_home_dir();
                return (
                    home.clone(),
                    Some(format!(
                        "saved folder '{raw}' no longer exists; opened in {home}"
                    )),
                );
            }
        }
        (Self::default_home_dir(), None)
    }

    fn restore_from_persisted(&mut self, saved: PersistedSession) {
        self.workspace_counter = saved.workspaces.len();
        for pws in saved.workspaces {
            let mut tabs = Vec::new();
            for ptab in pws.tabs {
                self.tab_counter += 1;
                let (cwd, notice) = Self::resolve_cwd_with_notice(Some(&ptab.cwd));
                let resume_cmd = ptab
                    .agent
                    .as_ref()
                    .and_then(|a| self.config.build_resume_command(a));
                match PtySession::spawn(
                    ptab.id.clone(),
                    &cwd,
                    self.last_cols,
                    self.last_rows,
                    Some(&ptab.scrollback),
                    notice.as_deref(),
                    resume_cmd,
                    self.events.clone(),
                ) {
                    Ok(pty) => {
                        tabs.push(TabEntry {
                            id: ptab.id,
                            name: ptab.name,
                            cwd,
                            agent: ptab.agent,
                            pty,
                        });
                    }
                    Err(e) => {
                        tracing::error!("failed to restore tab {}: {e}", ptab.name);
                    }
                }
            }
            if !tabs.is_empty() {
                let active_tab_id = pws
                    .active_tab_id
                    .filter(|id| tabs.iter().any(|t| &t.id == id))
                    .or_else(|| tabs.first().map(|t| t.id.clone()));
                self.workspaces.push(WorkspaceEntry {
                    id: pws.id,
                    name: pws.name,
                    active_tab_id,
                    tabs,
                });
            }
        }

        if self.workspaces.is_empty() {
            let _ = self.create_workspace(Some("Workspace 1".into()), None);
        } else {
            self.active_workspace_id = saved
                .active_workspace_id
                .filter(|id| self.workspaces.iter().any(|w| &w.id == id))
                .or_else(|| self.workspaces.first().map(|w| w.id.clone()));
        }
    }

    pub fn refresh_metadata(&mut self) {
        for ws in &mut self.workspaces {
            for tab in &mut ws.tabs {
                let info = tab.pty.inspect(&self.config.agent_resume_rules);
                if let Some(cwd) = info.cwd {
                    tab.cwd = cwd;
                }
                tab.agent = info.agent;
                let _ = tab.pty.poll_exit_code();
            }
        }
    }

    pub fn snapshot(&mut self) -> StateSnapshot {
        self.refresh_metadata();
        StateSnapshot {
            active_workspace_id: self.active_workspace_id.clone(),
            workspaces: self
                .workspaces
                .iter_mut()
                .map(|ws| WorkspaceDto {
                    id: ws.id.clone(),
                    name: ws.name.clone(),
                    active_tab_id: ws.active_tab_id.clone(),
                    tabs: ws
                        .tabs
                        .iter_mut()
                        .map(|t| TabDto {
                            id: t.id.clone(),
                            name: t.name.clone(),
                            cwd: t.cwd.clone(),
                            exited_code: t.pty.poll_exit_code(),
                            agent: t.agent.clone(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    fn emit_state(&mut self) {
        let state = self.snapshot();
        let _ = self.events.send(ServerEvent::StateChanged { state });
    }

    pub fn create_workspace(
        &mut self,
        name: Option<String>,
        cwd: Option<String>,
    ) -> Result<WorkspaceDto, String> {
        self.workspace_counter += 1;
        let ws_name = name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("Workspace {}", self.workspace_counter));
        let ws_id = Uuid::new_v4().to_string();

        self.tab_counter += 1;
        let tab_id = Uuid::new_v4().to_string();
        let (resolved_cwd, notice) = Self::resolve_cwd_with_notice(cwd.as_deref());
        let pty = PtySession::spawn(
            tab_id.clone(),
            &resolved_cwd,
            self.last_cols,
            self.last_rows,
            None,
            notice.as_deref(),
            None,
            self.events.clone(),
        )?;

        let tab = TabEntry {
            id: tab_id.clone(),
            name: "shell".into(),
            cwd: resolved_cwd.clone(),
            agent: None,
            pty,
        };

        let dto = WorkspaceDto {
            id: ws_id.clone(),
            name: ws_name.clone(),
            active_tab_id: Some(tab_id.clone()),
            tabs: vec![TabDto {
                id: tab_id.clone(),
                name: tab.name.clone(),
                cwd: resolved_cwd,
                exited_code: None,
                agent: None,
            }],
        };

        self.workspaces.push(WorkspaceEntry {
            id: ws_id.clone(),
            name: ws_name,
            active_tab_id: Some(tab_id),
            tabs: vec![tab],
        });
        self.active_workspace_id = Some(ws_id);
        self.emit_state();
        Ok(dto)
    }

    pub fn rename_workspace(&mut self, workspace_id: &str, name: String) -> Result<(), String> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err("workspace name cannot be empty".into());
        }
        let ws = self
            .workspaces
            .iter_mut()
            .find(|w| w.id == workspace_id)
            .ok_or_else(|| format!("workspace not found: {workspace_id}"))?;
        ws.name = trimmed;
        self.emit_state();
        Ok(())
    }

    pub fn select_workspace(&mut self, workspace_id: &str) -> Result<(), String> {
        if !self.workspaces.iter().any(|w| w.id == workspace_id) {
            return Err(format!("workspace not found: {workspace_id}"));
        }
        self.active_workspace_id = Some(workspace_id.to_string());
        self.emit_state();
        Ok(())
    }

    pub fn close_workspace(&mut self, workspace_id: &str) -> Result<(), String> {
        let pos = self
            .workspaces
            .iter()
            .position(|w| w.id == workspace_id)
            .ok_or_else(|| format!("workspace not found: {workspace_id}"))?;
        let mut removed = self.workspaces.remove(pos);
        for tab in &mut removed.tabs {
            tab.pty.graceful_shutdown();
        }
        if self.workspaces.is_empty() {
            let _ = self.create_workspace(Some("Workspace 1".into()), None);
            return Ok(());
        }
        if self.active_workspace_id.as_deref() == Some(workspace_id) {
            let next_idx = pos.min(self.workspaces.len() - 1);
            self.active_workspace_id = Some(self.workspaces[next_idx].id.clone());
        }
        self.emit_state();
        Ok(())
    }

    pub fn create_tab(
        &mut self,
        workspace_id: &str,
        name: Option<String>,
        cwd: Option<String>,
    ) -> Result<TabDto, String> {
        self.refresh_metadata();
        let ws_idx = self
            .workspaces
            .iter()
            .position(|w| w.id == workspace_id)
            .ok_or_else(|| format!("workspace not found: {workspace_id}"))?;

        // Inherit active tab's cwd if none explicitly provided.
        let inherited_cwd = cwd.or_else(|| {
            let ws = &self.workspaces[ws_idx];
            ws.active_tab_id
                .as_ref()
                .and_then(|aid| ws.tabs.iter().find(|t| &t.id == aid))
                .or_else(|| ws.tabs.last())
                .map(|t| t.cwd.clone())
        });

        let (resolved_cwd, notice) = Self::resolve_cwd_with_notice(inherited_cwd.as_deref());
        self.tab_counter += 1;
        let tab_num = self.workspaces[ws_idx].tabs.len() + 1;
        let tab_name = name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("tab {tab_num}"));
        let tab_id = Uuid::new_v4().to_string();

        let pty = PtySession::spawn(
            tab_id.clone(),
            &resolved_cwd,
            self.last_cols,
            self.last_rows,
            None,
            notice.as_deref(),
            None,
            self.events.clone(),
        )?;

        let dto = TabDto {
            id: tab_id.clone(),
            name: tab_name.clone(),
            cwd: resolved_cwd.clone(),
            exited_code: None,
            agent: None,
        };

        let ws = &mut self.workspaces[ws_idx];
        ws.tabs.push(TabEntry {
            id: tab_id.clone(),
            name: tab_name,
            cwd: resolved_cwd,
            agent: None,
            pty,
        });
        ws.active_tab_id = Some(tab_id);
        self.active_workspace_id = Some(workspace_id.to_string());
        self.emit_state();
        Ok(dto)
    }

    pub fn rename_tab(&mut self, tab_id: &str, name: String) -> Result<(), String> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err("tab name cannot be empty".into());
        }
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        tab.name = trimmed;
        self.emit_state();
        Ok(())
    }

    pub fn select_tab(&mut self, workspace_id: &str, tab_id: &str) -> Result<(), String> {
        let ws = self
            .workspaces
            .iter_mut()
            .find(|w| w.id == workspace_id)
            .ok_or_else(|| format!("workspace not found: {workspace_id}"))?;
        if !ws.tabs.iter().any(|t| t.id == tab_id) {
            return Err(format!("tab {tab_id} not in workspace {workspace_id}"));
        }
        ws.active_tab_id = Some(tab_id.to_string());
        self.active_workspace_id = Some(workspace_id.to_string());
        self.emit_state();
        Ok(())
    }

    pub fn close_tab(&mut self, tab_id: &str) -> Result<(), String> {
        let mut found: Option<(usize, usize)> = None;
        for (wi, ws) in self.workspaces.iter().enumerate() {
            if let Some(ti) = ws.tabs.iter().position(|t| t.id == tab_id) {
                found = Some((wi, ti));
                break;
            }
        }
        let (wi, ti) = found.ok_or_else(|| format!("tab not found: {tab_id}"))?;
        let mut removed = self.workspaces[wi].tabs.remove(ti);
        removed.pty.graceful_shutdown();

        if self.workspaces[wi].tabs.is_empty() {
            if self.workspaces.len() > 1 {
                let ws_id = self.workspaces[wi].id.clone();
                self.workspaces.remove(wi);
                if self.active_workspace_id.as_deref() == Some(ws_id.as_str()) {
                    let next = wi.min(self.workspaces.len() - 1);
                    self.active_workspace_id = Some(self.workspaces[next].id.clone());
                }
            } else {
                let ws_id = self.workspaces[wi].id.clone();
                let _ = self.create_tab(&ws_id, Some("shell".into()), Some(removed.cwd));
                return Ok(());
            }
        } else if self.workspaces[wi].active_tab_id.as_deref() == Some(tab_id) {
            let next_ti = ti.min(self.workspaces[wi].tabs.len() - 1);
            self.workspaces[wi].active_tab_id = Some(self.workspaces[wi].tabs[next_ti].id.clone());
        }

        self.emit_state();
        Ok(())
    }

    pub fn restart_tab(&mut self, tab_id: &str) -> Result<(), String> {
        let events = self.events.clone();
        let cols = self.last_cols;
        let rows = self.last_rows;
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        tab.pty.graceful_shutdown();
        let (cwd, notice) = Self::resolve_cwd_with_notice(Some(&tab.cwd));
        tab.pty = PtySession::spawn(
            tab.id.clone(),
            &cwd,
            cols,
            rows,
            None,
            notice.as_deref(),
            None,
            events,
        )?;
        tab.cwd = cwd;
        tab.agent = None;
        self.emit_state();
        Ok(())
    }

    pub fn write_input(&mut self, tab_id: &str, data: &[u8]) -> Result<(), String> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        tab.pty.write(data)
    }

    pub fn resize_tab(&mut self, tab_id: &str, cols: u16, rows: u16) -> Result<(), String> {
        self.last_cols = cols.max(10);
        self.last_rows = rows.max(4);
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        tab.pty.resize(cols, rows)
    }

    pub fn attach_tab(&mut self, tab_id: &str) -> Result<Vec<u8>, String> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        Ok(tab.pty.snapshot_for_attach())
    }

    pub fn save_session(&mut self) -> Result<(), String> {
        self.refresh_metadata();
        let max_lines = self.config.max_persisted_scrollback_lines;
        let persisted = PersistedSession {
            version: 1,
            active_workspace_id: self.active_workspace_id.clone(),
            workspaces: self
                .workspaces
                .iter()
                .map(|ws| PersistedWorkspace {
                    id: ws.id.clone(),
                    name: ws.name.clone(),
                    active_tab_id: ws.active_tab_id.clone(),
                    tabs: ws
                        .tabs
                        .iter()
                        .map(|t| PersistedTab {
                            id: t.id.clone(),
                            name: t.name.clone(),
                            cwd: t.cwd.clone(),
                            scrollback: t.pty.snapshot_scrollback_text(max_lines),
                            agent: t.agent.clone(),
                        })
                        .collect(),
                })
                .collect(),
        };
        save_session_atomic(&self.data_dir, &persisted)
            .map_err(|e| format!("failed to save session: {e}"))
    }

    /// Full Quit: save session snapshot + gracefully shut down all live shells.
    pub fn shutdown_all(&mut self) {
        if let Err(e) = self.save_session() {
            tracing::error!("error saving session on shutdown: {e}");
        }
        for ws in &mut self.workspaces {
            for tab in &mut ws.tabs {
                tab.pty.graceful_shutdown();
            }
        }
    }

    pub fn autosave_interval_secs(&self) -> u64 {
        self.config.autosave_interval_secs.max(5)
    }

    fn find_tab_mut(&mut self, tab_id: &str) -> Option<&mut TabEntry> {
        for ws in &mut self.workspaces {
            if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == tab_id) {
                return Some(tab);
            }
        }
        None
    }
}
