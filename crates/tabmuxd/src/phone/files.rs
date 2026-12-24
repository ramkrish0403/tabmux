//! Files of this laptop that can be shown, for the phone and for the user's other laptops.
use super::http::{respond, Request};
use super::messages::{Reader, SharedFile};
use super::new_tab::on_disk;
use super::{is_from_a_laptop, refuse, Phone};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tabmux_protocol::files::{self, max_preview_bytes, resolve_preview_path, ResolvedPreview};
use tabmux_protocol::ListedFile;
use tokio::net::TcpStream;
use tokio::time::timeout;

/// Where files are, followed by the token of a share.
pub(super) const PATH: &str = "/file/";
/// Images of a page can be large, and the connection slow.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
const MAX_LISTED: usize = 50;
/// How many of those opened last come first.
const MAX_OPENED: usize = 3;
const MAX_NAMES: usize = 200;
/// Of the names in the text of one terminal.
const MAX_SEARCHED: usize = 1000;

/// Where the files of a workspace may be found.
#[derive(Debug, Default)]
pub struct Traces {
    /// Those that have a tab.
    pub open: Vec<String>,
    /// Those the user opened, the last one first.
    pub opened: Vec<String>,
    pub terminals: Vec<Terminal>,
}

#[derive(Debug, Default)]
pub struct Terminal {
    /// Files it mentioned.
    pub names: Vec<String>,
    /// May mention more.
    pub text: String,
    /// Where such names start.
    pub folders: Vec<String>,
}

impl Phone {
    /// Shares the first of these files that exists. Names start in the folder of a tab,
    /// or in the one of the file that they were found in.
    pub(super) async fn file(
        &self,
        reader: Reader,
        names: Vec<String>,
        tab_id: Option<String>,
        beside: Option<String>,
    ) -> Result<SharedFile, String> {
        let folders = match (beside.as_deref().map(Path::new), tab_id) {
            (Some(file), _) => file.parent().and_then(Path::to_str).map(str::to_string),
            (None, Some(tab)) => {
                let folders = self.manager.lock().await.folders_of(&tab);
                return self.first_file(reader, names, folders).await;
            }
            (None, None) => None,
        };
        let folders = folders.into_iter().collect();
        self.first_file(reader, names, folders).await
    }

    async fn first_file(
        &self,
        reader: Reader,
        names: Vec<String>,
        mut folders: Vec<String>,
    ) -> Result<SharedFile, String> {
        let shares = Arc::clone(&self.shares);
        // Absolute paths need none.
        folders.push(String::new());
        on_disk(move || {
            let first = names.first().cloned().unwrap_or_default();
            let mut tried = names.iter().take(MAX_NAMES);
            let found = tried.find_map(|name| find(name, &folders, reader));
            let missing = || {
                let path = files::clean_raw_path(&first);
                let name = Path::new(&path).file_name().and_then(|n| n.to_str());
                format!("{} was not found.", name.unwrap_or("This file"))
            };
            let file = found.ok_or_else(missing)?;
            let path = Path::new(&file.canonical_path);
            let size_bytes = std::fs::metadata(path).map_err(|_| missing())?.len();
            if size_bytes > max_preview_bytes(file.kind) {
                return Err(format!("{} is too large to show.", file.file_name));
            }
            let shared = shares.share(path).ok_or_else(missing)?;
            Ok(SharedFile {
                folder: folder_of(path),
                name: file.file_name,
                kind: file.kind,
                size_bytes,
                version: shared.version,
                address: format!("{PATH}{}", shared.target),
                path: file.canonical_path,
            })
        })
        .await?
    }

    /// Open previews, and what the terminals mentioned: those opened last, then the
    /// newest first.
    pub(crate) async fn files_of(
        &self,
        reader: Reader,
        workspace_id: &str,
    ) -> Result<Vec<ListedFile>, String> {
        let traces = self.manager.lock().await.traces_of(workspace_id);
        on_disk(move || {
            let exact = |path: &String| find(path, &[String::new()], reader);
            let opened = traces.opened.iter().filter_map(exact);
            let mut found: Vec<_> = opened.take(MAX_OPENED).collect();
            let opened: Vec<_> = found.iter().map(|f| f.canonical_path.clone()).collect();
            found.extend(traces.open.iter().filter_map(exact));
            for terminal in traces.terminals {
                // Agents repeat themselves. The end of the text is the newest.
                let mut known = HashSet::new();
                let names = files::mentioned(&terminal.text).into_iter().rev();
                let names = names.filter(|name| known.insert(name.clone()));
                let names = names.take(MAX_SEARCHED).chain(terminal.names);
                found.extend(names.filter_map(|name| find(&name, &terminal.folders, reader)));
            }
            let mut known = HashSet::new();
            found.retain(|file| known.insert(file.canonical_path.clone()));
            let listed = found.into_iter().filter_map(|file| {
                let path = Path::new(&file.canonical_path);
                Some(ListedFile {
                    modified_ms: files::modified_ms(path)?,
                    folder: folder_of(path),
                    name: file.file_name,
                    kind: file.kind,
                    opened: opened.contains(&file.canonical_path),
                    path: file.canonical_path,
                })
            });
            let mut listed: Vec<_> = listed.collect();
            // Those opened last are in order already.
            listed.sort_by_key(|file| {
                let age = (!file.opened).then_some(Reverse(file.modified_ms));
                (age, (!file.opened).then(|| file.path.clone()))
            });
            listed.truncate(MAX_LISTED);
            listed
        })
        .await
    }

    /// Which of these names are files that can be shown.
    pub(super) async fn find_files(
        &self,
        reader: Reader,
        names: Vec<String>,
        folder: Option<String>,
        tab_id: Option<String>,
    ) -> Result<Vec<ResolvedPreview>, String> {
        let folders = match tab_id {
            Some(tab) => self.manager.lock().await.folders_of(&tab),
            None => folder.into_iter().collect(),
        };
        on_disk(move || {
            let names = names.iter().take(MAX_NAMES);
            let found = names.filter_map(|name| find(name, &folders, reader));
            found.collect()
        })
        .await
    }

    /// Hands out a file, or something its page loads. The token in the address is the
    /// permission.
    pub(super) async fn send_file(
        &self,
        stream: &mut TcpStream,
        target: &str,
        request: &Request,
        me: &super::Me,
    ) -> io::Result<()> {
        let (shares, wanted) = (Arc::clone(&self.shares), target.to_string());
        let raw = request.query == "raw";
        let content = match on_disk(move || shares.read(&wanted, raw)).await {
            Ok(Ok(content)) => content,
            Ok(Err((status, reason))) => {
                return refuse(stream, &format!("{status} {reason}"), reason).await;
            }
            Err(reason) => return refuse(stream, "504 Gateway Timeout", &reason).await,
        };
        let mut headers = vec![
            ("Content-Type", content.mime),
            // Also when somebody opens the address directly.
            ("Content-Security-Policy", "sandbox allow-scripts"),
            ("Cache-Control", "no-store"),
            ("X-Content-Type-Options", "nosniff"),
            ("Referrer-Policy", "no-referrer"),
            ("Vary", "Origin"),
        ];
        // The page of the phone reads text. Pages that are shown have no origin, so
        // their scripts cannot read what else is in the folder.
        if let Some(page) = request.header("origin") {
            if is_from_a_laptop(request, me) {
                headers.push(("Access-Control-Allow-Origin", page));
            }
        }
        let sent = respond(stream, "200 OK", &headers, &content.body);
        timeout(PATIENCE, sent).await?
    }
}

/// Looks in one folder after the other.
fn find(name: &str, folders: &[String], reader: Reader) -> Option<ResolvedPreview> {
    let mut folders = folders.iter();
    let found = folders.find_map(|folder| resolve_preview_path(name, folder));
    found.filter(|file| reader.shows(file.kind))
}

fn folder_of(file: &Path) -> String {
    let folder = file.parent().and_then(files::label);
    folder.unwrap_or_default()
}
