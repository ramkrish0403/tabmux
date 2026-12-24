//! Terminals that are shown on other devices too: on phones, and on the user's other
//! laptops.
use super::SessionManager;
use crate::history::{Part, CAP};
use crate::phone::files::{Terminal, Traces};
use crate::pty::PICTURE_HISTORY;
use std::path::Path;
use tabmux_protocol::files::classify_preview_extension;
use tabmux_protocol::{PhoneState, ServerEvent, TermSize};
use tokio::sync::broadcast;

/// Below this, programs draw nothing useful.
const SMALLEST: TermSize = TermSize { cols: 20, rows: 8 };
/// Far more than any screen shows.
const LARGEST: TermSize = TermSize {
    cols: 1000,
    rows: 500,
};

/// Where the user looks on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Focus {
    /// No window has said. Older ones never do.
    Unknown,
    On(u64),
    Off,
}

/// A device that shows a terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Device {
    /// The number of its connection.
    pub connection: u64,
    pub is_laptop: bool,
}

/// The devices that show a terminal.
#[derive(Default)]
pub(super) struct Phones {
    /// Those that follow it, by the number of their connection, and whether they have
    /// it on their screen.
    followers: Vec<(u64, bool)>,
    /// The one that decides the size, if it was used last.
    holder: Option<(Device, TermSize)>,
}

impl Phones {
    /// Whether anybody sees it.
    pub fn any_looking(&self) -> bool {
        self.followers.iter().any(|(_, looking)| *looking)
    }

    /// Whether anybody has to know how to draw its output.
    pub fn any(&self) -> bool {
        !self.followers.is_empty()
    }

    pub fn size(&self) -> Option<TermSize> {
        self.holder.map(|(_, size)| size)
    }

    pub fn holder(&self) -> Option<Device> {
        self.holder.map(|(device, _)| device)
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

    /// For what happens in terminals of other laptops.
    pub fn event_sender(&self) -> broadcast::Sender<ServerEvent> {
        self.events.clone()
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

    /// Opens a preview and returns the ID of its tab. What is selected here stays
    /// selected.
    pub fn open_preview_for_laptop(
        &mut self,
        workspace_id: String,
        source_tab_id: Option<String>,
        path: String,
    ) -> Result<String, String> {
        let kind = classify_preview_extension(Path::new(&path));
        let kind = kind.ok_or("This kind of file cannot be shown.")?;
        let place = Some(workspace_id);
        let (_, tab) = self.add_preview_tab(place, source_tab_id, path, kind, None)?;
        self.emit_state();
        let _ = self.save_session();
        Ok(tab.id)
    }

    /// Where names of files that a terminal mentions start.
    pub fn folders_of(&self, tab_id: &str) -> Vec<String> {
        let mut all = self
            .workspaces
            .iter()
            .flat_map(|ws| ws.tabs.iter().map(move |t| (ws, t)));
        let found = all.find(|(_, tab)| tab.id == tab_id);
        let folders = found.map(|(ws, tab)| [Some(tab.cwd.clone()), ws.folder.clone()]);
        folders.into_iter().flatten().flatten().collect()
    }

    /// Which files a workspace has to do with. They may no longer exist.
    pub fn traces_of(&self, workspace_id: &str) -> Traces {
        let Some(ws) = self.workspaces.iter().find(|ws| ws.id == workspace_id) else {
            return Traces::default();
        };
        let ptys = ws.tabs.iter().filter_map(|t| Some((t, t.pty.as_ref()?)));
        Traces {
            open: ws.tabs.iter().filter_map(|t| t.file_path.clone()).collect(),
            opened: ws.opened_files.clone(),
            terminals: ptys
                .map(|(tab, pty)| {
                    let (names, text) = pty.mentions();
                    let folders = self.folders_of(&tab.id);
                    Terminal {
                        names,
                        text,
                        folders,
                    }
                })
                .collect(),
        }
    }

    /// Ends what runs in a terminal, and removes its tab.
    pub fn close_for_phone(&mut self, tab_id: &str) {
        // The phone may ask twice, or somebody here was faster.
        if self.close_tab(tab_id).is_ok() {
            let _ = self.save_session();
        }
    }

    /// Closes a workspace for another laptop.
    pub fn close_workspace_for_laptop(&mut self, workspace_id: &str) {
        if self.close_workspace(workspace_id).is_ok() {
            let _ = self.save_session();
        }
    }

    /// Shows a terminal on a device, in the size it has.
    pub fn view_tab(
        &mut self,
        tab_id: &str,
        device: Device,
        looking: bool,
    ) -> Result<OpenedTab, String> {
        let events = self.events.clone();
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or("This tab was closed on the laptop.")?;
        let pty = tab.pty.as_ref().ok_or("This tab has no terminal.")?;
        let history = if device.is_laptop {
            CAP
        } else {
            PICTURE_HISTORY
        };
        let (picture, events) = pty.follow(&events, history);
        self.look_at(tab_id, device.connection, looking);
        self.emit_state();
        Ok(OpenedTab { picture, events })
    }

    /// Lets a device decide the size. A phone stays within the one on this computer.
    pub fn hold_tab(
        &mut self,
        tab_id: &str,
        device: Device,
        wanted: TermSize,
    ) -> Result<(), String> {
        let tab = self
            .find_tab_mut(tab_id)
            .ok_or("This tab was closed on the laptop.")?;
        let most = if device.is_laptop {
            LARGEST
        } else {
            tab.size_here
        };
        let size = TermSize {
            cols: wanted.cols.max(SMALLEST.cols).min(most.cols),
            rows: wanted.rows.max(SMALLEST.rows).min(most.rows),
        };
        let before = tab.size();
        if tab.phones.holder.replace((device, size)) == Some((device, size)) {
            return Ok(());
        }
        self.emit_state();
        if size == before {
            return Ok(());
        }
        self.apply_size(tab_id)
    }

    /// Whether a device has the terminal on its screen. It may be back in a moment, so
    /// this does not change the size.
    pub fn look_at(&mut self, tab_id: &str, connection: u64, on: bool) {
        let Some(tab) = self.find_tab_mut(tab_id) else {
            return;
        };
        let followers = &mut tab.phones.followers;
        let was_on = followers.contains(&(connection, true));
        followers.retain(|(c, _)| *c != connection);
        followers.push((connection, on));
        // Somebody sees the result of an agent now.
        if on && !was_on {
            self.emit_state();
        }
    }

    pub fn is_looked_at(&mut self, tab_id: &str, connection: u64) -> bool {
        let tab = self.find_tab_mut(tab_id);
        tab.is_some_and(|t| t.phones.followers.contains(&(connection, true)))
    }

    /// A device no longer shows the terminal.
    pub fn leave_tab(&mut self, tab_id: &str, connection: u64) {
        let Some(tab) = self.find_tab_mut(tab_id) else {
            return;
        };
        tab.phones.followers.retain(|(c, _)| *c != connection);
        if tab
            .phones
            .holder()
            .is_some_and(|d| d.connection == connection)
        {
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
