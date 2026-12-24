use crate::config::AgentResumeRule;
use crate::history::{History, Part};
use crate::lines::{self, at_least_one};
use crate::process::{inspect_pty_foreground, ProcessInfo};
use crate::status::{self, StatusTracker};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::{BorrowedFd, RawFd};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tabmux_protocol::{files, Attention, ServerEvent, SizeChange, TermSize};
use tokio::sync::{broadcast, Notify};

/// How much of the history phones get. Theirs is a slower connection.
pub const PICTURE_HISTORY: usize = 96 * 1024;

/// How many names of files are remembered for each terminal.
const MAX_NAMES: usize = 100;
/// Lines of the history in which they are looked for.
const SEARCHED_LINES: usize = 2000;

const ALT_ENTER_SEQS: &[&[u8]] = &[b"\x1b[?1049h", b"\x1b[?1047h", b"\x1b[?47h"];
const ALT_EXIT_SEQS: &[&[u8]] = &[b"\x1b[?1049l", b"\x1b[?1047l", b"\x1b[?47l"];

fn find_first_seq(haystack: &[u8], needles: &[&[u8]]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for needle in needles {
        if let Some(pos) = haystack
            .windows(needle.len())
            .position(|window| window == *needle)
        {
            if best.is_none_or(|(bpos, _)| pos < bpos) {
                best = Some((pos, needle.len()));
            }
        }
    }
    best
}

fn find_last_seq_end(haystack: &[u8], needles: &[&[u8]]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for needle in needles {
        if let Some(pos) = haystack
            .windows(needle.len())
            .rposition(|window| window == *needle)
        {
            let end = pos + needle.len();
            if best.is_none_or(|bend| end > bend) {
                best = Some(end);
            }
        }
    }
    best
}

pub struct TerminalState {
    parser: vt100::Parser,
    /// Pure normal-screen output history (never polluted with alternate-screen TUI frames).
    normal_history: History,
    restored_prefix: Vec<u8>,
    /// What looked like the name of a file that can be previewed, the latest last.
    /// Programs that use the whole screen keep no history to look through.
    names: VecDeque<String>,
    /// The screen changed since it was looked through.
    has_news: bool,
    cols: u16,
    rows: u16,
}

/// Everything a window needs to show a terminal.
#[derive(Default)]
pub struct Snapshot {
    pub data: Vec<u8>,
    pub sizes: Vec<SizeChange>,
}

impl TerminalState {
    pub fn new(cols: u16, rows: u16, restored_scrollback: Option<&str>) -> Self {
        let mut restored_prefix = Vec::new();
        if let Some(sb) = restored_scrollback {
            let trimmed = sb.trim_end_matches(['\r', '\n']);
            if !trimmed.is_empty() {
                restored_prefix.extend_from_slice(trimmed.as_bytes());
                restored_prefix
                    .extend_from_slice(b"\r\n\x1b[2m--- restored session ---\x1b[0m\r\n");
            }
        }
        Self {
            parser: lines::screen(TermSize { cols, rows }),
            normal_history: History::new(TermSize { cols, rows }),
            restored_prefix,
            names: VecDeque::new(),
            has_news: false,
            cols,
            rows,
        }
    }

    /// Looks for names of files on the screen, if it has changed.
    fn notice_names(&mut self) {
        if !std::mem::take(&mut self.has_news) {
            return;
        }
        for name in files::mentioned(&self.parser.screen().contents()) {
            self.names.retain(|known| *known != name);
            self.names.push_back(name);
        }
        let too_many = self.names.len().saturating_sub(MAX_NAMES);
        self.names.drain(..too_many);
    }

    pub fn push_notice(&mut self, msg: &str) {
        let formatted = format!("\x1b[2m[tabmux] {msg}\x1b[0m\r\n");
        self.restored_prefix.extend_from_slice(formatted.as_bytes());
    }

    pub fn process_output(&mut self, bytes: &[u8]) {
        self.has_news = true;
        let was_alt = self.parser.screen().alternate_screen();
        self.parser.process(bytes);
        let is_alt = self.parser.screen().alternate_screen();

        match (was_alt, is_alt) {
            (false, false) => {
                // If a single chunk entered and exited alt-screen, strip the alt-screen slice.
                if let Some((enter_pos, _)) = find_first_seq(bytes, ALT_ENTER_SEQS) {
                    self.normal_history.push(&bytes[..enter_pos]);
                    if let Some(exit_end) = find_last_seq_end(bytes, ALT_EXIT_SEQS) {
                        if exit_end > enter_pos {
                            self.normal_history.push(&bytes[exit_end..]);
                        }
                    }
                } else {
                    self.normal_history.push(bytes);
                }
            }
            (false, true) => {
                // Save any normal-screen prefix that arrived right before entering alt-screen.
                if let Some((enter_pos, _)) = find_first_seq(bytes, ALT_ENTER_SEQS) {
                    self.normal_history.push(&bytes[..enter_pos]);
                }
            }
            (true, true) => {
                // Pure alt-screen TUI traffic: keep vt100 updated, do not pollute normal history.
            }
            (true, false) => {
                // Save only the normal-screen output emitted after leaving alt-screen.
                if let Some(exit_end) = find_last_seq_end(bytes, ALT_EXIT_SEQS) {
                    self.normal_history.push(&bytes[exit_end..]);
                } else {
                    self.normal_history.push(bytes);
                }
            }
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        self.parser.set_size(at_least_one(rows), at_least_one(cols));
        self.normal_history.resize(TermSize { cols, rows });
    }

    /// The current screen and up to `history` bytes from before, in the sizes they were
    /// drawn for.
    pub fn picture(&self, history: usize) -> Vec<Part> {
        let mut parts = self.normal_history.parts(history);
        if self.normal_history.len() <= history {
            parts[0]
                .bytes
                .splice(..0, self.restored_prefix.iter().copied());
        }
        let screen = self.parser.screen();
        if let Some(last) = parts.last_mut().filter(|_| screen.alternate_screen()) {
            last.bytes.extend_from_slice(b"\x1b[?1049h");
            last.bytes
                .extend_from_slice(screen.state_formatted().as_bytes());
        }
        parts
    }

    pub fn snapshot_for_attach(&self) -> Snapshot {
        let screen = self.parser.screen();
        let before = self.restored_prefix.len();
        let mut out = Vec::with_capacity(before + self.normal_history.len());
        out.extend_from_slice(&self.restored_prefix);
        let (a, b) = self.normal_history.as_slices();
        out.extend_from_slice(a);
        out.extend_from_slice(b);

        if screen.alternate_screen() {
            // Switch the client terminal into alternate screen BEFORE drawing the TUI
            // state so exiting the TUI (\x1b[?1049l) cleanly restores the normal screen.
            out.extend_from_slice(b"\x1b[?1049h");
            out.extend_from_slice(screen.state_formatted().as_bytes());
        }

        Snapshot {
            data: out,
            sizes: self.normal_history.sizes(before),
        }
    }

    pub fn snapshot_scrollback_text(&mut self, max_lines: usize) -> String {
        let mut lines: Vec<String> = Vec::new();

        // Include plain text from any previously restored prefix first.
        if !self.restored_prefix.is_empty() {
            let prefix_str = String::from_utf8_lossy(&self.restored_prefix);
            for line in prefix_str.lines() {
                if !line.contains("--- restored session ---") {
                    lines.push(line.trim_end_matches('\r').to_string());
                }
            }
        }

        lines.extend(
            if self.parser.screen().alternate_screen() || !self.normal_history.changed_width() {
                lines::on_screen(&mut self.parser)
            } else {
                lines::printed(&self.normal_history.parts(usize::MAX))
            },
        );

        // Trim trailing blank lines
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }

        if lines.len() > max_lines {
            let drop_n = lines.len() - max_lines;
            lines.drain(..drop_n);
        }

        lines.join("\r\n")
    }
}

pub struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    master_fd: Option<RawFd>,
    child_pid: Option<u32>,
    bound_session: Option<(u32, String, String)>,
    status: Arc<Mutex<StatusTracker>>,
    pub state: Arc<Mutex<TerminalState>>,
    pub exited_code: Arc<Mutex<Option<i32>>>,
}

/// Holds the first message for an agent that a new shell starts.
pub const MESSAGE_VARIABLE: &str = "TABMUX_MESSAGE";

/// What a new shell begins with.
#[derive(Default)]
pub struct Begin<'a> {
    pub scrollback: Option<&'a str>,
    pub notice: Option<&'a str>,
    /// The command that brings back an agent's chat.
    pub resume: Option<&'a str>,
    /// For `MESSAGE_VARIABLE`.
    pub message: Option<&'a str>,
}

impl PtySession {
    pub fn spawn(
        tab_id: String,
        cwd: &str,
        size: TermSize,
        begin: Begin<'_>,
        events: broadcast::Sender<ServerEvent>,
        attention_changed: Arc<Notify>,
    ) -> Result<Self, String> {
        let (cols, rows) = (size.cols.max(10), size.rows.max(4));
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("openpty failed: {e}"))?;

        let shell = detect_user_shell();
        let mut cmd = CommandBuilder::new(&shell);
        if crate::background::starts_login_shells() {
            cmd.arg("-l");
        }
        #[cfg(target_os = "macos")]
        if let Some(cli_dir) = current_bundle_cli_dir() {
            let path = append_dir_to_path(std::env::var_os("PATH").as_deref(), &cli_dir);
            cmd.env("PATH", path);
        }
        if Path::new(cwd).is_dir() {
            cmd.cwd(cwd);
        }
        for (name, value) in crate::background::desktop() {
            cmd.env(name, value);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TABMUX_TAB_ID", &tab_id);
        cmd.env("TABMUX_SOCKET", tabmux_protocol::default_socket_path());
        fit_to_every_screen(&mut cmd);
        match begin.message {
            Some(message) => cmd.env(MESSAGE_VARIABLE, message),
            None => cmd.env_remove(MESSAGE_VARIABLE),
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("failed to spawn shell '{shell}': {e}"))?;
        drop(pair.slave);

        let child_pid = child.process_id();
        let master_fd = pair.master.as_raw_fd();
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("clone reader failed: {e}"))?;
        let mut writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("take writer failed: {e}"))?;

        let mut term_state = TerminalState::new(cols, rows, begin.scrollback);
        if let Some(n) = begin.notice {
            term_state.push_notice(n);
        }
        if let Some(rc) = begin.resume {
            term_state.push_notice(&format!("resuming session: {rc}"));
        }
        let state = Arc::new(Mutex::new(term_state));
        let exited_code = Arc::new(Mutex::new(None));

        // If an agent resume command is requested, write it after a brief shell-init delay.
        if let Some(rc) = begin.resume {
            let _ = writer.write_all(format!("{rc}\n").as_bytes());
            let _ = writer.flush();
        }

        let status = Arc::new(Mutex::new(StatusTracker::default()));
        // Answers go out right here. A program takes a late one for typing, or gives up.
        let mut answers = master_fd.and_then(|fd| {
            let fd = unsafe { BorrowedFd::borrow_raw(fd) };
            fd.try_clone_to_owned().ok().map(std::fs::File::from)
        });

        let reader_status = Arc::clone(&status);
        let reader_state = Arc::clone(&state);
        let reader_exit = Arc::clone(&exited_code);
        let reader_tab_id = tab_id.clone();

        std::thread::Builder::new()
            .name(format!("pty-read-{}", &tab_id[..tab_id.len().min(8)]))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let chunk = buf[..n].to_vec();
                            if let Ok(mut status) = reader_status.lock() {
                                let fed = status.feed(&chunk, now_ms());
                                if let Some(out) = answers.as_mut().filter(|_| fed.asked > 0) {
                                    answer(out, fed.asked);
                                }
                                if fed.attention_changed || fed.working_changed {
                                    attention_changed.notify_one();
                                }
                            }
                            // Announced under the lock, so that a picture taken in between
                            // neither misses this output nor gets it twice.
                            let mut state = reader_state.lock();
                            if let Ok(state) = &mut state {
                                state.process_output(&chunk);
                            }
                            let _ = events.send(ServerEvent::TabOutput {
                                tab_id: reader_tab_id.clone(),
                                data: chunk,
                            });
                        }
                        Err(_) => break,
                    }
                }
                if reader_status.lock().is_ok_and(|mut s| s.program_ended()) {
                    attention_changed.notify_one();
                }
                let code = 0;
                if let Ok(mut ex) = reader_exit.lock() {
                    if ex.is_none() {
                        *ex = Some(code);
                    }
                }
                let _ = events.send(ServerEvent::TabExited {
                    tab_id: reader_tab_id,
                    code,
                });
            })
            .map_err(|e| format!("failed to spawn reader thread: {e}"))?;

        Ok(Self {
            master: pair.master,
            writer,
            child,
            master_fd,
            child_pid,
            bound_session: None,
            status,
            state,
            exited_code,
        })
    }

    pub fn write(&mut self, data: &[u8]) -> Result<(), String> {
        self.writer
            .write_all(data)
            .map_err(|e| format!("pty write failed: {e}"))?;
        self.writer
            .flush()
            .map_err(|e| format!("pty flush failed: {e}"))
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), String> {
        let cols = cols.max(10);
        let rows = rows.max(4);
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("pty resize failed: {e}"))?;
        let in_alt = if let Ok(mut guard) = self.state.lock() {
            guard.resize(cols, rows);
            guard.parser.screen().alternate_screen()
        } else {
            false
        };
        if in_alt {
            // Linux skips SIGWINCH when TIOCSWINSZ has unchanged dimensions; force a repaint.
            self.send_sigwinch();
        }
        Ok(())
    }

    pub fn snapshot_for_attach(&self) -> Snapshot {
        let bytes = self
            .state
            .lock()
            .map(|s| s.snapshot_for_attach())
            .unwrap_or_default();
        self.send_sigwinch();
        bytes
    }

    /// The current picture, and all events from right after it.
    pub fn follow(
        &self,
        events: &broadcast::Sender<ServerEvent>,
        history: usize,
    ) -> (Vec<Part>, broadcast::Receiver<ServerEvent>) {
        let state = self.state.lock();
        let picture = state.as_ref().map(|s| s.picture(history));
        (picture.unwrap_or_default(), events.subscribe())
    }

    pub fn bracketed_paste(&self) -> bool {
        let state = self.state.lock();
        state.is_ok_and(|s| s.parser.screen().bracketed_paste())
    }

    pub fn send_sigwinch(&self) {
        if let Some(fd) = self.master_fd {
            let pgrp = unsafe { libc::tcgetpgrp(fd) };
            if pgrp > 0 {
                unsafe {
                    libc::kill(-pgrp, libc::SIGWINCH);
                }
            }
        }
    }

    pub fn bind_session(
        &mut self,
        rules: &[AgentResumeRule],
        id: String,
        reporter: Option<(&str, u32)>,
    ) -> Result<bool, String> {
        let info = inspect_pty_foreground(self.master_fd, self.child_pid, rules);
        let (Some(pid), Some(agent)) = (info.agent_pid, info.agent) else {
            return Err("Start an agent in this tab before saving its chat ID.".into());
        };
        if !rules.iter().any(|rule| {
            rule.name == agent.tool && rule.resume_id_args.iter().any(|arg| arg.contains("{id}"))
        }) {
            return Err("This agent has no session ID resume rule.".into());
        }
        if let Some((tool, peer)) = reporter {
            if tool != agent.tool || !crate::process::is_agent_hook(peer, pid, rules) {
                return Err("Hook does not belong to the foreground agent.".into());
            }
            // PreInvocation can repeat many times during one turn.
            if self
                .bound_session
                .as_ref()
                .is_some_and(|(owner, name, current)| {
                    *owner == pid && name == tool && *current == id
                })
            {
                return Ok(false);
            }
        }
        self.bound_session = Some((pid, agent.tool, id));
        Ok(true)
    }

    pub fn inspect(&mut self, rules: &[AgentResumeRule], saving: bool) -> ProcessInfo {
        let mut info = inspect_pty_foreground(self.master_fd, self.child_pid, rules);
        if let (Some(pid), Some(agent)) = (info.agent_pid, &mut info.agent) {
            if let Some((owner, tool, id)) = &self.bound_session {
                if pid == *owner && agent.tool == *tool {
                    agent.session_id = Some(id.clone());
                    if saving {
                        crate::session_id::follow_moved(agent, pid);
                    }
                    return info;
                }
            }
            if saving {
                crate::session_id::resolve(agent, pid);
            }
        }
        self.bound_session = None;
        info
    }

    pub fn attention(&self) -> Option<Attention> {
        self.status.lock().ok()?.attention()
    }

    /// The last answer of the agent.
    pub fn said(&self) -> Option<String> {
        self.status.lock().ok()?.said().map(str::to_string)
    }

    pub fn notice_names(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.notice_names();
        }
    }

    /// Names of files that were on the screen, and the text that may contain more.
    pub fn mentions(&self) -> (Vec<String>, String) {
        let Ok(mut state) = self.state.lock() else {
            return Default::default();
        };
        state.notice_names();
        let names = state.names.iter().cloned().collect();
        (names, state.snapshot_scrollback_text(SEARCHED_LINES))
    }

    pub fn doing(&self) -> Option<String> {
        self.status.lock().ok()?.doing().map(str::to_string)
    }

    pub fn working(&self) -> bool {
        self.status.lock().is_ok_and(|s| s.working())
    }

    pub fn mark_seen(&self) {
        if let Ok(mut status) = self.status.lock() {
            status.mark_seen();
        }
    }

    /// A program that was killed cannot take its request back, so look for the shell
    /// being in front again. Returns whether that changed what the tab asks for.
    pub fn drop_ended_report(&self, rules: &[AgentResumeRule]) -> bool {
        if !self.status.lock().is_ok_and(|s| s.has_live()) {
            return false;
        }
        let front = self.master_fd.map(|fd| unsafe { libc::tcgetpgrp(fd) });
        if front.and_then(|pid| u32::try_from(pid).ok()) != self.child_pid {
            return false;
        }
        // An agent started with `exec` takes the place of the shell.
        inspect_pty_foreground(self.master_fd, self.child_pid, rules)
            .agent
            .is_none()
            && self.status.lock().is_ok_and(|mut s| s.program_ended())
    }

    pub fn poll_exit_code(&mut self) -> Option<i32> {
        if let Ok(Some(status)) = self.child.try_wait() {
            let code = status.exit_code() as i32;
            if let Ok(mut ex) = self.exited_code.lock() {
                *ex = Some(code);
            }
            return Some(code);
        }
        self.exited()
    }

    /// What was found out about the end of the shell so far.
    pub fn exited(&self) -> Option<i32> {
        self.exited_code.lock().ok().and_then(|g| *g)
    }

    pub fn snapshot_scrollback_text(&self, max_lines: usize) -> String {
        self.state
            .lock()
            .map(|mut s| s.snapshot_scrollback_text(max_lines))
            .unwrap_or_default()
    }

    /// Gracefully terminate foreground process + shell so CLIs flush session files.
    pub fn graceful_shutdown(&mut self) {
        if let Some(fd) = self.master_fd {
            let pgrp = unsafe { libc::tcgetpgrp(fd) };
            if pgrp > 0 {
                unsafe {
                    libc::kill(-pgrp, libc::SIGHUP);
                }
            }
        }
        if let Some(pid) = self.child_pid {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGHUP);
            }
        }

        for _ in 0..8 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        if let Some(pid) = self.child_pid {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }

        for _ in 0..6 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let _ = self.child.kill();
    }
}

fn now_ms() -> u64 {
    let since = std::time::SystemTime::UNIX_EPOCH.elapsed();
    since.map_or(0, |d| d.as_millis() as u64)
}

/// Tells a program that its status reports are understood. Never waits: the program
/// may be stuck until its output is read, which is up to the same thread.
fn answer(terminal: &mut std::fs::File, times: usize) {
    use std::os::fd::AsRawFd;
    let fd = terminal.as_raw_fd();
    if usize::try_from(fd).map_or(true, |fd| fd >= libc::FD_SETSIZE) {
        return;
    }
    for _ in 0..times.min(4) {
        // Not `poll`, which does not work with every terminal device on macOS.
        let ready = unsafe {
            let mut writable: libc::fd_set = std::mem::zeroed();
            libc::FD_SET(fd, &mut writable);
            let none = std::ptr::null_mut();
            let mut now: libc::timeval = std::mem::zeroed();
            libc::select(fd + 1, none, &mut writable, none, &mut now)
        };
        if ready != 1 {
            return;
        }
        let _ = terminal.write_all(status::REPLY);
    }
}

#[cfg(target_os = "macos")]
fn current_bundle_cli_dir() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let resolved = std::fs::canonicalize(&exe).unwrap_or(exe);
    bundle_cli_dir_from_exe(&resolved)
}

#[cfg(any(target_os = "macos", test))]
fn bundle_cli_dir_from_exe(exe: &Path) -> Option<std::path::PathBuf> {
    let macos_dir = exe.parent()?;
    if macos_dir.file_name() != Some(std::ffi::OsStr::new("MacOS")) {
        return None;
    }
    if macos_dir.parent().and_then(Path::file_name) != Some(std::ffi::OsStr::new("Contents")) {
        return None;
    }
    if !macos_dir.join("tabmux").is_file() {
        return None;
    }
    Some(macos_dir.to_path_buf())
}

#[cfg(any(target_os = "macos", test))]
fn append_dir_to_path(current_path: Option<&std::ffi::OsStr>, dir: &Path) -> std::ffi::OsString {
    let mut paths: Vec<std::path::PathBuf> = current_path
        .filter(|p| !p.is_empty())
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    if !paths.iter().any(|existing| existing == dir) {
        paths.push(dir.to_path_buf());
    }
    std::env::join_paths(paths).unwrap_or_else(|_| dir.as_os_str().to_os_string())
}

pub fn detect_user_shell() -> String {
    if let Ok(shell) = std::env::var("SHELL") {
        if !shell.trim().is_empty() && Path::new(&shell).exists() {
            return shell;
        }
    }
    if Path::new("/bin/zsh").exists() {
        "/bin/zsh".to_string()
    } else if Path::new("/bin/bash").exists() {
        "/bin/bash".to_string()
    } else {
        "/bin/sh".to_string()
    }
}

const CLAUDE_SCROLLS_SIDEWAYS: &str = "CLAUDE_CODE_HORIZONTAL_SCROLL";

/// Claude Code draws wide tables and code past the edge and scrolls them with the mouse,
/// which phones do not have. Without this it fits them to the screen. The user's own
/// setting wins.
fn fit_to_every_screen(cmd: &mut CommandBuilder) {
    if cmd.get_env(CLAUDE_SCROLLS_SIDEWAYS).is_none() {
        cmd.env(CLAUDE_SCROLLS_SIDEWAYS, "0");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_fits_wide_tables_to_the_screen() {
        let mut cmd = CommandBuilder::new("sh");
        cmd.env_remove(CLAUDE_SCROLLS_SIDEWAYS);
        fit_to_every_screen(&mut cmd);
        assert_eq!(cmd.get_env(CLAUDE_SCROLLS_SIDEWAYS), Some("0".as_ref()));

        cmd.env(CLAUDE_SCROLLS_SIDEWAYS, "1");
        fit_to_every_screen(&mut cmd);
        assert_eq!(cmd.get_env(CLAUDE_SCROLLS_SIDEWAYS), Some("1".as_ref()));
    }

    #[test]
    fn reattach_in_alt_screen_restores_clean_normal_screen_on_exit() {
        let mut state = TerminalState::new(80, 24, None);

        // 1. User starts claude from normal shell prompt
        state.process_output(b"panda@pop-os:~$ claude\r\n");

        // 2. Claude enters alternate screen and draws its TUI
        state.process_output(
            b"\x1b[?1049h\x1b[HClaude Code v2.1.332\r\n> hello\r\n\x1b[10;1HStatus bar",
        );

        // 3. Client reattaches while Claude is active
        let snap = state.snapshot_for_attach();
        let mut client = vt100::Parser::new(at_least_one(24), at_least_one(80), 100);
        client.process(&snap.data);

        assert!(
            client.screen().alternate_screen(),
            "client must be in alternate screen after reattach"
        );
        assert!(client.screen().contents().contains("Claude Code v2.1.332"));

        // 4. User runs /exit -> Claude leaves alternate screen and prints resume command
        let exit_seq =
            b"\x1b[?1049lResume this session with:\r\nclaude --resume abc-123\r\npanda@pop-os:~$ ";
        state.process_output(exit_seq);
        client.process(exit_seq);

        assert!(
            !client.screen().alternate_screen(),
            "client must return to normal screen after exit"
        );
        let contents = client.screen().contents();
        assert!(contents.contains("Resume this session with:"));
        assert!(contents.contains("claude --resume abc-123"));
        assert!(contents.contains("panda@pop-os:~$"));
        assert!(
            !contents.contains("v2.1.332") && !contents.contains("Status bar"),
            "stale alt-screen TUI leaked onto normal screen: {contents:?}"
        );

        // 5. Reattaching *after* Claude exited should also stay completely clean
        let post_exit_snap = state.snapshot_for_attach();
        let mut client2 = vt100::Parser::new(at_least_one(24), at_least_one(80), 100);
        client2.process(&post_exit_snap.data);
        let contents2 = client2.screen().contents();
        assert!(!client2.screen().alternate_screen());
        assert!(contents2.contains("Resume this session with:"));
        assert!(
            !contents2.contains("v2.1.332") && !contents2.contains("Status bar"),
            "stale alt-screen TUI leaked into post-exit snapshot: {contents2:?}"
        );
    }

    const WIDE: TermSize = TermSize { cols: 60, rows: 6 };
    const PHONE: TermSize = TermSize { cols: 20, rows: 5 };

    #[test]
    fn a_snapshot_says_what_was_printed_in_which_size() {
        let mut state = TerminalState::new(WIDE.cols, WIDE.rows, Some("before"));
        let start = state.snapshot_for_attach().data.len();
        state.process_output(b"wide\r\n");
        state.resize(PHONE.cols, PHONE.rows);
        state.process_output(b"narrow\r\n");
        let snapshot = state.snapshot_for_attach();
        let narrow = start + "wide\r\n".len();
        assert_eq!(&snapshot.data[narrow..], b"narrow\r\n");
        let at = |at, size| SizeChange { at, size };
        assert_eq!(snapshot.sizes, [at(0, WIDE), at(narrow, PHONE)]);
    }

    /// A narrower screen forgets what no longer fits on it.
    #[test]
    fn using_a_phone_cuts_nothing_off_the_saved_text() {
        let long = "a line that is much longer than the screen of a phone";
        let mut state = TerminalState::new(WIDE.cols, WIDE.rows, None);
        for n in 0..8 {
            state.process_output(format!("{n} {long}\r\n").as_bytes());
        }
        state.process_output(b"$ ");
        state.resize(PHONE.cols, PHONE.rows);
        // The shell draws its prompt again, and more is printed.
        state.process_output(b"\r\x1b[J$ echo hi\r\nhi\r\n$ ");
        state.resize(WIDE.cols, WIDE.rows);
        state.process_output(b"\r\x1b[J$ exit\r\n");
        let mut expected: Vec<String> = (0..8).map(|n| format!("{n} {long}")).collect();
        expected.extend(["$ echo hi", "hi", "$ exit"].map(String::from));
        let saved = state.snapshot_scrollback_text(100);
        assert_eq!(saved.split("\r\n").collect::<Vec<_>>(), expected);
        assert_eq!(state.snapshot_scrollback_text(2), "hi\r\n$ exit");
    }

    /// Agents draw their last lines again and again, with the cursor in between.
    #[test]
    fn what_was_drawn_over_is_not_saved() {
        let mut state = TerminalState::new(WIDE.cols, WIDE.rows, None);
        state.process_output(b"$ agent\r\n> type here\r\n  a hint below\x1b[1A\x1b[3G");
        state.resize(PHONE.cols, PHONE.rows);
        state.process_output(b"\r\x1b[J> narrow\r\n  hint\x1b[1A\x1b[3G");
        state.resize(WIDE.cols, WIDE.rows);
        state.process_output(b"\r\x1b[J> wide\r\n  hint");
        let saved = state.snapshot_scrollback_text(100);
        assert_eq!(saved, "$ agent\r\n> wide\r\n  hint");
    }

    #[test]
    fn bundle_cli_dir_detects_macos_app_bundle_only() {
        let dir = tempfile::TempDir::new().unwrap();
        let macos_dir = dir.path().join("tabmux.app/Contents/MacOS");
        std::fs::create_dir_all(&macos_dir).unwrap();
        let tabmuxd = macos_dir.join("tabmuxd");
        std::fs::write(&tabmuxd, b"").unwrap();

        // Missing sibling `tabmux` binary -> None.
        assert_eq!(bundle_cli_dir_from_exe(&tabmuxd), None);

        // Present inside Contents/MacOS -> Some(Contents/MacOS).
        std::fs::write(macos_dir.join("tabmux"), b"").unwrap();
        assert_eq!(
            bundle_cli_dir_from_exe(&tabmuxd).as_deref(),
            Some(macos_dir.as_path())
        );

        // Non-bundle directory (e.g. target/debug) -> None even if sibling `tabmux` exists.
        let dev_dir = dir.path().join("target/debug");
        std::fs::create_dir_all(&dev_dir).unwrap();
        let dev_daemon = dev_dir.join("tabmuxd");
        std::fs::write(&dev_daemon, b"").unwrap();
        std::fs::write(dev_dir.join("tabmux"), b"").unwrap();
        assert_eq!(bundle_cli_dir_from_exe(&dev_daemon), None);
    }

    #[test]
    fn append_dir_to_path_appends_once_and_preserves_order() {
        let cli_dir = Path::new("/Applications/tabmux.app/Contents/MacOS");

        let joined = append_dir_to_path(Some(std::ffi::OsStr::new("/usr/bin:/bin")), cli_dir);
        let parts: Vec<std::path::PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(
            parts,
            vec![
                std::path::PathBuf::from("/usr/bin"),
                std::path::PathBuf::from("/bin"),
                cli_dir.to_path_buf(),
            ]
        );

        // Already present (including trailing slash) -> no duplicate.
        let already = append_dir_to_path(
            Some(std::ffi::OsStr::new(
                "/usr/bin:/Applications/tabmux.app/Contents/MacOS/:/bin",
            )),
            cli_dir,
        );
        let already_parts: Vec<std::path::PathBuf> = std::env::split_paths(&already).collect();
        assert_eq!(already_parts.len(), 3);

        // None or empty PATH -> just the bundle dir.
        assert_eq!(
            append_dir_to_path(None, cli_dir),
            cli_dir.as_os_str().to_os_string()
        );
        assert_eq!(
            append_dir_to_path(Some(std::ffi::OsStr::new("")), cli_dir),
            cli_dir.as_os_str().to_os_string()
        );
    }
}
