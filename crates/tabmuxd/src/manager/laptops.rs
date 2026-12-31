//! The workspaces of the user's other laptops, and which of them is selected here. What
//! the other laptops have selected themselves stays as it is.
use super::SessionManager;
use std::collections::HashMap;
use tabmux_protocol::{LaptopDto, WorkspaceDto};
use tokio::sync::watch;

#[derive(Default)]
pub(super) struct Laptops {
    all: Vec<LaptopDto>,
    /// The workspace the user is in, unless it is an own one.
    selected: Option<String>,
    /// The tabs that were selected here, by workspace.
    tabs: HashMap<String, String>,
    /// The tab on the screen, if it is one of theirs.
    on_screen: watch::Sender<Option<String>>,
}

impl Laptops {
    pub fn selected(&self) -> Option<&String> {
        self.selected.as_ref()
    }

    /// Returns what was selected.
    pub fn deselect(&mut self) -> Option<String> {
        self.selected.take()
    }

    pub fn select_again(&mut self, workspace_id: Option<String>) {
        self.selected = workspace_id;
    }

    /// As the interface gets them.
    pub fn listed(&self) -> Vec<LaptopDto> {
        let mut all = self.all.clone();
        for ws in all.iter_mut().flat_map(|l| &mut l.workspaces) {
            if let Some(tab) = self.tabs.get(&ws.id) {
                ws.active_tab_id = Some(tab.clone());
            }
        }
        all
    }

    fn find(&self, workspace_id: &str) -> Option<&WorkspaceDto> {
        let mut workspaces = self.all.iter().flat_map(|l| &l.workspaces);
        workspaces.find(|ws| ws.id == workspace_id)
    }

    /// The tab that is shown when the user goes to a workspace.
    fn tab_of(&self, ws: &WorkspaceDto) -> Option<String> {
        let chosen = self.tabs.get(&ws.id).or(ws.active_tab_id.as_ref());
        let chosen = chosen.filter(|id| ws.tabs.iter().any(|t| t.id == **id));
        chosen.or(ws.tabs.first().map(|t| &t.id)).cloned()
    }

    /// From now on it is this one, whatever the other laptop selects.
    fn keep_tab(&mut self) {
        let ws = self.selected.as_ref().and_then(|id| self.find(id));
        if let Some((id, tab)) = ws.and_then(|ws| Some((ws.id.clone(), self.tab_of(ws)?))) {
            self.tabs.insert(id, tab);
        }
    }

    /// `has_focus` tells whether the user can see the window.
    pub fn set_on_screen(&self, has_focus: bool) {
        let tab = self.selected_tab().filter(|_| has_focus).cloned();
        self.on_screen.send_if_modified(|now| {
            let changed = *now != tab;
            *now = tab;
            changed
        });
    }

    /// The tab the user is in, if it is one of theirs.
    fn selected_tab(&self) -> Option<&String> {
        self.selected.as_ref().and_then(|ws| self.tabs.get(ws))
    }

    /// Returns the tab that is selected now instead of one that was closed.
    fn set(&mut self, next: Vec<LaptopDto>) -> Option<String> {
        let was = self.selected_tab().cloned();
        self.replace(next);
        self.selected_tab()
            .filter(|tab| was.is_some_and(|was| was != **tab))
            .cloned()
    }

    /// The view goes along with the tab it shows, whoever moved it to another workspace.
    fn follow_moved_tab(&mut self) {
        let Some(tab) = self.selected_tab().cloned() else {
            return;
        };
        let mut workspaces = self.all.iter().flat_map(|l| &l.workspaces);
        let now = workspaces.find(|ws| ws.tabs.iter().any(|t| t.id == tab));
        if let Some(id) = now.map(|ws| ws.id.clone()) {
            self.tabs.insert(id.clone(), tab);
            self.selected = Some(id);
        }
    }

    fn replace(&mut self, next: Vec<LaptopDto>) {
        let before = std::mem::replace(&mut self.all, next);
        self.follow_moved_tab();
        // Whatever takes the place of a closed tab or workspace is next to it.
        for ws in before.iter().flat_map(|l| &l.workspaces) {
            let Some(chosen) = self.tabs.get(&ws.id) else {
                continue;
            };
            let Some(now) = self.find(&ws.id) else {
                self.tabs.remove(&ws.id);
                continue;
            };
            if now.tabs.iter().any(|t| t.id == *chosen) {
                continue;
            }
            let at = ws.tabs.iter().position(|t| t.id == *chosen).unwrap_or(0);
            match now.tabs.get(at).or(now.tabs.last()).map(|t| t.id.clone()) {
                Some(tab) => self.tabs.insert(ws.id.clone(), tab),
                None => self.tabs.remove(&ws.id),
            };
        }
        let Some(selected) = &self.selected else {
            return;
        };
        if self.find(selected).is_none() {
            self.selected = before.iter().find_map(|laptop| {
                let at = laptop.workspaces.iter().position(|w| w.id == *selected)?;
                let now = self.all.iter().find(|l| l.id == laptop.id)?;
                let next = now.workspaces.get(at).or(now.workspaces.last())?;
                Some(next.id.clone())
            });
        }
        self.keep_tab();
    }
}

impl SessionManager {
    /// Returns the tab that is selected now instead of one that was closed.
    pub fn set_laptops(&mut self, laptops: Vec<LaptopDto>) -> Option<String> {
        if self.laptops.all == laptops {
            return None;
        }
        let moved_to = self.laptops.set(laptops);
        self.emit_state();
        moved_to
    }

    /// Goes to a workspace of another laptop, or to one of its tabs. Returns the tab.
    pub fn select_far(
        &mut self,
        workspace_id: &str,
        tab_id: Option<&str>,
    ) -> Result<Option<String>, String> {
        let ws = self.laptops.find(workspace_id);
        let ws = ws.ok_or("This workspace was closed on the other laptop.")?;
        if let Some(tab_id) = tab_id {
            if !ws.tabs.iter().any(|t| t.id == tab_id) {
                return Err("This tab was closed on the other laptop.".into());
            }
            let chosen = (workspace_id.to_string(), tab_id.to_string());
            self.laptops.tabs.extend([chosen]);
        }
        self.laptops.selected = Some(workspace_id.into());
        self.laptops.keep_tab();
        self.emit_state();
        Ok(self.laptops.tabs.get(workspace_id).cloned())
    }

    /// The user went to a workspace here, so its terminal fits this screen again.
    pub(super) fn take_back_from_laptop(&mut self, workspace_id: &str) -> Result<(), String> {
        let ws = self.workspaces.iter().find(|w| w.id == workspace_id);
        let tab = ws.and_then(|w| {
            w.tabs
                .iter()
                .find(|t| Some(&t.id) == w.active_tab_id.as_ref())
        });
        let held = tab.filter(|t| t.phones.holder().is_some_and(|d| d.is_laptop));
        match held.map(|t| t.id.clone()) {
            Some(tab) => self.use_tab_here(&tab),
            None => Ok(()),
        }
    }

    /// The tab of another laptop that the user has on the screen.
    pub fn far_tab_on_screen(&self) -> watch::Receiver<Option<String>> {
        self.laptops.on_screen.subscribe()
    }
}
