use crate::config::AppConfig;
use crate::persistence::{
    backup_before_browser_tabs, load_session, save_session_atomic, PersistedSession, PersistedTab,
    PersistedWorkspace,
};
use crate::pty::{Begin, PtySession, Snapshot};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tabmux_protocol::{
    BrowserTab, DetectedAgent, PhoneState, ServerEvent, StateSnapshot, TabDto, TabKind, TermSize,
    WorkspaceDto,
};
use tokio::sync::{broadcast, Notify};
use uuid::Uuid;

mod arrange;
mod browser;
mod laptops;
mod phone;

pub use phone::{Device, OpenedTab, Place};

const DEFAULT_SIZE: TermSize = TermSize {
    cols: 120,
    rows: 34,
};

/// More than are listed, because some may be deleted later.
const MAX_OPENED_FILES: usize = 10;

/// The name of this computer, without its network.
fn computer_name() -> Option<String> {
    let mut name = [0u8; 256];
    // One byte stays zero, which ends the name.
    let result = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
    let name = std::ffi::CStr::from_bytes_until_nul(&name).ok()?;
    let name = name.to_str().ok()?.split('.').next()?.trim();
    (result == 0 && !name.is_empty()).then(|| name.into())
}

/// A name somebody chose.
fn given(name: Option<String>) -> Option<String> {
    let name = name?.trim().to_string();
    (!name.is_empty()).then_some(name)
}

struct TabEntry {
    id: String,
    name: String,
    cwd: String,
    kind: TabKind,
    file_path: Option<String>,
    agent: Option<DetectedAgent>,
    browser: Option<BrowserTab>,
    pty: Option<PtySession>,
    pinned: Option<u64>,
    /// The size on this computer, whatever a phone does.
    size_here: TermSize,
    phones: phone::Phones,
}

impl TabEntry {
    fn new(kind: TabKind, name: String, cwd: String) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name,
            cwd,
            kind,
            file_path: None,
            agent: None,
            browser: None,
            pty: None,
            pinned: None,
            size_here: DEFAULT_SIZE,
            phones: Default::default(),
        }
    }

    fn size(&self) -> TermSize {
        self.phones.size().unwrap_or(self.size_here)
    }

    fn dto(&self, exited_code: Option<i32>) -> TabDto {
        TabDto {
            id: self.id.clone(),
            name: self.name.clone(),
            cwd: self.cwd.clone(),
            kind: self.kind,
            file_path: self.file_path.clone(),
            exited_code,
            agent: self.agent.clone(),
            browser: self.browser.clone(),
            attention: self.pty.as_ref().and_then(|p| p.attention()),
            working: self.pty.as_ref().is_some_and(|p| p.working()),
            doing: self.pty.as_ref().and_then(|p| p.doing()),
            size: self.pty.as_ref().map(|_| self.size()),
            on_phone: self.phones.size().is_some(),
            on_laptop: self.phones.holder().is_some_and(|d| d.is_laptop),
            pinned: self.pinned,
            sized_by: self.phones.holder().map(|d| d.connection),
            said: self.pty.as_ref().and_then(|p| p.said()),
        }
    }
}

struct WorkspaceEntry {
    folder: Option<String>,
    browser_profile_id: Option<String>,
    id: String,
    name: String,
    active_tab_id: Option<String>,
    tabs: Vec<TabEntry>,
    /// Files the user opened, the last one first.
    opened_files: Vec<String>,
}

pub struct SessionManager {
    workspaces: Vec<WorkspaceEntry>,
    active_workspace_id: Option<String>,
    events: broadcast::Sender<ServerEvent>,
    attention_changed: Arc<Notify>,
    config: AppConfig,
    data_dir: PathBuf,
    /// What this computer is called.
    computer: Option<String>,
    workspace_counter: usize,
    tab_counter: usize,
    /// The size new terminals start with.
    last_size: TermSize,
    focus: phone::Focus,
    phone: PhoneState,
    laptops: laptops::Laptops,
    /// What nobody reports by themselves, as everybody heard it last.
    announced: Vec<Unreported>,
}

/// The agent in a tab, its folder, and how its shell ended.
type Unreported = (Option<String>, String, Option<i32>);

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
            attention_changed: Arc::default(),
            config,
            data_dir,
            computer: computer_name(),
            workspace_counter: 0,
            tab_counter: 0,
            announced: Vec::new(),
            last_size: DEFAULT_SIZE,
            focus: phone::Focus::Unknown,
            phone: PhoneState::default(),
            laptops: Default::default(),
        };

        if let Err(e) = backup_before_browser_tabs(&mgr.data_dir) {
            tracing::warn!("could not back up session.json: {e}");
        }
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
        let mut seen_tabs = HashSet::new();
        let mut resumed = HashSet::new();
        for pws in saved.workspaces {
            let mut tabs = Vec::new();
            for ptab in pws.tabs {
                if !seen_tabs.insert(ptab.id.clone()) {
                    tracing::warn!("ignoring repeated saved tab ID {}", ptab.id);
                    continue;
                }
                self.tab_counter += 1;
                if ptab.kind == TabKind::Browser {
                    if ptab.browser.is_none() {
                        tracing::warn!("ignoring browser tab {} without an address", ptab.id);
                        continue;
                    }
                    tabs.push(TabEntry {
                        id: ptab.id,
                        browser: ptab.browser,
                        pinned: ptab.pinned,
                        ..TabEntry::new(ptab.kind, ptab.name, ptab.cwd)
                    });
                    continue;
                }
                if ptab.kind != TabKind::Terminal {
                    if let Some(ref fp) = ptab.file_path {
                        let cwd = Path::new(fp)
                            .parent()
                            .and_then(|p| p.to_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| ptab.cwd.clone());
                        tabs.push(TabEntry {
                            id: ptab.id,
                            file_path: ptab.file_path,
                            pinned: ptab.pinned,
                            ..TabEntry::new(ptab.kind, ptab.name, cwd)
                        });
                    }
                    continue;
                }
                let (cwd, mut notice) = Self::resolve_cwd_with_notice(Some(&ptab.cwd));
                let mut resume_cmd = None;
                if let Some(agent) = ptab
                    .agent
                    .as_ref()
                    .filter(|_| self.config.restore_agent_sessions)
                {
                    let reason = match self.config.build_resume_command(agent) {
                        None => Some("No exact session ID available."),
                        Some(cmd) if resumed.contains(&cmd) => {
                            Some("Another tab is restoring this session.")
                        }
                        Some(cmd) => {
                            resume_cmd = Some(cmd);
                            None
                        }
                    };
                    if let Some(reason) = reason {
                        let message =
                            format!("{}: {reason} Select a session manually.", agent.tool);
                        notice = Some(match notice {
                            Some(previous) => format!("{previous}. {message}"),
                            None => message,
                        });
                    }
                }
                match PtySession::spawn(
                    ptab.id.clone(),
                    &cwd,
                    self.last_size,
                    Begin {
                        scrollback: Some(&ptab.scrollback),
                        notice: notice.as_deref(),
                        resume: resume_cmd.as_deref(),
                        message: None,
                    },
                    self.events.clone(),
                    Arc::clone(&self.attention_changed),
                ) {
                    Ok(pty) => {
                        let agent = resume_cmd.and_then(|cmd| {
                            resumed.insert(cmd);
                            ptab.agent
                        });
                        tabs.push(TabEntry {
                            id: ptab.id,
                            agent,
                            pty: Some(pty),
                            pinned: ptab.pinned,
                            ..TabEntry::new(TabKind::Terminal, ptab.name, cwd)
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
                    folder: pws.folder,
                    browser_profile_id: pws.browser_profile_id,
                    active_tab_id,
                    tabs,
                    opened_files: pws.opened_files,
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

    fn refresh_metadata(&mut self, saving: bool) {
        for ws in &mut self.workspaces {
            for tab in &mut ws.tabs {
                if let Some(pty) = &mut tab.pty {
                    let info = pty.inspect(
                        &self.config.agent_resume_rules,
                        saving && self.config.restore_agent_sessions,
                    );
                    if let Some(cwd) = info.cwd {
                        tab.cwd = cwd;
                    }
                    tab.agent = info.agent;
                    let _ = pty.poll_exit_code();
                }
            }
        }
    }

    pub fn snapshot(&mut self) -> StateSnapshot {
        self.refresh_metadata(false);
        self.mark_viewed_tabs_seen();
        self.laptops.set_on_screen(self.focus != phone::Focus::Off);
        StateSnapshot {
            version: Some(env!("CARGO_PKG_VERSION").into()),
            supports_workspace_folders: true,
            supports_session_binding: true,
            supports_browser_tabs: true,
            supports_images: true,
            supports_file_lists: true,
            supports_agent_tabs: true,
            supports_arranging_tabs: true,
            computer: self.computer.clone(),
            phone: Some(self.phone.clone()),
            laptops: Some(self.laptops.listed()),
            active_workspace_id: self
                .laptops
                .selected()
                .or(self.active_workspace_id.as_ref())
                .cloned(),
            workspaces: self
                .workspaces
                .iter_mut()
                .map(|ws| WorkspaceDto {
                    id: ws.id.clone(),
                    name: ws.name.clone(),
                    folder: ws.folder.clone(),
                    browser_profile_id: ws.browser_profile_id.clone(),
                    active_tab_id: ws.active_tab_id.clone(),
                    tabs: ws
                        .tabs
                        .iter_mut()
                        .map(|t| {
                            let exited_code = t.pty.as_mut().and_then(|p| p.poll_exit_code());
                            t.dto(exited_code)
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    pub fn emit_state(&mut self) {
        let state = self.snapshot();
        self.announced = self.unreported();
        let _ = self.events.send(ServerEvent::StateChanged { state });
    }

    /// Wakes whoever waits on it when a program asks for the user, or stops asking.
    pub fn attention_changed(&self) -> Arc<Notify> {
        Arc::clone(&self.attention_changed)
    }

    /// Results count as seen in tabs that another device shows, and in the selected tab
    /// while its window has the focus.
    fn mark_viewed_tabs_seen(&self) {
        for ws in &self.workspaces {
            let selected = self.focus != phone::Focus::Off
                && self.laptops.selected().is_none()
                && Some(&ws.id) == self.active_workspace_id.as_ref();
            for tab in &ws.tabs {
                let here = selected && Some(&tab.id) == ws.active_tab_id.as_ref();
                if let Some(pty) = tab
                    .pty
                    .as_ref()
                    .filter(|_| here || tab.phones.any_looking())
                {
                    pty.mark_seen();
                }
            }
        }
    }

    /// Agents that are started or ended by hand do not tell anyone, and neither does a
    /// shell that goes to another folder.
    pub fn notice_agents(&mut self) {
        self.refresh_metadata(false);
        if self.unreported() != self.announced {
            self.emit_state();
        }
    }

    /// Notes which files the terminals mention.
    pub fn notice_names(&self) {
        let tabs = self.workspaces.iter().flat_map(|ws| &ws.tabs);
        tabs.filter_map(|t| t.pty.as_ref())
            .for_each(|p| p.notice_names());
    }

    fn unreported(&self) -> Vec<Unreported> {
        let tabs = self.workspaces.iter().flat_map(|ws| &ws.tabs);
        let of = |tab: &TabEntry| {
            let agent = tab.agent.as_ref().map(|a| a.tool.clone());
            let exited = tab.pty.as_ref().and_then(|p| p.exited());
            (agent, tab.cwd.clone(), exited)
        };
        tabs.map(of).collect()
    }

    /// Takes back requests of programs that were stopped before they could do it.
    pub fn drop_ended_reports(&mut self) {
        let rules = &self.config.agent_resume_rules;
        let mut changed = false;
        for tab in self.workspaces.iter().flat_map(|ws| &ws.tabs) {
            changed |= tab.pty.as_ref().is_some_and(|p| p.drop_ended_report(rules));
        }
        if changed {
            self.emit_state();
        }
    }

    pub fn create_workspace(
        &mut self,
        name: Option<String>,
        cwd: Option<String>,
    ) -> Result<WorkspaceDto, String> {
        let dto = self.add_workspace(name, cwd, None, None)?;
        self.select_own(&dto.id);
        self.emit_state();
        Ok(dto)
    }

    /// Adds a workspace with one terminal, without selecting it.
    fn add_workspace(
        &mut self,
        name: Option<String>,
        cwd: Option<String>,
        tab_name: Option<String>,
        message: Option<&str>,
    ) -> Result<WorkspaceDto, String> {
        self.workspace_counter += 1;
        let ws_name =
            given(name).unwrap_or_else(|| format!("Workspace {}", self.workspace_counter));
        let ws_id = Uuid::new_v4().to_string();

        self.tab_counter += 1;
        let (resolved_cwd, notice) = Self::resolve_cwd_with_notice(cwd.as_deref());
        let tab_name = given(tab_name).unwrap_or_else(|| "shell".into());
        let mut tab = TabEntry::new(TabKind::Terminal, tab_name, resolved_cwd);
        tab.size_here = self.last_size;
        tab.pty = Some(PtySession::spawn(
            tab.id.clone(),
            &tab.cwd,
            self.last_size,
            Begin {
                notice: notice.as_deref(),
                message,
                ..Begin::default()
            },
            self.events.clone(),
            Arc::clone(&self.attention_changed),
        )?);

        let dto = WorkspaceDto {
            id: ws_id.clone(),
            name: ws_name.clone(),
            folder: cwd.clone(),
            browser_profile_id: None,
            active_tab_id: Some(tab.id.clone()),
            tabs: vec![tab.dto(None)],
        };

        self.workspaces.push(WorkspaceEntry {
            id: ws_id.clone(),
            name: ws_name,
            folder: cwd,
            browser_profile_id: None,
            active_tab_id: Some(tab.id.clone()),
            tabs: vec![tab],
            opened_files: Vec::new(),
        });
        Ok(dto)
    }

    pub fn set_workspace_folder(
        &mut self,
        workspace_id: &str,
        folder: String,
    ) -> Result<(), String> {
        if !Path::new(&folder).is_absolute() || !Path::new(&folder).is_dir() {
            return Err(format!("Invalid workspace folder: {folder}"));
        }
        let ws = self
            .workspaces
            .iter_mut()
            .find(|ws| ws.id == workspace_id)
            .ok_or_else(|| format!("workspace not found: {workspace_id}"))?;
        ws.folder = Some(folder);
        self.emit_state();
        Ok(())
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

    /// The user goes to one of the own workspaces.
    fn select_own(&mut self, workspace_id: &str) {
        self.active_workspace_id = Some(workspace_id.to_string());
        self.laptops.deselect();
    }

    pub fn select_workspace(&mut self, workspace_id: &str) -> Result<(), String> {
        if !self.workspaces.iter().any(|w| w.id == workspace_id) {
            return Err(format!("workspace not found: {workspace_id}"));
        }
        self.select_own(workspace_id);
        self.emit_state();
        self.take_back_from_laptop(workspace_id)
    }

    pub fn close_workspace(&mut self, workspace_id: &str) -> Result<(), String> {
        let pos = self
            .workspaces
            .iter()
            .position(|w| w.id == workspace_id)
            .ok_or_else(|| format!("workspace not found: {workspace_id}"))?;
        let mut removed = self.workspaces.remove(pos);
        for tab in &mut removed.tabs {
            if let Some(pty) = &mut tab.pty {
                pty.graceful_shutdown();
            }
        }
        if self.workspaces.is_empty() {
            // Closing something never takes the user away from another laptop.
            let selected = self.laptops.deselect();
            let _ = self.create_workspace(Some("Workspace 1".into()), None);
            self.laptops.select_again(selected);
            self.emit_state();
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
        let dto = self.add_tab(workspace_id, name, cwd, None)?;
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == workspace_id) {
            ws.active_tab_id = Some(dto.id.clone());
        }
        self.select_own(workspace_id);
        self.emit_state();
        Ok(dto)
    }

    /// Adds a terminal without selecting it.
    fn add_tab(
        &mut self,
        workspace_id: &str,
        name: Option<String>,
        cwd: Option<String>,
        message: Option<&str>,
    ) -> Result<TabDto, String> {
        self.refresh_metadata(false);
        let ws_idx = self
            .workspaces
            .iter()
            .position(|w| w.id == workspace_id)
            .ok_or_else(|| format!("workspace not found: {workspace_id}"))?;

        // Legacy workspaces inherit the active tab until a folder is selected.
        let ws = &self.workspaces[ws_idx];
        let inherited_cwd = cwd.or_else(|| ws.folder.clone()).or_else(|| {
            ws.active_tab_id
                .as_ref()
                .and_then(|aid| ws.tabs.iter().find(|t| &t.id == aid))
                .or_else(|| ws.tabs.last())
                .map(|t| t.cwd.clone())
        });

        let (resolved_cwd, notice) = Self::resolve_cwd_with_notice(inherited_cwd.as_deref());
        self.tab_counter += 1;
        let tab_name = given(name).unwrap_or_else(|| {
            (ws.tabs.len() + 1..)
                .map(|n| format!("tab {n}"))
                .find(|name| ws.tabs.iter().all(|t| t.name != *name))
                .unwrap()
        });
        let mut tab = TabEntry::new(TabKind::Terminal, tab_name, resolved_cwd);
        tab.size_here = self.last_size;
        tab.pty = Some(PtySession::spawn(
            tab.id.clone(),
            &tab.cwd,
            self.last_size,
            Begin {
                notice: notice.as_deref(),
                message,
                ..Begin::default()
            },
            self.events.clone(),
            Arc::clone(&self.attention_changed),
        )?);
        let dto = tab.dto(None);

        self.workspaces[ws_idx].tabs.push(tab);
        Ok(dto)
    }

    /// The explicit workspace, else the one owning the source tab, else the active or first one.
    fn resolve_workspace_index(
        &self,
        workspace_id: Option<&str>,
        source_tab_id: Option<&str>,
    ) -> Result<usize, String> {
        let position = |id: &str| self.workspaces.iter().position(|w| w.id == id);
        workspace_id
            .and_then(position)
            .or_else(|| {
                let tab_id = source_tab_id?;
                self.workspaces
                    .iter()
                    .position(|w| w.tabs.iter().any(|t| t.id == tab_id))
            })
            .or_else(|| self.active_workspace_id.as_deref().and_then(position))
            .or((!self.workspaces.is_empty()).then_some(0))
            .ok_or_else(|| "no workspace available".to_string())
    }

    pub fn open_preview_tab(
        &mut self,
        workspace_id: Option<String>,
        source_tab_id: Option<String>,
        file_path: String,
        kind: TabKind,
        name: Option<String>,
    ) -> Result<(String, TabDto), String> {
        let (ws_id, tab) =
            self.add_preview_tab(workspace_id, source_tab_id, file_path, kind, name)?;
        let ws = self.workspaces.iter_mut().find(|ws| ws.id == ws_id);
        ws.unwrap().active_tab_id = Some(tab.id.clone());
        self.select_own(&ws_id);
        self.emit_state();
        Ok((ws_id, tab))
    }

    /// The user opened a file, here or on another device.
    pub fn remember_opened(&mut self, workspace_id: &str, path: String) {
        if let Some(ws) = self.workspaces.iter_mut().find(|ws| ws.id == workspace_id) {
            ws.opened_files.retain(|known| *known != path);
            ws.opened_files.insert(0, path);
            ws.opened_files.truncate(MAX_OPENED_FILES);
        }
    }

    /// Adds a preview beside the source tab, without selecting it. Returns the one that
    /// shows the file already, if there is one.
    fn add_preview_tab(
        &mut self,
        workspace_id: Option<String>,
        source_tab_id: Option<String>,
        file_path: String,
        kind: TabKind,
        name: Option<String>,
    ) -> Result<(String, TabDto), String> {
        if !matches!(kind, TabKind::Markdown | TabKind::Html | TabKind::Image) {
            return Err("this kind of tab does not show a file".into());
        }

        let ws_idx =
            self.resolve_workspace_index(workspace_id.as_deref(), source_tab_id.as_deref())?;
        let ws_id = self.workspaces[ws_idx].id.clone();
        self.remember_opened(&ws_id, file_path.clone());

        // Reuse existing preview tab for the exact same file in this workspace.
        if let Some(existing) = self.workspaces[ws_idx]
            .tabs
            .iter()
            .find(|t| t.kind == kind && t.file_path.as_deref() == Some(file_path.as_str()))
        {
            return Ok((ws_id, existing.dto(None)));
        }

        let tab_name = name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .or_else(|| {
                Path::new(&file_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "preview".into());

        let cwd = Path::new(&file_path)
            .parent()
            .and_then(|p| p.to_str())
            .map(str::to_string)
            .unwrap_or_else(Self::default_home_dir);

        self.tab_counter += 1;
        let mut tab = TabEntry::new(kind, tab_name, cwd);
        tab.file_path = Some(file_path);
        let dto = tab.dto(None);

        let ws = &mut self.workspaces[ws_idx];

        // Insert right beside the source/active tab.
        let anchor_id = source_tab_id.as_deref().or(ws.active_tab_id.as_deref());
        let insert_idx = anchor_id
            .and_then(|aid| ws.tabs.iter().position(|t| t.id == aid))
            .map(|idx| (idx + 1).min(ws.tabs.len()))
            .unwrap_or(ws.tabs.len());

        ws.tabs.insert(insert_idx, tab);
        Ok((ws_id, dto))
    }

    pub fn bind_session(&mut self, tab_id: &str, session_id: &str) -> Result<(), String> {
        self.store_binding(tab_id, session_id, None)
    }

    pub fn report_session(
        &mut self,
        tab_id: &str,
        session_id: &str,
        tool: &str,
        peer: u32,
    ) -> Result<(), String> {
        self.store_binding(tab_id, session_id, Some((tool, peer)))
    }

    fn store_binding(
        &mut self,
        tab_id: &str,
        session_id: &str,
        reporter: Option<(&str, u32)>,
    ) -> Result<(), String> {
        if !self.config.restore_agent_sessions {
            return Err("Agent session restore is disabled in config.json.".into());
        }
        let id = Uuid::parse_str(session_id.trim())
            .map_err(|_| "Copy the chat ID (UUID) and try again.".to_string())?;
        let rules = &self.config.agent_resume_rules;
        let pty = self
            .workspaces
            .iter_mut()
            .flat_map(|ws| &mut ws.tabs)
            .find(|tab| tab.id == tab_id)
            .and_then(|tab| tab.pty.as_mut())
            .ok_or_else(|| "Terminal no longer exists.".to_string())?;
        if !pty.bind_session(rules, id.to_string(), reporter)? {
            return Ok(());
        }
        self.save_session()?;
        self.emit_state();
        Ok(())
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
        if let Some(browser) = &mut tab.browser {
            browser.renamed = true;
        }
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
        self.select_own(workspace_id);
        self.emit_state();
        self.take_back_from_laptop(workspace_id)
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
        if let Some(pty) = &mut removed.pty {
            pty.graceful_shutdown();
        }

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
                let cwd = self.workspaces[wi].folder.is_none().then_some(removed.cwd);
                let selected = self.laptops.deselect();
                let _ = self.create_tab(&ws_id, Some("shell".into()), cwd);
                self.laptops.select_again(selected);
                self.emit_state();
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
        let attention_changed = Arc::clone(&self.attention_changed);
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        if tab.kind != TabKind::Terminal {
            return Ok(());
        }
        if let Some(pty) = &mut tab.pty {
            pty.graceful_shutdown();
        }
        let (cwd, notice) = Self::resolve_cwd_with_notice(Some(&tab.cwd));
        tab.pty = Some(PtySession::spawn(
            tab.id.clone(),
            &cwd,
            tab.size(),
            Begin {
                notice: notice.as_deref(),
                ..Begin::default()
            },
            events,
            attention_changed,
        )?);
        tab.cwd = cwd;
        tab.agent = None;
        self.emit_state();
        Ok(())
    }

    pub fn write_input(&mut self, tab_id: &str, data: &[u8]) -> Result<(), String> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        match &mut tab.pty {
            Some(pty) => pty.write(data),
            None => Ok(()),
        }
    }

    /// The terminal changed its size on this computer.
    pub fn resize_tab(&mut self, tab_id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let size = TermSize {
            cols: cols.max(10),
            rows: rows.max(4),
        };
        self.last_size = size;
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        tab.size_here = size;
        if tab.phones.size().is_some() {
            return Ok(());
        }
        let watched = tab.phones.any();
        if watched {
            self.emit_state();
        }
        self.apply_size(tab_id)
    }

    pub fn attach_tab(&mut self, tab_id: &str) -> Result<Snapshot, String> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        Ok(tab
            .pty
            .as_ref()
            .map(|p| p.snapshot_for_attach())
            .unwrap_or_default())
    }

    pub fn save_session(&mut self) -> Result<(), String> {
        self.refresh_metadata(true);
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
                    folder: ws.folder.clone(),
                    browser_profile_id: ws.browser_profile_id.clone(),
                    active_tab_id: ws.active_tab_id.clone(),
                    opened_files: ws.opened_files.clone(),
                    tabs: ws
                        .tabs
                        .iter()
                        .map(|t| PersistedTab {
                            id: t.id.clone(),
                            name: t.name.clone(),
                            cwd: t.cwd.clone(),
                            kind: t.kind,
                            file_path: t.file_path.clone(),
                            scrollback: t
                                .pty
                                .as_ref()
                                .map(|p| p.snapshot_scrollback_text(max_lines))
                                .unwrap_or_default(),
                            agent: t.agent.clone(),
                            browser: t.browser.clone(),
                            pinned: t.pinned,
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
                if let Some(pty) = &mut tab.pty {
                    pty.graceful_shutdown();
                }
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
