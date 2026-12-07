# tabmux Design Spec

## Overview
**tabmux** is a lightweight, cross-platform (Linux & macOS) terminal multiplexer GUI built with **Tauri v2**, **`xterm.js`**, and a tiny standalone Rust PTY daemon (**`tabmuxd`**).

It focuses on one focused workflow with minimal memory usage:
- **Vertical renameable workspaces** in a left sidebar, each displaying its name and its currently selected tab.
- **Horizontal renameable tabs** along the top bar for the active workspace (one terminal per tab).
- **Two distinct close modes:**
  - **Detach / Restart (window close):** GUI exits (~60 MB webview freed); `tabmuxd` (~5 MB) keeps shells and running tools (`claude`, `codex`, `agy`, `pi`, servers, etc.) alive and reattaches cleanly on reopen.
  - **Full Quit (`Ctrl+Shift+Q` / `Cmd+Q` or Quit button):** Snapshots layout, scrollback, working directories, and active coding-agent sessions to disk, gracefully stops `tabmuxd` (0 MB RAM), and restores everything—including agent resume commands—on next launch.

## Architecture
Workspace layout:
- `crates/tabmux-protocol` — Pure Rust Unix-socket wire protocol (4-byte big-endian length-prefixed JSON frames).
- `crates/tabmuxd` — Headless PTY daemon managing `Workspace -> Tab -> PtySession`, a headless `vt100::Parser` per tab (clean TUI reattach snapshots + `SIGWINCH`), native process/`cwd` inspection (Linux `/proc`, macOS `libproc`/`sysctl`), and atomic session persistence.
- `src-tauri` — Thin Tauri v2 desktop wrapper that connects to or spawns `tabmuxd`, bridges commands and byte streams via Tauri IPC `Channel`, and maps window close vs. full quit.
- `src` — Minimal TypeScript + CSS + `@xterm/xterm` frontend (no heavy framework overhead).

## Data Flow
1. On startup, `src-tauri` checks the Unix socket (`$XDG_RUNTIME_DIR/tabmux.sock` on Linux, `$TMPDIR/tabmux-$USER.sock` on macOS).
   - If `tabmuxd` is running → attaches to live workspaces/tabs and requests a clean `vt100` screen + scrollback replay for each tab.
   - If not running → spawns `tabmuxd` (which loads `session.json` if present, recreates workspaces/tabs, seeds saved scrollback, starts login shells in saved `cwd`s, and queues agent resume commands).
2. Keyboard input flows: `xterm.js` → Tauri `write_tab` command → `tabmuxd` PTY writer.
3. PTY output flows: `tabmuxd` reader thread → updates `vt100::Parser` + scrollback buffer → sends `TabOutput` frame over socket → `src-tauri` forwards via Tauri `Channel` → `xterm.js`.

## Agent Session Restore (`claude`, `codex`, `agy`, `pi`)
Before Full Quit (and on periodic 30s autosave), `tabmuxd` inspects each tab's foreground process group (`tcgetpgrp`):
- Resolves `cwd` and `argv` (detecting both native binaries and `node`-wrapped scripts).
- Matches against built-in/configurable rules in `config.json`:
  - `claude` → `claude --continue` (or `claude --resume <id>` if explicit ID present)
  - `codex` → `codex resume --last` (or `codex resume <id>`)
  - `agy` → `agy --continue` (or `agy --resume <id>`)
  - `pi` → `pi --continue` (or `pi --session <id>`)
- On Full Quit, sends `SIGHUP` then `SIGTERM` (grace period) so agents flush session state to disk before exit.
- On restore, writes saved scrollback into the tab, starts a fresh shell in the saved `cwd` (falling back to `$HOME` if deleted), and executes the resume command.

## Error Handling
- Stale Unix socket: probe connect before unlinking (`ECONNREFUSED` only).
- Deleted `cwd` on restore: fall back to `$HOME` with an inline notice.
- Exited shell in a tab: keep tab open and display exit notice; pressing Enter restarts the shell in that tab.
- Atomic state writes: write `session.json.tmp` then rename to `session.json`.

## Testing
- Unit tests in `tabmux-protocol` (framing/serialization round-trips).
- Unit tests in `tabmuxd` (agent detection for native + `node`-wrapped CLIs, explicit session ID extraction, atomic persistence, missing `cwd` fallback).
- Integration tests in `tabmuxd` (real PTY shell spawn, write/read, detach & reattach preserving live state, graceful shutdown & restore).
- Frontend unit tests (Vitest) for workspace/tab state transitions and active-tab tracking.
