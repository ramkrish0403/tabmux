//! Match a foreground client to its own session files. Never search by cwd or mtime.
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use tabmux_protocol::DetectedAgent;
use uuid::Uuid;

fn marker(tool: &str, path: &Path) -> Option<String> {
    let parent = path.parent()?;
    let stem = path.file_stem()?.to_str()?;
    let extension = path.extension()?.to_str()?;
    let id = match (tool, extension) {
        ("agy", "lock") if parent.ends_with("antigravity-cli/presence") => stem,
        ("codex", "lock") if parent.ends_with("thread-writer-locks") => stem,
        ("codex", "jsonl")
            if parent.ancestors().nth(3)?.ends_with("sessions") && stem.starts_with("rollout-") =>
        {
            stem.get(stem.len().checked_sub(36)?..)?
        }
        ("pi", "jsonl") if parent.parent()?.ends_with(".pi/agent/sessions") => {
            return path.to_str().map(str::to_owned);
        }
        _ => return None,
    };
    Uuid::parse_str(id).ok().map(|uuid| uuid.to_string())
}

fn apply_markers(agent: &mut DetectedAgent, paths: impl Iterator<Item = PathBuf>) {
    let mut matches = paths.filter_map(|path| marker(&agent.tool, &path));
    if let Some(id) = matches.next() {
        // Several open threads may be subagents. Don't choose one by file order.
        if matches.all(|other| other == id) {
            agent.session_id = Some(id);
        }
    }
}

#[cfg(target_os = "linux")]
fn open_files(pid: u32) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| std::fs::read_link(entry.path()).ok())
}

#[cfg(target_os = "macos")]
fn open_files(pid: u32) -> impl Iterator<Item = PathBuf> {
    // Limit lsof to this foreground process. Only request filenames.
    let result = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-F0n", "-p", &pid.to_string()])
        .output();
    result.ok().into_iter().flat_map(|output| {
        output
            .stdout
            .split(|b| *b == 0)
            .filter_map(|field| {
                std::str::from_utf8(field)
                    .ok()?
                    .trim_start()
                    .strip_prefix('n')
            })
            .map(PathBuf::from)
            .collect::<Vec<_>>()
    })
}

pub fn resolve(agent: &mut DetectedAgent, pid: u32) {
    match agent.tool.as_str() {
        "agy" | "codex" | "pi" => apply_markers(agent, open_files(pid)),
        "claude" => {
            if let Some(open) = claude_folder().and_then(|root| claude_session(&root, pid)) {
                agent.session_id = Some(open.id);
            }
            follow_moved(agent, pid);
        }
        _ => {}
    }
}

/// Claude Code can move a chat to the background, for example when `←` is pressed. It
/// goes on there under a new ID, while the client in the tab still reports the old one.
pub fn follow_moved(agent: &mut DetectedAgent, pid: u32) {
    if agent.tool != "claude" {
        return;
    }
    let Some(root) = claude_folder() else { return };
    if claude_session(&root, pid).is_some_and(|open| open.moved) {
        agent.session_id = agent.session_id.take().map(|id| continued(&root, id));
    }
}

/// How much is read from the end of a chat's file. They can have many megabytes.
const TAIL: u64 = 256 * 1024;

/// Where a chat went on, according to its own file.
fn continued(root: &Path, id: String) -> String {
    let mut chats = vec![id];
    while let Some(next) = moved_to(root, &chats[chats.len() - 1]) {
        // It only has a file once something was said in it.
        if chats.contains(&next) || chat_file(root, &next).is_none() {
            break;
        }
        chats.push(next);
    }
    chats.pop().unwrap_or_default()
}

fn chat_file(root: &Path, id: &str) -> Option<PathBuf> {
    let folders = std::fs::read_dir(root.join("projects")).ok()?;
    folders
        .flatten()
        .map(|folder| folder.path().join(format!("{id}.jsonl")))
        .find(|path| path.is_file())
}

fn moved_to(root: &Path, id: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Moved {
        r#type: String,
        session_id: String,
        continued_in_session_id: String,
    }
    let mut file = std::fs::File::open(chat_file(root, id)?).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
    let mut end = Vec::new();
    file.take(TAIL).read_to_end(&mut end).ok()?;
    String::from_utf8_lossy(&end)
        .lines()
        .rev()
        .filter(|line| line.contains("continued-in"))
        .filter_map(|line| serde_json::from_str::<Moved>(line).ok())
        .find(|moved| moved.r#type == "continued-in" && moved.session_id == id)
        .and_then(|moved| Uuid::parse_str(&moved.continued_in_session_id).ok())
        .map(|id| id.to_string())
}

fn claude_folder() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| Some(dirs::home_dir()?.join(".claude")))
}

struct ClaudeSession {
    id: String,
    /// It runs in the background, and the client only shows it or the list of chats.
    moved: bool,
}

fn claude_session(root: &Path, pid: u32) -> Option<ClaudeSession> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Session {
        pid: u32,
        session_id: String,
        parked_job_id: Option<String>,
    }
    let path = root.join("sessions").join(format!("{pid}.json"));
    let session: Session = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if session.pid != pid {
        return None;
    }
    Some(ClaudeSession {
        id: Uuid::parse_str(&session.session_id).ok()?.to_string(),
        moved: session.parked_job_id.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "12345678-1234-4123-8123-123456789abc";
    const B: &str = "87654321-1234-4123-8123-123456789abc";

    fn chat(root: &Path, id: &str, lines: &[String]) {
        let folder = root.join("projects/-some-folder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{id}.jsonl")), lines.join("\n") + "\n").unwrap();
    }

    fn moved(from: &str, to: &str) -> String {
        format!(r#"{{"type":"continued-in","sessionId":"{from}","continuedInSessionId":"{to}"}}"#)
    }

    #[test]
    fn a_moved_chat_is_followed_to_where_it_went_on() {
        const C: &str = "aaaaaaaa-1234-4123-8123-123456789abc";
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let said = |text: &str| format!(r#"{{"type":"user","message":"{text}"}}"#);
        assert_eq!(continued(root, A.into()), A, "nothing is saved yet");
        chat(root, A, &[said("hello")]);
        assert_eq!(continued(root, A.into()), A);

        // The new chat gets its file with the first message.
        let long = said(&"x".repeat(TAIL as usize));
        chat(root, A, &[long, moved(A, C), moved(A, B), said("later")]);
        assert_eq!(continued(root, A.into()), A);
        chat(root, C, &[said("older")]);
        chat(root, B, &[said("hello")]);
        assert_eq!(continued(root, A.into()), B, "the last move counts");

        chat(root, B, &[moved(B, C)]);
        assert_eq!(continued(root, A.into()), C);
        chat(root, C, &[moved(C, A)]);
        continued(root, A.into()); // Must come to an end.

        // Copies of a chat keep its lines, and people can write about them.
        chat(root, B, &[moved(A, C), said("continued-in")]);
        assert_eq!(continued(root, A.into()), B);
        chat(root, B, &[moved(B, "../../../etc/passwd")]);
        assert_eq!(continued(root, A.into()), B);
    }

    #[test]
    fn a_client_says_whether_its_chat_was_moved() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("sessions")).unwrap();
        let say = |more: &str| {
            let text = format!(r#"{{"pid":7,"sessionId":"{A}","kind":"interactive"{more}}}"#);
            std::fs::write(tmp.path().join("sessions/7.json"), text).unwrap();
            claude_session(tmp.path(), 7).unwrap()
        };
        assert!(!say("").moved);
        let moved = say(r#","parkedJobId":"87654321""#);
        assert!(moved.moved && moved.id == A);
        assert!(claude_session(tmp.path(), 8).is_none());
    }

    #[test]
    fn process_markers_are_tool_specific_and_unambiguous() {
        let mut agent = DetectedAgent {
            tool: "codex".into(),
            session_id: None,
        };
        let lock = PathBuf::from(format!("/x/thread-writer-locks/{A}.lock"));
        let rollout = PathBuf::from(format!(
            "/x/sessions/2026/12/13/rollout-2026-12-13T12-00-00-{A}.jsonl"
        ));
        let other = PathBuf::from(format!("/x/thread-writer-locks/{B}.lock"));
        let agy = PathBuf::from(format!("/x/antigravity-cli/presence/{B}.lock"));
        apply_markers(&mut agent, [lock.clone(), other].into_iter());
        assert_eq!(agent.session_id, None);
        apply_markers(&mut agent, [agy.clone(), lock, rollout].into_iter());
        assert_eq!(agent.session_id.as_deref(), Some(A));
        agent.tool = "agy".into();
        apply_markers(&mut agent, [agy].into_iter());
        assert_eq!(agent.session_id.as_deref(), Some(B));
    }
}
