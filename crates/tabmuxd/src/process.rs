use crate::config::AgentResumeRule;
use std::os::fd::RawFd;
use std::path::Path;
use tabmux_protocol::DetectedAgent;

#[derive(Debug, Clone, Default)]
pub struct ProcessInfo {
    pub cwd: Option<String>,
    pub agent: Option<DetectedAgent>,
    pub agent_pid: Option<u32>,
}

const INTERPRETERS: &[&str] = &["node", "bun", "deno", "python", "python3", "env", "sh", "bash", "zsh"];

fn basename(arg: &str) -> &str {
    Path::new(arg)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(arg)
        .trim_start_matches('-')
}

/// Detect a supported coding-agent CLI from a process's argv.
/// Handles direct executables (`/usr/local/bin/claude`) as well as interpreter-wrapped
/// scripts (`node /home/user/.nvm/.../bin/pi --continue`).
pub fn detect_agent_from_argv(argv: &[String], rules: &[AgentResumeRule]) -> Option<DetectedAgent> {
    if argv.is_empty() {
        return None;
    }

    // Find which argv index holds the matched agent binary.
    let mut matched: Option<(&AgentResumeRule, usize)> = None;
    let first = basename(&argv[0]);
    if let Some(rule) = rules.iter().find(|r| r.name == first) {
        matched = Some((rule, 0));
    } else if INTERPRETERS.contains(&first) {
        // Scan subsequent non-flag tokens (e.g. `node --no-warnings /path/to/pi ...`)
        for (idx, token) in argv.iter().enumerate().skip(1) {
            if token.starts_with('-') {
                continue;
            }
            let base = basename(token);
            if let Some(rule) = rules.iter().find(|r| r.name == base) {
                matched = Some((rule, idx));
                break;
            }
            // Stop at the first non-flag script argument if it isn't a known agent.
            break;
        }
    }

    let (rule, tool_idx) = matched?;
    let rest = &argv[tool_idx + 1..];
    let session_id = extract_session_id(rest, rule);

    Some(DetectedAgent {
        tool: rule.name.clone(),
        session_id,
    })
}

fn extract_session_id(args: &[String], rule: &AgentResumeRule) -> Option<String> {
    // 1. Flag-based session IDs: `--resume <id>` or `--resume=<id>`
    for (i, arg) in args.iter().enumerate() {
        if arg == "--" {
            break;
        }
        let extra = (rule.name == "claude").then_some("--session-id");
        for flag in rule.id_flags.iter().map(String::as_str).chain(extra) {
            if arg == flag {
                if let Some(next) = args.get(i + 1) {
                    if !next.starts_with('-') && !next.is_empty() {
                        return Some(next.clone());
                    }
                }
            } else if let Some(val) = arg.strip_prefix(&format!("{flag}=")) {
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }

    // 2. Subcommand-based session IDs: e.g. `codex resume <id>` (ignoring `--last`)
    if let Some(sub) = &rule.id_subcommand {
        if let Some(pos) = args.iter().position(|a| a == sub) {
            // A prompt after --last or an option value isn't a session ID.
            return args
                .get(pos + 1)
                .filter(|next| !next.starts_with('-') && !next.is_empty())
                .cloned();
        }
    }

    None
}

/// Inspect the foreground process group of a PTY master fd to determine its current
/// working directory and whether a known coding-agent CLI is active.
pub fn inspect_pty_foreground(
    master_fd: Option<RawFd>,
    child_pid: Option<u32>,
    rules: &[AgentResumeRule],
) -> ProcessInfo {
    let fg_pgrp = master_fd.and_then(|fd| {
        let pgrp = unsafe { libc::tcgetpgrp(fd) };
        if pgrp > 0 {
            Some(pgrp as u32)
        } else {
            None
        }
    });

    let target_pid = fg_pgrp.or(child_pid);
    let Some(pid) = target_pid else {
        return ProcessInfo::default();
    };

    #[cfg(target_os = "linux")]
    {
        inspect_linux(pid, child_pid, rules)
    }

    #[cfg(target_os = "macos")]
    {
        inspect_macos(pid, child_pid, rules)
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (pid, child_pid, rules);
        ProcessInfo::default()
    }
}

#[cfg(target_os = "linux")]
fn inspect_linux(fg_pid: u32, shell_pid: Option<u32>, rules: &[AgentResumeRule]) -> ProcessInfo {
    let mut info = ProcessInfo::default();

    // Check foreground process first, then any direct children in the same pgrp.
    let mut candidates = vec![fg_pid];
    if let Ok(children) = read_linux_children(fg_pid) {
        candidates.extend(children);
    }
    if let Some(sp) = shell_pid {
        if !candidates.contains(&sp) {
            candidates.push(sp);
        }
    }

    for &pid in &candidates {
        if info.cwd.is_none() {
            if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
                if let Some(s) = path.to_str() {
                    info.cwd = Some(s.to_string());
                }
            }
        }
        if info.agent.is_none() {
            if let Some(argv) = read_linux_cmdline(pid) {
                if let Some(agent) = detect_agent_from_argv(&argv, rules) {
                    info.agent_pid = Some(pid);
                    info.agent = Some(agent);
                    // Prefer the agent process's cwd if available.
                    if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
                        if let Some(s) = path.to_str() {
                            info.cwd = Some(s.to_string());
                        }
                    }
                }
            }
        }
        if info.cwd.is_some() && info.agent.is_some() {
            break;
        }
    }

    info
}

#[cfg(target_os = "linux")]
fn read_linux_cmdline(pid: u32) -> Option<Vec<String>> {
    let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let parts: Vec<String> = bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

#[cfg(target_os = "linux")]
fn read_linux_children(pid: u32) -> std::io::Result<Vec<u32>> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))?;
    Ok(text
        .split_whitespace()
        .filter_map(|s| s.parse::<u32>().ok())
        .collect())
}

#[cfg(target_os = "macos")]
fn inspect_macos(fg_pid: u32, shell_pid: Option<u32>, rules: &[AgentResumeRule]) -> ProcessInfo {
    let mut info = ProcessInfo::default();
    let mut candidates = vec![fg_pid];
    if let Some(sp) = shell_pid {
        if !candidates.contains(&sp) {
            candidates.push(sp);
        }
    }

    for &pid in &candidates {
        if info.cwd.is_none() {
            info.cwd = read_macos_cwd(pid);
        }
        if info.agent.is_none() {
            if let Some(argv) = read_macos_argv(pid) {
                if let Some(agent) = detect_agent_from_argv(&argv, rules) {
                    info.agent_pid = Some(pid);
                    info.agent = Some(agent);
                    if let Some(agent_cwd) = read_macos_cwd(pid) {
                        info.cwd = Some(agent_cwd);
                    }
                }
            }
        }
    }
    info
}

#[cfg(target_os = "macos")]
fn read_macos_cwd(pid: u32) -> Option<String> {
    // PROC_PIDVNODEPATHINFO = 9
    let mut vinfo: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    let ret = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            &mut vinfo as *mut _ as *mut libc::c_void,
            size,
        )
    };
    if ret <= 0 {
        return None;
    }
    let cstr = unsafe {
        std::ffi::CStr::from_ptr(vinfo.pvi_cdir.vip_path.as_ptr().cast::<libc::c_char>())
    };
    cstr.to_str().ok().filter(|s| !s.is_empty()).map(str::to_string)
}

#[cfg(target_os = "macos")]
fn read_macos_argv(pid: u32) -> Option<Vec<String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    let mut size: libc::size_t = 0;
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || size == 0
    {
        return None;
    }
    let mut buf = vec![0u8; size];
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr() as *mut libc::c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || size < 4
    {
        return None;
    }

    let argc = i32::from_ne_bytes(buf[0..4].try_into().ok()?) as usize;
    let mut idx = 4;
    // Skip exec_path and trailing null padding
    while idx < size && buf[idx] != 0 {
        idx += 1;
    }
    while idx < size && buf[idx] == 0 {
        idx += 1;
    }
    let mut args = Vec::with_capacity(argc);
    for _ in 0..argc {
        if idx >= size {
            break;
        }
        let start = idx;
        while idx < size && buf[idx] != 0 {
            idx += 1;
        }
        args.push(String::from_utf8_lossy(&buf[start..idx]).into_owned());
        idx += 1;
    }
    if args.is_empty() {
        None
    } else {
        Some(args)
    }
}

// The socket peer is the short-lived Tabmux helper. A shared server, an old
// process, or a nested agent may inherit the tab ID without owning its PTY.
pub fn is_agent_hook(mut peer: u32, owner: u32, rules: &[AgentResumeRule]) -> bool {
    let home = parent_and_terminal(owner).and_then(|(_, terminal)| terminal);
    for _ in 0..16 {
        let Some((parent, terminal)) = parent_and_terminal(peer) else {
            break;
        };
        // Claude Code runs background chats in terminals of their own.
        if terminal.is_some() && terminal != home {
            return false;
        }
        if parent == owner {
            return true;
        }
        if parent <= 1 {
            break;
        }
        #[cfg(target_os = "linux")]
        let argv = read_linux_cmdline(parent);
        #[cfg(target_os = "macos")]
        let argv = read_macos_argv(parent);
        if argv
            .as_deref()
            .and_then(|a| detect_agent_from_argv(a, rules))
            .is_some()
        {
            return false;
        }
        peer = parent;
    }
    false
}

/// The terminal is missing for processes that have none.
#[cfg(target_os = "linux")]
fn parent_and_terminal(pid: u32) -> Option<(u32, Option<u32>)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    let parent = fields.nth(1)?.parse().ok()?;
    let terminal = fields.nth(2)?.parse::<i32>().ok()?;
    Some((parent, (terminal != 0).then_some(terminal as u32)))
}

#[cfg(target_os = "macos")]
fn parent_and_terminal(pid: u32) -> Option<(u32, Option<u32>)> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as libc::c_int;
    let read = unsafe {
        libc::proc_pidinfo(
            pid as _,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    // 0 and -1 both stand for no terminal.
    let terminal = Some(info.e_tdev).filter(|t| !matches!(*t, 0 | u32::MAX));
    (read == size).then_some((info.pbi_ppid, terminal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_agent_rules;

    #[test]
    fn hooks_of_chats_in_another_terminal_do_not_count() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        let rules = default_agent_rules();
        let me = std::process::id();
        let mut near = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        assert!(is_agent_hook(near.id(), me, &rules));
        near.kill().unwrap();
        near.wait().unwrap();

        // Claude Code runs background chats like this, below the one in the tab.
        let pty = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut sleep = CommandBuilder::new("sleep");
        sleep.arg("5");
        let mut far = pty.slave.spawn_command(sleep).unwrap();
        assert!(!is_agent_hook(far.process_id().unwrap(), me, &rules));
        far.kill().unwrap();
        far.wait().unwrap();
    }

    #[test]
    fn detects_native_and_node_wrapped_agents() {
        let rules = default_agent_rules();

        let claude = detect_agent_from_argv(&["/home/u/.local/bin/claude".into()], &rules);
        assert_eq!(
            claude,
            Some(DetectedAgent {
                tool: "claude".into(),
                session_id: None
            })
        );

        let pi = detect_agent_from_argv(
            &[
                "/home/u/.nvm/versions/node/v22/bin/node".into(),
                "/home/u/.nvm/versions/node/v22/bin/pi".into(),
                "--session".into(),
                "sess-99".into(),
            ],
            &rules,
        );
        assert_eq!(
            pi,
            Some(DetectedAgent {
                tool: "pi".into(),
                session_id: Some("sess-99".into())
            })
        );

        let codex = detect_agent_from_argv(
            &[
                "codex".into(),
                "resume".into(),
                "0195f1a2-dead-beef".into(),
            ],
            &rules,
        );
        assert_eq!(
            codex,
            Some(DetectedAgent {
                tool: "codex".into(),
                session_id: Some("0195f1a2-dead-beef".into())
            })
        );

        let codex_last =
            detect_agent_from_argv(&["codex".into(), "resume".into(), "--last".into()], &rules);
        assert_eq!(
            codex_last,
            Some(DetectedAgent {
                tool: "codex".into(),
                session_id: None
            })
        );

        for option in ["--last", "--model"] {
            let argv = ["codex", "resume", option, "not-a-session"].map(str::to_owned);
            assert_eq!(
                detect_agent_from_argv(&argv, &rules).unwrap().session_id,
                None
            );
        }
        let argv = ["claude", "--session-id", "my-id"].map(str::to_owned);
        assert_eq!(
            detect_agent_from_argv(&argv, &rules)
                .unwrap()
                .session_id
                .as_deref(),
            Some("my-id")
        );

        let agy = detect_agent_from_argv(&["agy".into(), "--conversation=conv-42".into()], &rules);
        assert_eq!(
            agy,
            Some(DetectedAgent {
                tool: "agy".into(),
                session_id: Some("conv-42".into())
            })
        );

        assert_eq!(
            detect_agent_from_argv(&["/bin/bash".into(), "-l".into()], &rules),
            None
        );
    }
}
