//! New tabs and workspaces that are opened on the phone.
use super::Phone;
use crate::manager::Place;
use crate::pty::MESSAGE_VARIABLE;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tabmux_protocol::files::label;
use tabmux_protocol::TabDto;
use tokio::sync::Semaphore;
use tokio::time::{sleep, timeout, Instant};

/// A program gets it as one argument, and Linux allows 128 KiB for one.
const MAX_FIRST_MESSAGE: usize = 100 * 1024;
/// Shells that never mark pasted text do not say when they are ready.
const SHELL_START: Duration = Duration::from_secs(2);
/// Network drives may not answer at all.
const PATIENCE_WITH_DISKS: Duration = Duration::from_secs(5);
/// Threads that wait for such a drive cannot be stopped. The rest of `tabmuxd` needs
/// some too.
static DISKS: Semaphore = Semaphore::const_new(32);
const MAX_FOLDERS: usize = 1000;

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct NewTab {
    /// Without it, `folder` becomes a new workspace.
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// A plain terminal without one.
    #[serde(default)]
    pub agent: Option<String>,
    /// The first message to the agent, or the first command.
    #[serde(default)]
    pub text: String,
}

/// What the shell of a new tab runs first.
#[derive(Debug, PartialEq, Eq)]
struct Start {
    command: String,
    /// The shell knows it as a variable. So nothing in it can end up as a command.
    message: Option<String>,
}

fn start(agent: Option<&str>, text: &str) -> Result<Start, String> {
    let text = text.replace("\r\n", "\n");
    let text: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let text = text.trim();
    let Some(agent) = agent else {
        return Ok(Start {
            command: text.into(),
            message: None,
        });
    };
    if text.len() > MAX_FIRST_MESSAGE {
        return Err("This is too long to start with. Send it once the agent runs.".into());
    }
    let flag = match agent {
        "claude" | "codex" | "pi" => "",
        "agy" => "-i ",
        _ => return Err("tabmux does not know this agent.".into()),
    };
    if text.is_empty() {
        return Ok(Start {
            command: agent.into(),
            message: None,
        });
    }
    // "update" or "-p" would mean something else to the program. A slash command is
    // only one without a space in front.
    let one_word = !text.contains(char::is_whitespace) && !text.starts_with('/');
    let special = flag.is_empty() && (one_word || text.starts_with(['-', '@']));
    Ok(Start {
        command: format!("{agent} {flag}\"${MESSAGE_VARIABLE}\""),
        message: Some(format!("{}{text}", if special { " " } else { "" })),
    })
}

impl Phone {
    /// Opens a tab and returns its ID.
    pub(super) async fn open_tab(&self, new: NewTab) -> Result<String, String> {
        let start = start(new.agent.as_deref(), &new.text)?;
        let place = match (new.workspace_id, new.folder) {
            (Some(id), _) => Place::Workspace(id),
            (None, Some(folder)) => {
                let path = PathBuf::from(&folder);
                let exists = on_disk(move || path.is_absolute() && path.is_dir()).await?;
                if !exists {
                    return Err("This folder no longer exists.".into());
                }
                Place::Folder(folder)
            }
            (None, None) => return Err("Choose a workspace first.".into()),
        };
        let tab_id = {
            let mut manager = self.manager.lock().await;
            manager.open_for_phone(place, new.name, start.message.as_deref())?
        };
        if !start.command.is_empty() {
            self.run_first(&tab_id, &start.command).await;
        }
        Ok(tab_id)
    }

    async fn run_first(&self, tab_id: &str, command: &str) {
        self.until_shell_reads(tab_id).await;
        // The tab is there, and shows what became of its shell.
        let _ = self.type_message(tab_id, command).await;
    }

    /// Opens a tab with an agent for the window, and selects it.
    pub(crate) async fn open_agent(
        self: &Arc<Self>,
        workspace_id: &str,
        name: Option<String>,
        agent: &str,
    ) -> Result<TabDto, String> {
        let command = start(Some(agent), "")?.command;
        let tab = {
            let mut manager = self.manager.lock().await;
            let tab = manager.create_tab(workspace_id, name, None)?;
            let _ = manager.save_session();
            tab
        };
        // The window shows the tab meanwhile.
        let (phone, tab_id) = (Arc::clone(self), tab.id.clone());
        tokio::spawn(async move { phone.run_first(&tab_id, &command).await });
        Ok(tab)
    }

    /// What is typed earlier shows up twice.
    async fn until_shell_reads(&self, tab_id: &str) {
        let end = Instant::now() + SHELL_START;
        while Instant::now() < end && !self.manager.lock().await.marks_pastes(tab_id) {
            sleep(Duration::from_millis(25)).await;
        }
    }

    /// A folder on this computer, to choose one for a workspace. Without a path it is
    /// the one that holds most workspaces.
    pub(super) async fn folder(&self, path: Option<String>) -> Result<Folder, String> {
        let path = match path {
            Some(path) => PathBuf::from(path),
            None => {
                let used = self.manager.lock().await.folders();
                on_disk(move || most_used(&used).or_else(dirs::home_dir))
                    .await?
                    .unwrap_or_else(|| "/".into())
            }
        };
        on_disk(move || read_folder(&path)).await?
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Folder {
    pub path: String,
    /// The path as people write it.
    pub label: String,
    pub parent: Option<String>,
    pub folders: Vec<String>,
}

pub(super) async fn on_disk<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let done = async {
        let place = DISKS.acquire().await.ok()?;
        let work = tokio::task::spawn_blocking(move || {
            let done = work();
            drop(place);
            done
        });
        work.await.ok()
    };
    let done = timeout(PATIENCE_WITH_DISKS, done).await;
    done.ok()
        .flatten()
        .ok_or_else(|| "This folder does not answer.".into())
}

/// The folder that contains most of these.
fn most_used(folders: &[String]) -> Option<PathBuf> {
    let parents: Vec<&Path> = folders
        .iter()
        .filter_map(|f| Path::new(f).parent())
        .collect();
    let times = |path: &Path| parents.iter().filter(|p| **p == path).count();
    // Of several, the first workspace decides.
    let best = parents.iter().rev().max_by_key(|p| times(p))?;
    best.is_dir().then(|| best.to_path_buf())
}

fn read_folder(path: &Path) -> Result<Folder, String> {
    if !path.is_absolute() {
        return Err("This is not a folder.".into());
    }
    let entries = std::fs::read_dir(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "This folder no longer exists.".to_string(),
        std::io::ErrorKind::PermissionDenied => "tabmux may not open this folder.".into(),
        _ => format!("This folder cannot be opened: {e}"),
    })?;
    let mut folders: Vec<String> = entries
        .flatten()
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry)))
        // Links to folders count too.
        .filter(|(name, entry)| !name.starts_with('.') && entry.path().is_dir())
        .map(|(name, _)| name)
        .collect();
    folders.sort_by_cached_key(|name| name.to_lowercase());
    folders.truncate(MAX_FOLDERS);
    let text = |path: &Path| path.to_str().map(str::to_string);
    let path_text = text(path).ok_or("This folder has a name that tabmux cannot show.")?;
    Ok(Folder {
        label: label(path).unwrap_or_else(|| path_text.clone()),
        path: path_text,
        parent: path.parent().and_then(text),
        folders,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Condvar, Mutex};

    #[test]
    fn starts_agents_with_their_first_message() {
        let started = |agent, text| {
            let start = start(agent, text).unwrap();
            (start.command, start.message)
        };
        let with = |command: &str, message: &str| (command.into(), Some(message.into()));
        assert_eq!(
            started(Some("codex"), " fix\r\nit\x1b \n"),
            with("codex \"$TABMUX_MESSAGE\"", "fix\nit")
        );
        assert_eq!(
            started(Some("agy"), "-x"),
            with("agy -i \"$TABMUX_MESSAGE\"", "-x")
        );
        for (text, message) in [("resume", " resume"), ("-p x", " -p x"), ("@a b", " @a b")] {
            assert_eq!(
                started(Some("pi"), text),
                with("pi \"$TABMUX_MESSAGE\"", message)
            );
        }
        assert_eq!(started(Some("claude"), " \n"), ("claude".into(), None));
        assert_eq!(started(None, "npm test\n"), ("npm test".into(), None));
        assert_eq!(started(None, ""), (String::new(), None));
        assert!(start(Some("rm -rf"), "").is_err());
        assert!(start(Some("claude"), &"x ".repeat(MAX_FIRST_MESSAGE)).is_err());
    }

    #[test]
    fn begins_where_most_workspaces_are() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
        std::fs::create_dir_all(path("code")).unwrap();
        std::fs::create_dir_all(path("work")).unwrap();
        let folders = [path("work/a"), path("code/a"), path("code/b")];
        assert_eq!(most_used(&folders), Some(path("code").into()));
        assert_eq!(most_used(&folders[..2]), Some(path("work").into()));
        assert_eq!(most_used(&[path("gone/a")]), None);
        assert_eq!(most_used(&["/".into()]), None);
    }

    #[tokio::test]
    async fn a_dead_drive_leaves_threads_for_the_rest() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        for _ in 0..600 {
            let gate = Arc::clone(&gate);
            tokio::spawn(on_disk(move || {
                let is_open = gate.0.lock().unwrap();
                drop(gate.1.wait_while(is_open, |open| !*open).unwrap());
            }));
        }
        sleep(Duration::from_millis(200)).await;
        let other = tokio::task::spawn_blocking(|| "done");
        let other = timeout(Duration::from_secs(2), other).await;
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        assert_eq!(other.expect("no thread was left").unwrap(), "done");
    }
}
