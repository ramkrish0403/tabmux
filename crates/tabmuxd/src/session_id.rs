//! Match a foreground client to its own session files. Never search by cwd or mtime.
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
            if let Some(id) = claude_session(pid) {
                agent.session_id = Some(id);
            }
        }
        _ => {}
    }
}

fn claude_session(pid: u32) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Session {
        pid: u32,
        #[serde(rename = "sessionId")]
        session_id: String,
    }
    let root = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| Some(dirs::home_dir()?.join(".claude")))?;
    let path = root.join("sessions").join(format!("{pid}.json"));
    let session: Session = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if session.pid != pid {
        return None;
    }
    Uuid::parse_str(&session.session_id)
        .ok()
        .map(|id| id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "12345678-1234-4123-8123-123456789abc";
    const B: &str = "87654321-1234-4123-8123-123456789abc";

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
