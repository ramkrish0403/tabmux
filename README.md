# tabmux

Lightweight, cross-platform (**Linux & macOS**) terminal workspace multiplexer built with **Tauri v2**, **`xterm.js`**, and a tiny Rust PTY daemon (**`tabmuxd`**).

## Features
- **Vertical renameable workspaces** in a sleek left sidebar — each workspace displays its name and its currently selected tab.
- **Horizontal renameable tabs** along the top bar for the active workspace (one terminal per tab, starting in the workspace folder).
- **Read-only preview tabs for Markdown, HTML & images:** `Ctrl+Click` (Linux) / `Cmd+Click` (macOS) any `.md`/`.markdown`/`.mdx`/`.html`/`.htm` or image (`.png`/`.jpg`/`.jpeg`/`.gif`/`.webp`/`.avif`/`.svg`/`.bmp`) path in terminal output — absolute (`/...`, `~/...`, `file:///...`) or relative (resolved against the tab's `cwd`, ancestor/`.git` root, or `$HOME`) — or run `tabmux open <path>` from the shell to open it rendered right beside your terminal tab with auto-refresh and Rendered/Source toggle. Images fit the window, and a click shows them in actual size. Markdown shows the images that are in its folder. HTML previews run in a sandboxed iframe backed by an on-demand loopback-only static server so sibling CSS/JS/image assets load with no manual dev server.
- **Browser tabs** beside your terminals. Each one stays in its workspace, while logins are shared by every workspace. Add profiles to stay signed in to several accounts at once. Needs macOS 14 or newer on a Mac. [More below](#browser-tabs).
- **Low RAM architecture:**
  - **Restart (`Restart` button):** Restarts the GUI window while `tabmuxd` (from about 5 MB RAM, growing with the history of your tabs) keeps every shell and running process alive, reattaching immediately with clean `vt100` screen replay + `SIGWINCH` repaint.
  - **Full Quit (Close Window `×` or `Ctrl+Shift+Q` / `Cmd+Q`):** Atomically snapshots workspaces, tabs, working directories, scrollback contents, and active coding-agent sessions, then shuts down `tabmuxd` cleanly (**0 MB RAM**).
- **Marks for agents that need you.** Each workspace shows how many of its agents wait for you and how many have finished. [More below](#agents-that-need-you).
- **Your terminals on your phone**, in its browser, over Tailscale. Answer an agent from anywhere. [More below](#on-your-phone).
- **Your other laptops in the sidebar.** Use their terminals and agents from here, and the other way round. [More below](#on-your-other-laptops).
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

### macOS (Apple Silicon)
1. Download the `.dmg` and drag **tabmux.app** to **Applications**.
2. Since release builds are not yet notarized with an Apple Developer certificate, clear macOS quarantine once before launching:
   ```bash
   xattr -cr /Applications/tabmux.app
   ```

Intel Macs are not supported.

## CLI Commands
```bash
tabmux hooks status      # inspect integration files without changing them
tabmux hooks install     # set up all four agents, or specify names such as codex pi
tabmux hooks remove      # remove Tabmux integrations for all or selected agents
tabmux open <path>       # open a Markdown, HTML or image file as a preview tab
tabmux open <url>        # open an http(s) address in a browser tab
tabmux update            # download and install latest release (prompts to restart if running)
tabmux update --restart  # update and restart tabmuxd + GUI automatically
tabmux update --check    # check for updates without installing
```

## Workspace folders and menus

Choose **+ Workspace** and pick a folder. The workspace starts with the folder’s name. New terminals start there even after you run `cd` or switch to a preview. Use the sidebar folder icon to set or change the folder without moving running shells. Workspaces without a folder keep inheriting the active tab’s directory.

Right-click a workspace to open a terminal or browser tab, choose its browser profile or folder, rename it, or close it. Right-click a tab to rename it, copy its directory, file path or web address, restart an exited shell, or close the tab.

## Agents that need you

Two small numbers on a workspace count its tabs: orange for those that wait for you, green for those that have finished. Point at the workspace to see which tabs, why and since when. Click a line to go there. In the open workspace, the same colours appear as a dot on the tab. With the sidebar hidden, the dot is on the button that brings it back.

A green mark goes away when you open its tab. An orange one stays until you have answered. The tab you are looking at has no mark.

This works by itself with Claude Code, Codex, Antigravity and Pi, as far as each of them reports what it does. Agents ask for this when they start, so restart those that were already running. Codex can report that it has finished while a question of its own is still open, which then shows as green. Any other program can take part by sending [OSC 7501](https://www.superlogical.com/rex/docs/build/program-status), for example at the end of a long build:

```bash
make; printf '\033]7501;state=done:app=make\033\\'
```

After updating from a version without these marks, fully quit and reopen tabmux once.

## On your phone

Click the phone at the top of the sidebar and switch on **Use tabmux from your other devices**. You need [Tailscale](https://tailscale.com) on the computer and on the phone, signed in to the same account. If something is missing on the computer, the panel says what to do.

1. Scan the code with the phone. It opens a web page, no app needed. "Add to Home screen" in the phone's browser makes it look like one.
2. Both show the same number. Choose **Allow** on the computer. You only do this once per phone and computer.

The page shows which agents need you, and all your workspaces. Open a terminal to read along, tap one of the offered numbers, use the row of keys, or write a message.

- **Changing tabs:** tap the name at the top for the other tabs and workspaces, or swipe the terminal to the side for the next workspace.
- **Designs, documents and images:** names of Markdown, HTML and image files in a terminal are underlined. Tap one to see it, and go on writing to the agent below it. It refreshes when the agent changes the file. **Laptop width** shows a page as it looks on a big screen. The name at the top lists the workspace's other files.
- **New tab** starts a terminal or an agent, with its first message if you like. Choose a workspace for it, or a folder on the computer that becomes a new one. The computer's screen stays where it is.
- **Several laptops:** switch it on on each of them. They then show up on the same page, as **Connect** and their name. Tap that and choose **Allow** on that laptop. After that the page lists what needs you on all of them, and **New tab** asks for the laptop first. One that sleeps is greyed out, the others go on.
- **⋯** at the top holds what you rarely need: new names for the tab and its workspace, and **Close tab**. That asks first, because whatever runs in the tab stops.
- **Width:** a terminal has the width of the screen you used last. Tap it on the phone to make it fit there. Click or type in it on the computer to get the full width back. That also happens by itself a few seconds after the phone goes away.
- **Lost connections:** agents carry on. The page connects again by itself, and a message is never typed twice.
- **Stay awake while agents work** keeps the computer from sleeping until 30 minutes after the last agent finished. On Linux that includes a closed lid, so switch it off before you pack the laptop. A Mac always sleeps when its lid is closed.
- **Who can open it:** only devices signed in to your own Tailscale account, and only those you allowed. Tailscale encrypts the connection. The phone's browser may still say "not secure", because it cannot know that.
- On a Mac, the firewall may ask whether `tabmuxd` may accept connections. Allow it.

After updating from a version without the phone page, close the window once and open tabmux again. **Restart** alone keeps the old background program running. The page on your phone changes to the new version by itself, once you are not in the middle of something.

## On your other laptops

Switch on **Use tabmux from your other devices** on each of them, as above. They then find each other.

1. Click **Connect** and the other laptop's name in the sidebar.
2. Both show the same number. Choose **Allow** on the other one. You only do this once, and it works in both directions.

- **Its workspaces** follow below yours, under its name. Click the name to fold them away. The shortcuts for workspaces go on across laptops.
- **Always clear where you type:** the laptop's name stands before its tabs.
- **New, renamed, closed:** point at the name and click **+** to open one of its folders as a workspace. Right-click a tab or workspace for the rest.
- **Same terminal, two screens:** it has the size of the screen you used last. Click or type on the other one to use it there.
- **Asleep or closed:** the laptop is greyed out and comes back by itself. Its agents pause while it sleeps.
- **Designs, documents and images:** `Ctrl+Click` (`Cmd+Click` on macOS) a Markdown, HTML or image file in its terminals, as in your own. The file stays there and you see it here.
- **Browser tabs** stay on their laptop. Links in its terminals open in your default browser.
- To end it, right-click the name and choose **Disconnect**.

Both laptops need a version with this feature. After updating, close the window once and open tabmux again.

## Browser tabs

Click the globe next to **+**, press `Ctrl+Shift+L` (`Cmd+L` on a Mac), click a web link in a terminal, or run `tabmux open http://localhost:3000`. A link that is already open shows its tab again without reloading it. The address bar takes addresses and Google searches. The arrow at the end of the toolbar opens the page in your default browser.

**Profiles.** Every workspace starts with the **Default** profile, so signing in once is enough for all of them. To use a second account, open the profile menu in the toolbar and choose **New Profile…**. Each profile has its own logins, including the Google account that “Sign in with Google” uses. Right-click a workspace and pick **Browser Profile** to choose the profile for its new tabs. Every profile has its own colour, which its tabs are tinted with. A dot in that colour marks the workspace in the sidebar. Right-click the globe to use another profile just once. Deleting a profile closes its tabs, and its logins are erased the next time tabmux starts.

**Restart and quit.** Browser tabs come back after both and load when you first look at them. Pages do not keep running through **Restart** like shells do. Sites that forget you when the browser closes ask you to sign in again.

**Where logins are stored.** On Linux they are in `~/.local/share/tabmux/browser`, in a folder only your user can open. On a Mac, the system keeps them in `~/Library/WebKit/dev.tabmux.terminal`. tabmux does not encrypt the cookies, so assume that any program running as you can read them, and so can anyone with a copy of your home folder. Leave these folders out of backups and synced folders you share. On Linux, sites embedded in other pages may keep cookies too, as in Chrome.

**Limits**
- Passkeys and security keys do not work in these pages. Use the arrow to open such sites in your default browser.
- Camera, microphone, location and notifications are always refused.
- There are no extensions, bookmarks, history or saved passwords.
- On a Mac, sites that ask for a name and password in a browser window of their own (HTTP authentication) do not work.
- An open page takes far more memory than a terminal, about 150 MB for a sign-in page. Close the tab to free it.
- After updating from a version without browser tabs, fully quit and reopen tabmux once.

## Restoring chats after a reboot

### One-time setup for new chats and switches

Run `tabmux hooks status` to see the target files. Run `tabmux hooks install` from a stable installation, or select just the harnesses you use with a command like `tabmux hooks install claude codex`. Use a packaged installation with a persistent `tabmuxd` path for hooks. A temporary AppImage mount cannot provide that path.

Open a new Tabmux terminal. Review and trust the Tabmux hook in Codex using `/hooks`. Approve the other harnesses’ integrations if prompted. You can then type `claude`, `codex`, `pi`, or `agy` as usual. After a Tabmux upgrade, fully quit and reopen once to load the updated daemon.

| Harness | Default integration file | What reports the active chat |
|---|---|---|
| Claude Code | `~/.claude/settings.json` | `SessionStart` |
| Codex | `~/.codex/hooks.json` | `SessionStart` |
| Pi | `~/.pi/agent/extensions/tabmux-session.ts` | `session_start` for persistent sessions |
| Antigravity CLI | `~/.gemini/config/hooks.json` | `SessionStart` and `PreInvocation` with a matching top-level conversation ID (CLI 1.5.22+) |

Codex setup also appends a marked function to your Bash or Zsh startup file. It adds `--no-daemon` for bare `codex`, `codex resume` and `codex fork` inside Tabmux so the hook runs under the correct terminal. Existing aliases and functions take precedence. With a different shell or an existing wrapper, use `codex --no-daemon` explicitly. Removing the integration takes effect in new shells.

The helper sends just the tab ID, tool name and conversation UUID over the local socket. Tabmux verifies that the helper belongs to the foreground agent, then saves the new ID immediately. **A switch only becomes visible when the harness reports it.** Codex can defer this until your first prompt in the selected chat. If you reboot before that, the previous chat can still be saved. `status` checks configuration files only, so it cannot tell whether a hook has been trusted or has fired.

### Fallbacks

Tabmux saves explicit session IDs and checks the foreground agent’s open session files or process metadata when saving. Two tabs in the same folder can resume different chats. If a chat ID is missing or another tab already restored that chat, the tab opens a shell with its scrollback and a notice. Older saves without IDs cannot identify the original chat. Legacy `continue_args` are ignored during restore.

Shared servers can hide the conversation ID from the terminal. To associate a chat manually, copy its UUID while the agent is running, right-click that terminal tab and choose **Save Chat ID from Clipboard**. This overrides process detection until the agent exits or a new hook event updates the ID. If hooks are unavailable, save the new ID when you switch chats. You can also start with an explicit ID, such as `codex resume <id>` or `agy --conversation <id>`.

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
| New line in an agent's prompt | `Shift+Enter` | `Shift+Enter` |
| Copy / Paste | `Ctrl+Shift+C` / `Ctrl+Shift+V` | `Cmd+C` / `Cmd+V` |
| Jump to the top or bottom | Arrows at the ends of the scroll bar | Arrows at the ends of the scroll bar |
| Preview Markdown, HTML or image path in output | `Ctrl+Click` | `Cmd+Click` |
| Address bar, or a new browser tab | `Ctrl+Shift+L` | `Cmd+L` |
| Font zoom, or page zoom in a browser tab | `Ctrl` + `+` / `-` / `0` | `Cmd` + `+` / `-` / `0` |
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
