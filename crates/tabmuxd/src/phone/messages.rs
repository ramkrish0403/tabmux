//! What a device that uses the terminals of this laptop sends, and the list it gets.
//! The user's other laptops send the same as the page on the phone, see `laptops`.
//! They may have another version, so all that was added later is optional.
use super::new_tab::NewTab;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use tabmux_protocol::{Attention, StateSnapshot, StayAwake, TabDto, TabKind, TermSize};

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
        /// This laptop can show previews of files, so its list has their tabs too.
        #[serde(default)]
        files: bool,
        /// This device can show images.
        #[serde(default)]
        images: bool,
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
    /// Pins a tab, or unpins it without a rank. See `TabDto::pinned`.
    Pin {
        id: String,
        tab_id: String,
        #[serde(default)]
        rank: Option<u64>,
    },
    /// Puts a tab into a workspace here, before another tab or at its end.
    Move {
        id: String,
        tab_id: String,
        workspace_id: String,
        #[serde(default)]
        before: Option<String>,
    },
    /// Starts a new shell in a tab whose program has ended.
    Restart {
        id: String,
        tab_id: String,
    },
    /// Decides when this laptop stays awake.
    StayAwake {
        id: String,
        when: StayAwake,
    },
    /// Asks which folders are in one. Without a path the laptop chooses it.
    Folder {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        path: Option<String>,
    },
    /// Asks for a file that can be shown, the first of these that exists. Asking again
    /// tells whether it has changed.
    File {
        id: String,
        names: Vec<String>,
        /// The terminal that mentioned it.
        #[serde(default)]
        tab_id: Option<String>,
        /// The file that has a link to it.
        #[serde(default)]
        beside: Option<String>,
        /// The user opens it in this workspace, and does not only ask for news.
        #[serde(default)]
        opened_in: Option<String>,
    },
    /// Asks which files there are to show in a workspace.
    Files {
        id: String,
        workspace_id: String,
    },
    /// Asks which of these names are files that can be shown.
    FindFiles {
        id: String,
        /// Where the names start.
        #[serde(default)]
        folder: Option<String>,
        /// The terminal that mentioned them, instead of a folder.
        #[serde(default)]
        tab_id: Option<String>,
        names: Vec<String>,
    },
    /// Opens a tab for a file, beside another tab.
    Preview {
        id: String,
        workspace_id: String,
        #[serde(default)]
        tab_id: Option<String>,
        path: String,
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

/// A newer version may have other values, which must not hide the whole list.
fn if_known<'de, D, T>(from: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// A file that a device may load from this laptop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SharedFile {
    pub path: String,
    pub name: String,
    /// The folder as people write it.
    pub folder: String,
    pub kind: TabKind,
    pub size_bytes: u64,
    /// Changes when the file does, or something its page loaded.
    pub version: u64,
    /// Where it is on the server that serves the page of the phone.
    pub address: String,
}

/// What a device lists.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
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
    #[serde(
        default,
        deserialize_with = "if_known",
        skip_serializing_if = "is_terminal"
    )]
    pub kind: TabKind,
    /// The file that a preview shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    /// The last answer of its agent. For the phone only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<u64>,
}

fn is_terminal(kind: &TabKind) -> bool {
    *kind == TabKind::Terminal
}

/// What a device can deal with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reader {
    /// Not a phone.
    pub is_laptop: bool,
    /// Lists tabs with files. Older versions take every tab for a terminal.
    pub lists_files: bool,
    /// Older versions show images as text, or end the connection.
    pub shows_images: bool,
}

impl Reader {
    /// The window of this laptop.
    pub const WINDOW: Self = Self {
        is_laptop: false,
        lists_files: true,
        shows_images: true,
    };

    pub fn shows(&self, kind: TabKind) -> bool {
        match kind {
            TabKind::Markdown | TabKind::Html => true,
            TabKind::Image => self.shows_images,
            TabKind::Terminal | TabKind::Browser => false,
        }
    }
}

/// The own workspaces. A device connects to the other laptops itself.
pub(super) fn listed(state: StateSnapshot, reader: Reader) -> Vec<Workspace> {
    let for_laptop = reader.is_laptop;
    let is_listed = |tab: &TabDto| {
        tab.kind == TabKind::Terminal || (reader.lists_files && reader.shows(tab.kind))
    };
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
                .filter(is_listed)
                .map(|tab| Tab {
                    id: tab.id,
                    name: tab.name,
                    agent: tab.agent.map(|a| a.tool),
                    attention: tab.attention,
                    working: tab.working,
                    doing: tab.doing,
                    ended: tab.exited_code.is_some(),
                    closes_workspace,
                    cwd: for_laptop.then_some(tab.cwd),
                    exited_code: tab.exited_code.filter(|_| for_laptop),
                    kind: tab.kind,
                    file_path: tab.file_path,
                    said: tab.said.filter(|_| !for_laptop),
                    pinned: tab.pinned,
                })
                .collect(),
        }
    });
    workspaces.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tabmux_protocol::{TabDto, WorkspaceDto};

    #[test]
    fn previews_are_listed_only_for_laptops_that_know_them() {
        let tab = |id: &str, kind: TabKind| TabDto {
            id: id.into(),
            kind,
            file_path: match kind {
                TabKind::Markdown => Some("/a.md".into()),
                TabKind::Image => Some("/a.png".into()),
                _ => None,
            },
            said: Some("Done.".into()),
            ..TabDto::default()
        };
        let state = StateSnapshot {
            workspaces: vec![WorkspaceDto {
                id: "w".into(),
                folder: None,
                browser_profile_id: None,
                name: "w".into(),
                active_tab_id: None,
                tabs: vec![
                    tab("t", TabKind::Terminal),
                    tab("m", TabKind::Markdown),
                    tab("i", TabKind::Image),
                    tab("b", TabKind::Browser),
                ],
            }],
            ..StateSnapshot::default()
        };
        let tabs = |reader| {
            let mut listed = listed(state.clone(), reader);
            let tabs = listed.remove(0).tabs.into_iter();
            tabs.map(|t| (t.id, t.kind, t.file_path, t.said))
                .collect::<Vec<_>>()
        };
        let terminal = |said: Option<&str>| {
            let said = said.map(str::to_string);
            ("t".to_string(), TabKind::Terminal, None, said)
        };
        let phone = Reader {
            is_laptop: false,
            lists_files: false,
            shows_images: true,
        };
        assert_eq!(tabs(phone), [terminal(Some("Done."))]);
        let laptop = |lists_files: bool, shows_images: bool| Reader {
            is_laptop: true,
            lists_files,
            shows_images,
        };
        assert_eq!(tabs(laptop(false, false)), [terminal(None)]);
        let preview =
            |id: &str, kind: TabKind, path: &str| (id.to_string(), kind, Some(path.into()), None);
        let text = preview("m", TabKind::Markdown, "/a.md");
        let image = preview("i", TabKind::Image, "/a.png");
        let some = [terminal(None), text.clone()];
        assert_eq!(tabs(laptop(true, false)), some);
        assert_eq!(tabs(laptop(true, true)), [terminal(None), text, image]);
    }
}
