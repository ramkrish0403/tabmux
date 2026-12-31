//! Moving and pinning tabs. See
//! `docs/superpowers/specs/2027-01-01-move-and-pin-tabs-design.md`.
use super::SessionManager;

impl SessionManager {
    /// Pins a tab at this place, see `TabDto::pinned`, or unpins it.
    pub fn pin_tab(&mut self, tab_id: &str, rank: Option<u64>) -> Result<(), String> {
        let tab = self.find_tab_mut(tab_id).ok_or("This tab was closed.")?;
        if tab.pinned != rank {
            tab.pinned = rank;
            self.emit_state();
        }
        Ok(())
    }

    /// Puts a tab into a workspace, before another tab there or at the end. What runs in it
    /// goes on. The view goes along with the tab it shows, and stays where it is otherwise.
    pub fn move_tab(
        &mut self,
        tab_id: &str,
        workspace_id: &str,
        before: Option<&str>,
    ) -> Result<(), String> {
        let mut all = self.workspaces.iter();
        let to = all.position(|ws| ws.id == workspace_id);
        let to = to.ok_or("This workspace was closed.")?;
        let place = |ws: &super::WorkspaceEntry| ws.tabs.iter().position(|t| t.id == tab_id);
        let mut all = self.workspaces.iter().enumerate();
        let from = all.find_map(|(i, ws)| Some((i, place(ws)?)));
        let (from, at) = from.ok_or("This tab was closed.")?;

        let target = &self.workspaces[to];
        let next = before.and_then(|id| target.tabs.iter().position(|t| t.id == id));
        let mut next = next.unwrap_or(target.tabs.len());
        if from == to {
            // It leaves a gap that the others close.
            next -= usize::from(next > at);
            if next == at {
                return Ok(());
            }
        }
        let tab = self.workspaces[from].tabs.remove(at);
        self.workspaces[to].tabs.insert(next, tab);
        if from != to {
            self.leave(from, at, tab_id, to);
        }
        self.emit_state();
        Ok(())
    }

    /// Selects something else in a workspace that a tab has left, and closes it if that was
    /// the last one.
    fn leave(&mut self, from: usize, at: usize, tab_id: &str, to: usize) {
        let to_id = self.workspaces[to].id.clone();
        let ws = &mut self.workspaces[from];
        if ws.active_tab_id.as_deref() == Some(tab_id) {
            let next = ws.tabs.get(at).or(ws.tabs.last());
            ws.active_tab_id = next.map(|t| t.id.clone());
            if self.active_workspace_id.as_ref() == Some(&ws.id) {
                self.active_workspace_id = Some(to_id);
                self.workspaces[to].active_tab_id = Some(tab_id.into());
            }
        }
        if self.workspaces[from].tabs.is_empty() {
            self.workspaces.remove(from);
        }
    }
}
