# tabmux

Lightweight, cross-platform (**Linux & macOS**) terminal workspace multiplexer built with **Tauri v2**, **`xterm.js`**, and a tiny Rust PTY daemon (**`tabmuxd`**).

## Features
- **Workspaces in a list on the left**, each with its name and what is going on in it: an agent that waits for you, or the tab you used last.
- **Tabs along the top** for the workspace on screen. **+** starts an agent, a terminal or a web page in the workspace's folder.
- **Pinned tabs** at the top of the list, from any workspace on any of your laptops, one click away.
- **Go to…** (`Ctrl+Shift+P`, `Cmd+P` on a Mac) finds any tab, file or command by its name, on all your laptops.
- **Find text in a terminal** with `Ctrl+Shift+F`, or `Cmd+F` on a Mac. The newest match comes first, and `Enter` goes further up.
- **Read-only preview tabs for Markdown, HTML & images:** `Ctrl+Click` (Linux) / `Cmd+Click` (macOS) any `.md`/`.markdown`/`.mdx`/`.html`/`.htm` or image (`.png`/`.jpg`/`.jpeg`/`.gif`/`.webp`/`.avif`/`.svg`/`.bmp`) path in terminal output — absolute (`/...`, `~/...`, `file:///...`) or relative (resolved against the tab's `cwd`, ancestor/`.git` root, or `$HOME`) — or run `tabmux open <path>` from the shell to open it rendered right beside your terminal tab with auto-refresh and a switch between the page and its source. **Files** at the end of the tab bar lists the workspace's files: the last three you opened, then the newest. Images fit the window, and a click shows them in actual size. Markdown shows the images that are in its folder. HTML previews run in a sandboxed iframe backed by an on-demand loopback-only static server so sibling CSS/JS/image assets load with no manual dev server.
- **Browser tabs** beside your terminals. Each one stays in its workspace, while logins are shared by every workspace. Add profiles to stay signed in to several accounts at once. Needs macOS 14 or newer on a Mac. [More below](#browser-tabs).
- **Low RAM architecture:**
  - **Restart the window (⋯ at the bottom of the list):** Restarts the GUI window while `tabmuxd` (from about 5 MB RAM, growing with the history of your tabs) keeps every shell and running process alive, reattaching immediately with clean `vt100` screen replay + `SIGWINCH` repaint.
  - **Closing the window (`×` or `Ctrl+Shift+Q` / `Cmd+Q`)** asks first. **Keep running** closes only the window, and your phone can still reach everything.
  - **Stop everything:** Atomically snapshots workspaces, tabs, working directories, scrollback contents, and active coding-agent sessions, then shuts down `tabmuxd` cleanly (**0 MB RAM**).
- **Marks for agents that need you.** Each workspace shows how many of its agents wait for you, failed or have finished. [More below](#agents-that-need-you).
- **Your terminals on your phone**, in its browser, over Tailscale. Answer an agent from anywhere. [More below](#on-your-phone).
- **Without a window**, on a server or in the background of a laptop. Your phone and your laptops use its terminals. [More below](#on-a-server).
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
3. Commands such as `tabmux open`, `tabmux hooks` and `tabmux update` work in the terminals of tabmux right away. To use them in other terminals too, choose **tabmux → Install 'tabmux' Command in PATH…** from the menu bar to link `/usr/local/bin/tabmux`.

Intel Macs are not supported.

## CLI Commands
```bash
tabmux hooks status      # inspect integration files without changing them
tabmux hooks install     # set up all four agents, or specify names such as codex pi
tabmux hooks remove      # remove Tabmux integrations for all or selected agents
tabmux open <path>       # open a Markdown, HTML or image file as a preview tab
tabmux open <url>        # open an http(s) address in a browser tab
tabmux server on         # run without the window and start with the computer, see "On a server"
tabmux update            # download and install latest release (prompts to restart if running)
tabmux update --restart  # update and restart tabmuxd + GUI automatically
tabmux update --check    # check for updates without installing
```

## Workspace folders and menus

Click **+** next to the name of your computer and pick a folder. The workspace starts with the folder’s name. New terminals start there even after you run `cd` or switch to a preview. Workspaces without a folder keep inheriting the active tab’s directory.

**⋯** on a workspace, or a right-click, opens its menu: a new tab, another name, its folder, its browser profile, and closing it. A new folder does not move running shells. Right-click a tab to rename it, copy its folder, file path or web address, start an exited shell again, or close it. Closing asks first if an agent is in the middle of something.

## Moving and pinning tabs

- **Another order:** drag a tab along the bar.
- **Another workspace:** drag it onto a workspace in the list, or right-click it and choose **Move to…**. Whatever runs in it goes on, in the folder it is in. A workspace whose last tab leaves is closed. Tabs stay on their computer.
- **Pinned tabs:** drag a tab to the top of the list, or right-click it and choose **Pin**. It stays in its workspace, and one click takes you there. Drag pinned tabs to change their order. All your laptops and your phone show the same ones.

`Esc` ends dragging and leaves everything as it was. Rest the mouse on a tab to see its whole name.

## Agents that need you

Each state has a shape and a colour of its own, the same everywhere: an orange dot waits for you, a red ! failed, a green tick has finished, and a turning ring is at work. Small numbers on a workspace count its tabs in the first three. Point at the workspace to see all its tabs, what they say and since when. Click a line to go there. The line at the top of the list counts what waits for you on all your laptops. Click it for the next one. With the list hidden, the number is on the button that brings it back.

A tick or a ! goes away when you open its tab. A dot stays until you have answered. The tab you are looking at has no mark.

This works by itself with Claude Code, Codex, Antigravity and Pi, as far as each of them reports what it does. Agents ask for this when they start, so restart those that were already running. Codex can report that it has finished while a question of its own is still open, which then shows as a tick. Any other program can take part by sending [OSC 7501](https://www.superlogical.com/rex/docs/build/program-status), for example at the end of a long build:

```bash
make; printf '\033]7501;state=done:app=make\033\\'
```

After updating from a version without these marks, fully quit and reopen tabmux once.

## On your phone

Click **Devices** at the bottom of the list and switch it on. You need [Tailscale](https://tailscale.com) on the computer and on the phone, signed in to the same account. If something is missing on the computer, the panel says what to do.

1. Choose **Add a phone** and scan the code with it. It opens a web page, no app needed. "Add to Home screen" in the phone's browser makes it look like one.
2. Both show the same number. Choose **Allow** on the computer. You only do this once per phone and computer.

The page shows which agents need you, and all your workspaces. Open a terminal to read along, tap one of the answers an agent offers, use the row of keys, or write a message.

- **Changing tabs:** tap the name at the top for your pinned tabs and all others, or swipe the terminal to the side for the next workspace.
- **⋯ beside the keys** is about the agent: focus view, every step, its commands, the model, a shorter chat, and the keys that have no room in the row.
- **Designs, documents and images:** names of Markdown, HTML and image files in a terminal are underlined. Tap one to see it, and go on writing to the agent below it. It refreshes when the agent changes the file. **Laptop width** shows a page as it looks on a big screen. The name at the top lists the workspace's other files under **Files**: the last three you opened, then the newest.
- **New tab** starts a terminal or an agent, with its first message if you like. Choose a workspace for it, or a folder on the computer that becomes a new one. The computer's screen stays where it is.
- **Several laptops:** switch it on on each of them. They then show up on the same page, as **Connect** and their name. Tap that and choose **Allow** on that laptop. After that the page lists what needs you on all of them, and **New tab** asks for the laptop first. One that sleeps is greyed out, the others go on.
- **⋯ at the top** is about the tab: **Pin**, **Move to…**, new names for it and its workspace, and **Close tab**. That asks first, because whatever runs in the tab stops.
- **Copying text:** hold a word in the terminal, or choose **Copy text** in the menu at the top. Then select as on any page. Long links are copied in one piece.
- **Width:** a terminal has the width of the screen you used last. Tap it on the phone to make it fit there. Click or type in it on the computer to get the full width back. That also happens by itself a few seconds after the phone goes away.
- **Lost connections:** agents carry on. The page connects again by itself, and a message is never typed twice.
- **Stay awake**, in the **Devices** panel, has three choices for each connected computer. The phone has the same beside the name of each laptop.
  - **Off:** it sleeps as usual.
  - **While agents work:** until 30 minutes after the last agent finished. On Linux that includes a closed lid, so switch it off before you pack the laptop.
  - **Always:** it never sleeps while the lid is open. The screen still turns off. Plug it in, or the battery runs empty.

  A Mac always sleeps when its lid is closed. A laptop that already sleeps cannot be woken up from another device.
- **Who can open it:** only devices signed in to your own Tailscale account, and only those you allowed. Tailscale encrypts the connection. The phone's browser may still say "not secure", because it cannot know that.
- On a Mac, the firewall may ask whether `tabmuxd` may accept connections. Allow it.

After updating from a version without the phone page, close the window once with **Stop everything** and open tabmux again. **Restart the window** alone keeps the old background program running. The page on your phone changes to the new version by itself, once you are not in the middle of something.

## On your other laptops

Switch on **Devices** on each of them, as above. They then find each other.

1. Click **Connect** and the other laptop's name in the list.
2. Both show the same number. Choose **Allow** on the other one. You only do this once, and it works in both directions.

- **Its workspaces** follow below yours, under its name. Click the name to fold them away. The shortcuts for workspaces go on across laptops.
- **Always clear where you type:** the laptop's name stands beside its tabs.
- **New, renamed, closed:** click **+** next to the name to open one of its folders as a workspace. The menus of tabs and workspaces work there too, and so does dragging tabs.
- **Same terminal, two screens:** it has the size of the screen you used last. Click or type on the other one to use it there.
- **Asleep or closed:** the laptop is greyed out and comes back by itself. Its agents pause while it sleeps. To close only the window there, choose **Keep running**.
- **Designs, documents and images:** `Ctrl+Click` (`Cmd+Click` on macOS) a Markdown, HTML or image file in its terminals, as in your own. The file stays there and you see it here.
- **Browser tabs** stay on their laptop. Links in its terminals open in your default browser.
- To end it, right-click the name and choose **Disconnect**.

Both laptops need a version with this feature. After updating, close the window once with **Stop everything** and open tabmux again.

## On a server

Your chats go on there while every laptop sleeps, and your phone and your laptops use them as if they ran on one of yours.

1. Install tabmux on it, with the same `.deb` or `.rpm` as [above](#install-prebuilt-binaries), and the agents you use. It needs no screen, but an Intel or AMD processor and a system as new as Ubuntu 24.04.
2. Install [Tailscale](https://tailscale.com) and sign in with `sudo tailscale up`, to the same account as on your phone. Do not give the server a tag: it would no longer count as yours.
3. Run `tabmux server on`. It shows an address. Open that on your phone, compare the number, and type `y`.

| Command | |
|---|---|
| `tabmux server` | Whether it runs, its address, and who may use it |
| `tabmux server allow` | Let another phone or laptop in |
| `tabmux server remove <name>` | Take that back, for example for a lost phone |
| `tabmux server restart` | Start again, for example after an update |
| `tabmux server off` | No longer start with the computer |

- **A laptop** shows the server in its list by itself. Click **Connect** there, and answer with `tabmux server allow` on the server.
- **It starts with the computer**, also while nobody is signed in. On Linux systemd does that, as a service of your user. If your system does not let you switch that on yourself, the command says what to run once. On a Mac it starts when you sign in.
- **Signing in to the agents** works as usual: start one in a tab and follow what it says. The link opens on your phone.
- **After a restart** your tabs are back, and known chats go on where they were.
- **An ended shell** can be started again from the phone.
- **Update** with `tabmux update --restart`.
- **With a screen**, open tabmux there as on a laptop. The window shows what already runs, and closing it stops nothing.
- **Web pages** need a window, so browser tabs stay on your laptops.

**On a laptop** the same commands work beside the window. Open and close the window as you like: it always shows the same terminals, and closing it neither stops anything nor asks.

## Browser tabs

Choose **Web page** under **+**, press `Ctrl+Shift+L` (`Cmd+L` on a Mac), click a web link in a terminal, or run `tabmux open http://localhost:3000`. A link that is already open shows its tab again without reloading it. The address bar takes addresses and Google searches. The arrow at the end of the toolbar opens the page in your default browser.

**Profiles.** Every workspace starts with the **Default** profile, so signing in once is enough for all of them. To use a second account, open the profile menu in the toolbar and choose **New Profile…**. Each profile has its own logins, including the Google account that “Sign in with Google” uses. Pick **Browser profile** in a workspace's menu to choose the profile for its new tabs. Every profile has its own colour, shown as a short line at the left of its tabs. **+** also offers a web page in another profile, just for once. Deleting a profile closes its tabs, and its logins are erased the next time tabmux starts.

**Restart and quit.** Browser tabs come back after both and load when you first look at them. Pages do not keep running through a restart of the window like shells do. Sites that forget you when the browser closes ask you to sign in again.

**Where logins are stored.** Cookies, which hold most logins, are encrypted on disk, as in Chrome. The key is in your keyring (GNOME Keyring or KWallet), or in Keychain on a Mac. If the keyring is locked, your system asks for its password when the first page opens. Without a keyring, cookies are not encrypted, and the profile menu says so. The first start after updating from v0.1.22 or older encrypts the logins you have. On a Mac you sign in once more instead.

Encryption helps when somebody gets a copy of your files. Programs running as you can still ask for the key, and what sites keep outside cookies stays readable. So leave these folders out of backups and synced folders you share: `~/.local/share/tabmux/browser` on Linux, `~/Library/WebKit/dev.tabmux.terminal` on a Mac. On Linux, sites embedded in other pages may keep cookies too, as in Chrome.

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

Shared servers can hide the conversation ID from the terminal. To associate a chat manually, copy its UUID while the agent is running, right-click that terminal tab and choose **Save chat ID from clipboard**. This overrides process detection until the agent exits or a new hook event updates the ID. If hooks are unavailable, save the new ID when you switch chats. You can also start with an explicit ID, such as `codex resume <id>` or `agy --conversation <id>`.

## Shortcuts

| Action | Linux | macOS |
|---|---|---|
| Go to a tab, file or command | `Ctrl+Shift+P` | `Cmd+P` |
| New workspace | `Ctrl+Shift+N` | `Cmd+Shift+N` |
| Rename workspace | Double-click or `Ctrl+Shift+R` | Double-click or `Cmd+R` |
| Jump to workspace 1–9 | `Alt+1` … `Alt+9` | `Option+1` … `Option+9` |
| Prev / Next workspace | `Ctrl+Shift+Up/Down` | `Ctrl+Shift+Up/Down` |
| Show or hide the list | `Ctrl+Shift+B` | `Cmd+B` |
| New terminal | `Ctrl+Shift+T` | `Cmd+T` |
| Rename tab | Double-click or `Ctrl+Shift+E` | Double-click or `Cmd+E` |
| Close tab | `Ctrl+Shift+W` | `Cmd+W` |
| Prev / Next tab | `Ctrl+Shift+Tab` / `Ctrl+Tab` | `Ctrl+Shift+Tab` / `Ctrl+Tab` |
| New line in an agent's prompt | `Shift+Enter` | `Shift+Enter` |
| Copy / Paste | `Ctrl+Shift+C` / `Ctrl+Shift+V` | `Cmd+C` / `Cmd+V` |
| Select text where a program uses the mouse itself | `Shift` and drag | `Option` and drag |
| Jump to the top or the latest line | Buttons at the bottom right, once you scroll | Buttons at the bottom right, once you scroll |
| Preview Markdown, HTML or image path in output | `Ctrl+Click` | `Cmd+Click` |
| Find text in a terminal | `Ctrl+Shift+F` | `Cmd+F` |
| Address bar, or a new browser tab | `Ctrl+Shift+L` | `Cmd+L` |
| Font zoom, or page zoom in a browser tab | `Ctrl` + `+` / `-` / `0` | `Cmd` + `+` / `-` / `0` |
| **Restart the window (shells go on)** | **⋯** at the bottom of the list | **⋯** at the bottom of the list |
| **Close (asks whether everything goes on)** | Close window (`×`) or `Ctrl+Shift+Q` | Close window (`×`) or `Cmd+Q` |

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
