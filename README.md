# tabmux

Lightweight, cross-platform (**Linux & macOS**) terminal workspace multiplexer built with **Tauri v2**, **`xterm.js`**, and a tiny Rust PTY daemon (**`tabmuxd`**).

## Features
- **Vertical renameable workspaces** in a sleek left sidebar — each workspace displays its name and its currently selected tab.
- **Horizontal renameable tabs** along the top bar for the active workspace (one terminal per tab, inheriting the active tab's working directory).
- **Low RAM architecture:**
  - **Detach / Restart (Close Window):** Exits the GUI (~60 MB webview freed) while `tabmuxd` (~5 MB RAM) keeps every shell and running process alive. Reopening `tabmux` reattaches instantly with clean `vt100` screen replay + `SIGWINCH` repaint.
  - **Full Quit (`Ctrl+Shift+Q` / `Cmd+Q` or `Quit All`):** Atomically snapshots workspaces, tabs, working directories, scrollback contents, and active coding-agent sessions, then shuts down `tabmuxd` cleanly (**0 MB RAM**).
- **Clean coding-agent session restore:** Automatically detects and restores **`claude`**, **`codex`**, **`agy`**, and **`pi`** sessions (`claude --continue`, `codex resume --last`, `agy --continue`, `pi --continue`, or explicit session IDs) after a Full Quit or OS reboot. Configurable in `~/.config/tabmux/config.json`.

## Shortcuts

| Action | Linux | macOS |
|---|---|---|
| New workspace | `Ctrl+Shift+N` | `Cmd+Shift+N` |
| Rename workspace | Double-click or `Ctrl+Shift+R` | Double-click or `Cmd+R` |
| Jump to workspace 1–9 | `Alt+1` … `Alt+9` | `Option+1` … `Option+9` |
| Prev / Next workspace | `Ctrl+Shift+Up/Down` | `Ctrl+Shift+Up/Down` |
| Toggle sidebar | `Ctrl+Shift+B` | `Cmd+B` |
| New horizontal tab | `Ctrl+Shift+T` | `Cmd+T` |
| Rename tab | Double-click or `Ctrl+Shift+E` | Double-click or `Cmd+E` |
| Close tab | `Ctrl+Shift+W` | `Cmd+W` |
| Prev / Next tab | `Ctrl+Shift+Tab` / `Ctrl+Tab` | `Ctrl+Shift+Tab` / `Ctrl+Tab` |
| Copy / Paste | `Ctrl+Shift+C` / `Ctrl+Shift+V` | `Cmd+C` / `Cmd+V` |
| Font zoom | `Ctrl` + `+` / `-` / `0` | `Cmd` + `+` / `-` / `0` |
| **Detach (keep shells running)** | Close window (`×`) | Close window (`×`) |
| **Full Quit (save & stop all)** | `Ctrl+Shift+Q` or **Quit All** | `Cmd+Q` or **Quit All** |

## Prerequisites

### Linux (Ubuntu / Pop!_OS / Debian)
```bash
sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libssl-dev patchelf
```

### macOS
```bash
xcode-select --install
```

Plus **Rust** (`rustup.rs`) and **Node.js 20+**.

## Development & Build

```bash
# 1. Install frontend dependencies
npm install

# 2. Build the tabmuxd daemon
cargo build --release -p tabmuxd

# 3. Run in dev mode
npm run tauri dev

# 4. Build native installer (.deb / .AppImage on Linux, .dmg / .app on macOS)
npm run tauri build
```

## Testing

```bash
# Rust unit + real-PTY daemon integration tests
cargo test

# Frontend unit tests & TypeScript typecheck
npm test
npm run build
```

## License
MIT
