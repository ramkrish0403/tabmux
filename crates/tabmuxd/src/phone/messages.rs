//! What a device that uses the terminals of this laptop sends, and the list it gets.
//! The user's other laptops send the same as the page on the phone, see `laptops`.
//! They may have another version, so all that was added later is optional.
use super::new_tab::NewTab;
use serde::{Deserialize, Deserializer, Serialize};
use tabmux_protocol::{Attention, StateSnapshot, TabKind, TermSize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum FromDevice {
    Hello {
        #[serde(default)]
        token: Option<String>,
        /// Whether to ask the user if the token is not known.
        #[serde(default = "yes")]
        ask: bool,
        /// This connection is for one terminal, and needs no list.
        #[serde(default)]
        quiet: bool,
    },
    /// Lets this laptop use the terminals of the one that says it.
    Share {
        token: String,
    },
    /// Shows a tab. Its output follows from here on.
    Open {
        tab_id: String,
        /// The size it gets before it is shown.
        #[serde(default)]
        size: Option<TermSize>,
        /// Whether it is really on the screen.
        #[serde(default = "yes")]
        looking: bool,
    },
    /// The open tab gets the size of the device.
    Hold {
        cols: u16,
        rows: u16,
    },
    Leave,
    /// The page is no longer on the phone's screen.
    Away,
    /// Whether the open tab is on the screen. It stays open either way.
    Look {
        on: bool,
    },
    Message {
        id: String,
        tab_id: String,
        text: String,
    },
    Keys {
        #[serde(default)]
        id: Option<String>,
        tab_id: String,
        data: String,
    },
    /// Opens a tab, in a new workspace if none is named.
    Create {
        id: String,
        #[serde(flatten)]
        new: NewTab,
    },
    /// Closes a tab. The list tells when it is gone.
    Close {
        #[serde(default)]
        id: Option<String>,
        tab_id: String,
    },
    CloseWorkspace {
        id: String,
        workspace_id: String,
    },
    /// Renames a tab, or else a workspace.
    Rename {
        id: String,
        #[serde(default)]
        tab_id: Option<String>,
        #[serde(default)]
        workspace_id: Option<String>,
        name: String,
    },
    /// Starts a new shell in a tab whose program has ended.
    Restart {
        id: String,
        tab_id: String,
    },
    /// Asks which folders are in one. Without a path the laptop chooses it.
    Folder {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        path: Option<String>,
    },
    /// Asks what became of a message, without sending it again.
    Check {
        id: String,
    },
    Tick,
    /// The device may have a newer version.
    #[serde(other)]
    Unknown,
}

fn yes() -> bool {
    true
}

/// A newer version may have other reasons, which must not hide the whole list.
fn if_known<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Attention>, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).ok())
}

/// What a device lists: terminals only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Workspace {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub folder: Option<String>,
    pub tabs: Vec<Tab>,
    /// For laptops only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Tab {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default, deserialize_with = "if_known")]
    pub attention: Option<Attention>,
    #[serde(default)]
    pub working: bool,
    #[serde(default)]
    pub ended: bool,
    /// It is the only tab of its workspace, which is closed with it.
    #[serde(default)]
    pub closes_workspace: bool,
    /// For laptops only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exited_code: Option<i32>,
}

/// The own workspaces. A device connects to the other laptops itself.
pub(super) fn listed(state: StateSnapshot, for_laptop: bool) -> Vec<Workspace> {
    let several = state.workspaces.len() > 1;
    let workspaces = state.workspaces.into_iter().map(|ws| {
        // Tabs that are not listed count too.
        let closes_workspace = several && ws.tabs.len() == 1;
        Workspace {
            id: ws.id,
            name: ws.name,
            folder: ws.folder,
            active_tab_id: ws.active_tab_id.filter(|_| for_laptop),
            tabs: ws
                .tabs
                .into_iter()
                .filter(|tab| tab.kind == TabKind::Terminal)
                .map(|tab| Tab {
                    id: tab.id,
                    name: tab.name,
                    agent: tab.agent.map(|a| a.tool),
                    attention: tab.attention,
                    working: tab.working,
                    ended: tab.exited_code.is_some(),
                    closes_workspace,
                    cwd: for_laptop.then_some(tab.cwd),
                    exited_code: tab.exited_code.filter(|_| for_laptop),
                })
                .collect(),
        }
    });
    workspaces.collect()
}
