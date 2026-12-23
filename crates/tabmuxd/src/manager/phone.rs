//! Terminals that are shown on phones too.
use super::SessionManager;
use crate::history::Part;
use std::path::Path;
use tabmux_protocol::{PhoneState, ServerEvent, TermSize};
use tokio::sync::broadcast;

/// Below this, programs draw nothing useful.
const SMALLEST: TermSize = TermSize { cols: 20, rows: 8 };

/// Where the user looks on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Focus {
    /// No window has said. Older ones never do.
    Unknown,
    On(u64),
    Off,
}

/// The phones that show a terminal, by the number of their connection.
#[derive(Default)]
pub(super) struct Phones {
    viewers: Vec<u64>,
    /// The one that decides the size, if it was used last.
    holder: Option<(u64, TermSize)>,
}

impl Phones {
    pub fn any(&self) -> bool {
        !self.viewers.is_empty()
    }

    pub fn size(&self) -> Option<TermSize> {
        self.holder.map(|(_, size)| size)
    }
}

/// Where a phone opens a new tab.
pub enum Place {
    /// By its ID.
    Workspace(String),
    /// A folder that becomes a new workspace.
    Folder(String),
}

/// A terminal as a phone gets it.
pub struct OpenedTab {
    /// Its output so far. The last part has the size it has now.
    pub picture: Vec<Part>,
    /// Everything that happens after the picture.
    pub events: broadcast::Receiver<ServerEvent>,
}

impl SessionManager {
    pub fn events(&self) -> broadcast::Receiver<ServerEvent> {
        self.events.subscribe()
    }

    /// The folders of all workspaces that have one.
    pub fn folders(&self) -> Vec<String> {
        let folders = self.workspaces.iter().filter_map(|ws| ws.folder.clone());
        folders.collect()
    }

    /// Opens a terminal and returns its ID. What is selected here stays selected.
    pub fn open_for_phone(
        &mut self,
        place: Place,
        name: Option<String>,
        message: Option<&str>,
    ) -> Result<String, String> {
        let tab_id = match place {
            Place::Workspace(id) => self.add_tab(&id, name, None, message)?.id,
            Place::Folder(folder) => {
                let title = Path::new(&folder).file_name().and_then(|n| n.to_str());
                let title = title.unwrap_or("/").to_string();
                let ws = self.add_workspace(Some(title), Some(folder), name, message)?;
                ws.tabs.into_iter().next().map(|tab| tab.id).unwrap()
            }
        };
        self.emit_state();
        let _ = self.save_session();
        Ok(tab_id)
    }

    /// Ends what runs in a terminal, and removes its tab.
    pub fn close_for_phone(&mut self, tab_id: &str) {
        // The phone may ask twice, or somebody here was faster.
        if self.close_tab(tab_id).is_ok() {
            let _ = self.save_session();
        }
    }

    /// Shows a terminal on a phone, in the size it has.
    pub fn view_tab(&mut self, tab_id: &str, connection: u64) -> Result<OpenedTab, String> {
        let events = self.events.clone();
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or("This tab was closed on the laptop.")?;
        let pty = tab.pty.as_ref().ok_or("This tab has no terminal.")?;
        let (picture, events) = pty.follow(&events);
        if !tab.phones.viewers.contains(&connection) {
            tab.phones.viewers.push(connection);
        }
        self.emit_state();
        Ok(OpenedTab { picture, events })
    }

    /// Lets a phone decide the size, within the one on this computer.
    pub fn hold_tab(
        &mut self,
        tab_id: &str,
        connection: u64,
        wanted: TermSize,
    ) -> Result<(), String> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or("This tab was closed on the laptop.")?;
        let here = tab.size_here;
        let size = TermSize {
            cols: wanted.cols.max(SMALLEST.cols).min(here.cols),
            rows: wanted.rows.max(SMALLEST.rows).min(here.rows),
        };
        let before = tab.size();
        tab.phones.holder = Some((connection, size));
        self.emit_state();
        if size == before {
            return Ok(());
        }
        self.apply_size(tab_id)
    }

    /// The phone's screen went dark, but it may be back in a moment.
    pub fn look_away(&mut self, tab_id: &str, connection: u64) {
        if let Some(tab) = self.find_tab_mut(tab_id) {
            tab.phones.viewers.retain(|c| *c != connection);
        }
    }

    /// A phone no longer shows the terminal.
    pub fn leave_tab(&mut self, tab_id: &str, connection: u64) {
        self.look_away(tab_id, connection);
        let Some(tab) = self.find_tab_mut(tab_id) else {
            return;
        };
        if tab.phones.holder.is_some_and(|(c, _)| c == connection) {
            let _ = self.use_tab_here(tab_id);
        }
    }

    /// The terminal is used on this computer again.
    pub fn use_tab_here(&mut self, tab_id: &str) -> Result<(), String> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        if tab.phones.holder.take().is_none() {
            return Ok(());
        }
        self.emit_state();
        self.apply_size(tab_id)
    }

    /// Everyone must hear about a new size before the output drawn for it.
    pub(super) fn apply_size(&mut self, tab_id: &str) -> Result<(), String> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or_else(|| format!("tab not found: {tab_id}"))?;
        let size = tab.size();
        match &mut tab.pty {
            Some(pty) => pty.resize(size.cols, size.rows),
            None => Ok(()),
        }
    }

    /// `window` is the number of its connection. A new window may have the focus
    /// before the old one is gone.
    pub fn set_window_focus(&mut self, window: u64, focused: bool) {
        let next = match (focused, self.focus) {
            (true, _) => Focus::On(window),
            (false, Focus::On(other)) if other != window => return,
            (false, _) => Focus::Off,
        };
        if self.focus != next {
            self.focus = next;
            self.emit_state();
        }
    }

    pub fn close_window(&mut self, window: u64) {
        if self.focus == Focus::On(window) {
            self.set_window_focus(window, false);
        }
    }

    pub fn set_phone(&mut self, phone: PhoneState) {
        if self.phone != phone {
            self.phone = phone;
            self.emit_state();
        }
    }

    pub fn anyone_working(&self) -> bool {
        let mut tabs = self.workspaces.iter().flat_map(|ws| &ws.tabs);
        tabs.any(|t| t.pty.as_ref().is_some_and(|p| p.working()))
    }

    /// Whether the program in a terminal wants pasted text to be marked as such.
    pub fn marks_pastes(&mut self, tab_id: &str) -> bool {
        let pty = self.find_tab_mut(tab_id).and_then(|t| t.pty.as_ref());
        pty.is_some_and(|p| p.bracketed_paste())
    }

    pub fn type_from_phone(&mut self, tab_id: &str, data: &[u8]) -> Result<(), String> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or("This tab was closed on the laptop.")?;
        let pty = tab.pty.as_mut().ok_or("This tab has no terminal.")?;
        if pty.poll_exit_code().is_some() {
            return Err("The program in this tab has ended.".into());
        }
        pty.write(data)
    }
}
