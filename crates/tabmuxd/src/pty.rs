use crate::config::AgentResumeRule;
use crate::process::{inspect_pty_foreground, ProcessInfo};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::RawFd;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tabmux_protocol::ServerEvent;
use tokio::sync::broadcast;

const RAW_HISTORY_CAP: usize = 256 * 1024; // 256 KiB per tab

pub struct TerminalState {
    parser: vt100::Parser,
    raw_history: VecDeque<u8>,
    restored_prefix: Vec<u8>,
    cols: u16,
    rows: u16,
}

impl TerminalState {
    pub fn new(cols: u16, rows: u16, restored_scrollback: Option<&str>) -> Self {
        let mut restored_prefix = Vec::new();
        if let Some(sb) = restored_scrollback {
            let trimmed = sb.trim_end_matches(['\r', '\n']);
            if !trimmed.is_empty() {
                restored_prefix.extend_from_slice(trimmed.as_bytes());
                restored_prefix.extend_from_slice(
                    b"\r\n\x1b[2m--- restored session ---\x1b[0m\r\n",
                );
            }
        }
        Self {
            parser: vt100::Parser::new(rows, cols, 2000),
            raw_history: VecDeque::with_capacity(4096),
            restored_prefix,
            cols,
            rows,
        }
    }

    pub fn push_notice(&mut self, msg: &str) {
        let formatted = format!("\x1b[2m[tabmux] {msg}\x1b[0m\r\n");
        self.restored_prefix.extend_from_slice(formatted.as_bytes());
    }

    pub fn process_output(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
        if self.raw_history.len() + bytes.len() > RAW_HISTORY_CAP {
            let overflow = (self.raw_history.len() + bytes.len()).saturating_sub(RAW_HISTORY_CAP);
            let drop_count = overflow.min(self.raw_history.len());
            self.raw_history.drain(..drop_count);
        }
        if bytes.len() >= RAW_HISTORY_CAP {
            self.raw_history.clear();
            self.raw_history
                .extend(&bytes[bytes.len() - RAW_HISTORY_CAP..]);
        } else {
            self.raw_history.extend(bytes);
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        self.parser.set_size(rows, cols);
    }

    pub fn snapshot_for_attach(&self) -> Vec<u8> {
        let screen = self.parser.screen();
        if screen.alternate_screen() {
            return screen.state_formatted();
        }
        let mut out = Vec::with_capacity(self.restored_prefix.len() + self.raw_history.len());
        out.extend_from_slice(&self.restored_prefix);
        let (a, b) = self.raw_history.as_slices();
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        out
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

        // Walk vt100 scrollback + visible rows.
        self.parser.set_scrollback(usize::MAX);
        let total_scrollback = self.parser.screen().scrollback();
        let rows = self.rows as usize;

        if total_scrollback > 0 {
            let mut offset = total_scrollback;
            while offset > 0 {
                self.parser.set_scrollback(offset);
                let step = offset.min(rows);
                for r in 0..step {
                    lines.push(extract_row_text(self.parser.screen(), r as u16, self.cols));
                }
                offset -= step;
            }
        }

        self.parser.set_scrollback(0);
        for r in 0..rows {
            lines.push(extract_row_text(self.parser.screen(), r as u16, self.cols));
        }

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

fn extract_row_text(screen: &vt100::Screen, row: u16, cols: u16) -> String {
    let mut s = String::new();
    for c in 0..cols {
        if let Some(cell) = screen.cell(row, c) {
            if !cell.is_wide_continuation() {
                let contents = cell.contents();
                if contents.is_empty() {
                    s.push(' ');
                } else {
                    s.push_str(&contents);
                }
            }
        }
    }
    s.trim_end().to_string()
}

pub struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    master_fd: Option<RawFd>,
    child_pid: Option<u32>,
    pub state: Arc<Mutex<TerminalState>>,
    pub exited_code: Arc<Mutex<Option<i32>>>,
}

impl PtySession {
    pub fn spawn(
        tab_id: String,
        cwd: &str,
        cols: u16,
        rows: u16,
        restored_scrollback: Option<&str>,
        notice: Option<&str>,
        resume_cmd: Option<String>,
        events: broadcast::Sender<ServerEvent>,
    ) -> Result<Self, String> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(4),
                cols: cols.max(10),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("openpty failed: {e}"))?;

        let shell = detect_user_shell();
        let mut cmd = CommandBuilder::new(&shell);
        #[cfg(target_os = "macos")]
        {
            cmd.arg("-l");
        }
        if Path::new(cwd).is_dir() {
            cmd.cwd(cwd);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TABMUX_TAB_ID", &tab_id);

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

        let mut term_state = TerminalState::new(cols.max(10), rows.max(4), restored_scrollback);
        if let Some(n) = notice {
            term_state.push_notice(n);
        }
        if let Some(ref rc) = resume_cmd {
            term_state.push_notice(&format!("resuming session: {rc}"));
        }
        let state = Arc::new(Mutex::new(term_state));
        let exited_code = Arc::new(Mutex::new(None));

        // If an agent resume command is requested, write it after a brief shell-init delay.
        if let Some(rc) = resume_cmd {
            let _ = writer.write_all(format!("{rc}\n").as_bytes());
            let _ = writer.flush();
        }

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
                            if let Ok(mut guard) = reader_state.lock() {
                                guard.process_output(&chunk);
                            }
                            let _ = events.send(ServerEvent::TabOutput {
                                tab_id: reader_tab_id.clone(),
                                data: chunk,
                            });
                        }
                        Err(_) => break,
                    }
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
        if let Ok(mut guard) = self.state.lock() {
            guard.resize(cols, rows);
        }
        Ok(())
    }

    pub fn snapshot_for_attach(&self) -> Vec<u8> {
        let bytes = self
            .state
            .lock()
            .map(|s| s.snapshot_for_attach())
            .unwrap_or_default();
        self.send_sigwinch();
        bytes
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

    pub fn inspect(&self, rules: &[AgentResumeRule]) -> ProcessInfo {
        inspect_pty_foreground(self.master_fd, self.child_pid, rules)
    }

    pub fn poll_exit_code(&mut self) -> Option<i32> {
        if let Ok(Some(status)) = self.child.try_wait() {
            let code = status.exit_code() as i32;
            if let Ok(mut ex) = self.exited_code.lock() {
                *ex = Some(code);
            }
            return Some(code);
        }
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
