# tabmux

Lightweight, cross-platform (**Linux & macOS**) terminal workspace multiplexer built with **Tauri v2**, **`xterm.js`**, and a tiny Rust PTY daemon (**`tabmuxd`**).

## Features
- **Vertical renameable workspaces** in a sleek left sidebar — each workspace displays its name and its currently selected tab.
- **Horizontal renameable tabs** along the top bar for the active workspace (one terminal per tab, starting in the workspace folder).
- **Read-only Markdown & HTML preview tabs:** `Ctrl+Click` (Linux) / `Cmd+Click` (macOS) any `.md`/`.markdown`/`.mdx`/`.html`/`.htm` path in terminal output — absolute (`/...`, `~/...`, `file:///...`) or relative (resolved against the tab's `cwd`, ancestor/`.git` root, or `$HOME`) — or run `tabmux open <path>` from the shell to open it rendered right beside your terminal tab with auto-refresh and Rendered/Source toggle. HTML previews run in a sandboxed iframe backed by an on-demand loopback-only static server so sibling CSS/JS/image assets load with no manual dev server.
- **Low RAM architecture:**
  - **Restart (`Restart` button):** Restarts the GUI window while `tabmuxd` (~5 MB RAM) keeps every shell and running process alive, reattaching immediately with clean `vt100` screen replay + `SIGWINCH` repaint.
  - **Full Quit (Close Window `×` or `Ctrl+Shift+Q` / `Cmd+Q`):** Atomically snapshots workspaces, tabs, working directories, scrollback contents, and active coding-agent sessions, then shuts down `tabmuxd` cleanly (**0 MB RAM**).
- **Coding-agent session restore** remembers identified chats for `claude`, `codex`, `agy`, and `pi` after a full quit or OS reboot. Configure resume rules in `~/.config/tabmux/config.json`.

## Install (Prebuilt Binaries)

Download the latest release from [**GitHub Releases**](https://github.com/ramkrish0403/tabmux/releases/latest):

### Ubuntu / Pop!_OS / Debian
```bash
sudo apt install ./tabmux_*_amd64.deb
```

### Fedora / RHEL
```bash
sudo dnf install ./tabmux-*.x86_64.rpm
```

### Any Linux (AppImage)
```bash
chmod +x tabmux_*_amd64.AppImage
./tabmux_*_amd64.AppImage
```

### macOS (Apple Silicon & Intel)
1. Download the `.dmg` (`aarch64` for M1/M2/M3/M4, `x64` for Intel) and drag **tabmux.app** to **Applications**.
2. Since release builds are not yet notarized with an Apple Developer certificate, clear macOS quarantine once before launching:
   ```bash
   xattr -cr /Applications/tabmux.app
   ```

## CLI Commands
```bash
tabmux open <path>       # open a .md or .html file as a rendered preview tab
tabmux update            # download and install latest release (prompts to restart if running)
tabmux update --restart  # update and restart tabmuxd + GUI automatically
tabmux update --check    # check for updates without installing
```

## Workspace folders and menus

Choose **+ Workspace** and pick a folder. The workspace starts with the folder’s name. New terminals start there even after you run `cd` or switch to a preview. Use the sidebar folder icon to set or change the folder without moving running shells. Workspaces without a folder keep inheriting the active tab’s directory.

Right-click a workspace to open a tab, choose a folder, rename it, or close it. Right-click a tab to rename it, copy its directory or preview file path, restart an exited shell, or close the tab.

## Restoring chats after a reboot

Tabmux saves explicit session IDs and checks the foreground agent’s open session files or process metadata when saving. Two tabs in the same folder can resume different chats. If a chat ID is missing or another tab already restored that chat, the tab opens a shell with its scrollback and a notice. Older saves without IDs cannot identify the original chat. Legacy `continue_args` are ignored during restore.

Shared servers can hide the conversation ID from the terminal. To associate a chat manually, copy its UUID while the agent is running, right-click that terminal tab and choose **Save Chat ID from Clipboard**. This overrides detection for the current agent process. If you switch chats inside that process, save the new ID. You can also start with an explicit ID, such as `codex resume <id>` or `agy --conversation <id>`.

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
| Preview `.md`/`.html` path in output | `Ctrl+Click` | `Cmd+Click` |
| Font zoom | `Ctrl` + `+` / `-` / `0` | `Cmd` + `+` / `-` / `0` |
| **Restart UI (keep shells live)** | **Restart** button | **Restart** button |
| **Full Quit (save & stop all)** | Close window (`×`) or `Ctrl+Shift+Q` | Close window (`×`) or `Cmd+Q` |

## Build from Source

### Prerequisites
- **Linux (Ubuntu / Pop!_OS / Debian):**
  ```bash
  sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libssl-dev patchelf
  ```
- **macOS:** `xcode-select --install`
- **Rust** (`rustup.rs`) and **Node.js 20+**

### Run & Package
```bash
npm install
./scripts/dev.sh           # run in dev mode
./scripts/build-release.sh # build native release installers
```

## Testing
```bash
cargo test    # Rust unit + real-PTY daemon integration tests
npm test      # Frontend unit tests
npm run build # TypeScript typecheck & Vite production build
```

## License
MIT
