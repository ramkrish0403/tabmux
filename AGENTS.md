# AGENTS.md

Guidance for coding agents working in the `tabmux` repository.

## Project Overview

`tabmux` is a lightweight, cross-platform (Linux & macOS) terminal workspace multiplexer built with **Tauri v2**, **`xterm.js`**, and a standalone headless Rust PTY daemon (**`tabmuxd`**).

Core UI scope is intentionally minimal:
- Left vertical sidebar of renameable **workspaces** under the names of their computers (each showing its name and what is going on in it).
- Top horizontal bar of renameable **tabs** for the active workspace (terminal tabs, browser tabs + read-only Markdown/HTML/image preview tabs, no split panes).
- New workspaces use a native folder picker. Workspace and tab menus act on the item they were opened on, even when it is inactive.
- The rules for how things look are in `docs/superpowers/specs/2026-12-24-redesign-design.md`. `src/look.css` holds what the window and the phone have in common.

## Repository Layout

- `crates/tabmux-protocol/` — Shared Unix-socket wire protocol (4-byte big-endian length-prefixed JSON frames) and cross-platform socket/config/data path helpers. Pure Rust, zero UI/PTY dependencies.
- `crates/tabmuxd/` — Standalone headless PTY daemon (`portable-pty` + headless `vt100::Parser` + Linux/macOS foreground process & `cwd` inspection + atomic `session.json` persistence + coding-agent resume rules for `claude`, `codex`, `agy`, `pi`).
- `src-tauri/` — Thin Tauri v2 desktop shell, Unix-socket client (`daemon_client.rs`), native OS clipboard & external URL commands (`lib.rs`), Markdown/HTML/image path resolver + lazy loopback preview server (`preview.rs`), browser pages and profiles (`browser/`), and CLI subcommands (`open`, `update` in `main.rs` / `update.rs`). Intentionally excluded from the root Cargo workspace so `tabmux-protocol` and `tabmuxd` can build and test without GTK/WebKit2GTK headers.
- `crates/tabmuxd/src/laptops/` — The connection to `tabmuxd` on the user's other laptops, whose terminals the window can use too.
- `crates/tabmuxd/src/{server_command,service,background}.rs` — Running without a window: `tabmux server`, and the service of the system.
- `src/phone/` — The page for the user's phone, built separately (`npm run build:phone`) into `crates/tabmuxd/dist` and served by `tabmuxd` (`crates/tabmuxd/src/phone/`).
- `src/` — Lean TypeScript + CSS + `@xterm/xterm` frontend (no frontend framework; keep dependencies and RAM footprint minimal).
- `docs/superpowers/specs/` — Architecture & design specs.
- `scripts/` — `dev.sh` and `build-release.sh` helpers that compile and stage the `tabmuxd` sidecar before invoking Tauri.

## Build, Test & Verification Commands

```bash
# Rust workspace (protocol + tabmuxd unit & real-PTY integration tests)
cargo test

# Tauri crate unit tests & compile check (requires Linux GTK3/WebKit2GTK dev headers on Linux)
cargo test --manifest-path src-tauri/Cargo.toml

# Frontend unit tests, TypeScript check, and Vite production build
npm test
npm run build

# The phone's page. A release build of tabmuxd fails without it, a debug build shows a note instead
npm run build:phone
```

When running or bundling Tauri, `tabmuxd` must be staged at `src-tauri/binaries/tabmuxd-<target-triple>` (configured via `bundle.externalBin` in `src-tauri/tauri.conf.json`; gitignored). Use `./scripts/dev.sh` or `./scripts/build-release.sh`.

## Architectural Invariants

Preserve these behaviors when modifying the codebase:

1. **Three ways out of the window:**
   - **Closing it (`×`, `Ctrl+Shift+Q`, `Cmd+Q`, Quit in the menus) asks** (`leave` in `src/ui.ts`). Nothing else may close it without asking. With `tabmux server on` it does not ask, because everything goes on anyway.
   - **Keep running** exits only the window (`close_window`). **Stop everything** (`full_quit`) saves `session.json` atomically (workspaces, tabs, `cwd`, scrollback, detected `claude`/`codex`/`agy`/`pi` sessions), gracefully shuts down `tabmuxd` (`SIGHUP` → `SIGTERM` → `SIGKILL` so agents flush state to disk), and exits to 0 MB RAM.
   - An interface that does not react within 2 seconds cannot ask (`ask_to_close`). Then only the window closes, because that loses nothing.
   - **`Restart the window` in the app menu → Live UI Restart:** Relaunches the binary on disk (stripping Linux's ` (deleted)` suffix from `/proc/self/exe` so in-place package upgrades work) and exits only the GUI, leaving `tabmuxd` and all live shells/agents running.
   - **Daemon EOF closes GUI:** If `tabmuxd` closes the Unix socket (e.g., via `tabmux update --restart`), `DaemonClient` exits the old GUI cleanly so disconnected/duplicate windows do not linger.
2. **Alternate-screen TUI integrity (`crates/tabmuxd/src/pty.rs`):**
   - Keep `normal_history` strictly free of alternate-screen TUI frames (`\x1b[?1049h`..`\x1b[?1049l`).
   - When `vt100::Screen::alternate_screen()` is true on `snapshot_for_attach()`, emit `\x1b[?1049h` **before** `screen.state_formatted()` so exiting full-screen TUIs (`claude`, `htop`, `vim`) cleanly restores the normal screen.
3. **Fit before attach (`src/terminalManager.ts`):**
   - Always run `FitAddon.fit()` and sync PTY dimensions (`resizeTab`) **before** calling `attachTab()`, and force `SIGWINCH` on alt-screen resize in `pty.rs`, so wide TUIs never render into `xterm.js`'s default `80×24` grid.
   - Preserve `viewportY` / `baseY` scroll position across terminal reflows (`computePreservedScrollLine`).
   - Allow only one attach per terminal at a time. Scroll to the bottom after xterm finishes parsing the initial snapshot. Preserve manual scrolling on subsequent tab switches.
   - Agents that redraw their history make the browser report scrolling nobody did, which xterm.js takes for the user's. `BottomKeeper` in `src/terminalScroll.ts` tells them apart. Full-screen programs keep their own history, so the jump buttons type keys for them (`jumpKeys`).
   - Finding (`src/findBar.ts`) scrolls too. `search` tells the `BottomKeeper` that the user did it, or the view would follow what the agent writes.
   - xterm.js measures letters while it draws. In a hidden tab all are 0 wide, and it remembers that. So a tab that comes back is drawn again (`refresh`).
   - Programs such as Claude Code mark their links themselves (OSC 8), and `WebLinksAddon` never sees those. They need the terminal's own `linkHandler`, because the default one uses `confirm()` and `window.open()`, which do nothing here.
4. **Native OS clipboard (`src-tauri/src/lib.rs`, `src/terminalManager.ts`):**
   - Do not rely on browser `navigator.clipboard.readText()` as primary paste — WebKitGTK rejects it silently without permissions. Keep native `read_clipboard`/`write_clipboard` commands (`gtk::Clipboard` on Linux, `pbpaste`/`pbcopy` on macOS) paired with `ev.preventDefault()` and `term.paste(text)` for single bracketed paste.
   - Programs that use the mouse themselves, such as Claude Code, copy by themselves too, which reaches only the computer they run on. They also ask the terminal to (OSC 52), and `src/terminalClipboard.ts` does it on the computer the user sits at. It never answers what is on the clipboard, and ignores what is replayed.
5. **Cross-platform Linux & macOS parity:**
   - Guard OS-specific code cleanly with `#[cfg(target_os = "linux")]` / `#[cfg(target_os = "macos")]`.
   - On macOS, `libc::vnode_info_path::vip_path` is typed as `[[c_char; 32]; 32]`; always `.cast::<libc::c_char>()` before passing to `CStr::from_ptr`.
   - On macOS a program started through a link gets the link as its own path (`current_exe`), and macOS finds no app around it. Resolve it before looking for anything beside it (`find_daemon_binary`), and the window leaves the link first (`cli_install::leave_link`).
   - Maintain platform-adapted keyboard shortcuts (`Cmd` on macOS, `Ctrl+Shift` on Linux).
6. **Read-only preview tab isolation (`src-tauri/src/preview.rs`, `src/previewManager.ts`, `src/markdown.ts`):**
   - Preview tabs (`TabKind::Markdown`, `TabKind::Html`, `TabKind::Image`) spawn zero PTYs in `tabmuxd`, deduplicate per workspace, insert right beside the invoking tab, and persist across restarts/quits.
   - `PreviewHttpServer` must start lazily, bind strictly to `127.0.0.1:0`, gate every directory behind a random per-folder token, and reject any canonicalized path outside the registered root directory.
   - The code for finding, sharing and reading files is in `crates/tabmux-protocol/src/files.rs`, used by the window for own files and by `tabmuxd` for other devices. `src/pageFrame.ts` shows HTML pages in both interfaces. It loads a new version behind the old one, and `place.js`, which the servers add to each page, keeps the place.
   - HTML preview iframes must keep `sandbox="allow-scripts"` **without** `allow-same-origin` so previewed pages never gain access to Tauri IPC, and `renderMarkdown()` must escape all raw HTML and reject `javascript:`/`vbscript:`/`data:` link schemes.
   - Show images only through `<img>` (`src/images.ts`), where SVGs run no scripts. A text may load only images in its own folder (`imageAddress`).
   - Lists of files start with the last three that somebody opened, then the newest (`listed_files`). `tabmuxd` puts them in order and remembers what was opened. Ask the daemon for them only if it reports `supports_file_lists`.
   - Older versions drop the connection on a tab kind they do not know, which closes the GUI. Send `image` only to daemons that report `supports_images`, and mention images only to devices that said `images` in their `hello` (`Reader` in `crates/tabmuxd/src/phone/messages.rs`). A new kind of tab needs the same.

7. **Workspace folders and session restore (`crates/tabmuxd/src/manager.rs`):**
   - Persist the workspace folder separately from each tab's `cwd`. New terminals use an explicit directory override first, then the workspace folder. Unscoped workspaces retain active-tab inheritance.
   - Changing the folder leaves running shells untouched. Restore each tab in its saved directory. Check `supports_workspace_folders` before sending folder commands to a daemon retained across a live UI restart.
   - Keep harness integration opt-in and reversible (`tabmux hooks`). Preserve existing user settings and hook trust decisions. Verify the reporting helper’s ancestry against the foreground agent before persisting its UUID. Never forward raw hook payloads. Codex hooks need a tab-local process, since shared servers can inherit another terminal’s environment.
   - Restore each tab ID once. Keep distinct tabs even when names or directories match. Restore exact agent sessions once across all workspaces. Never fall back to the latest conversation. Preserve shells and scrollback for missing or repeated IDs. Keep manual chat IDs scoped to the foreground agent process.
   - Claude Code moves a chat to the background when `←` is pressed in an empty prompt. It goes on under a new ID, while the client in the tab keeps reporting the old one, marked with `parkedJobId`. The old chat's file names the new ID (`continued-in`). Follow that, and nothing else. Hooks of background chats run below the client too, but in terminals of their own, so they do not count for the tab.

8. **Browser tabs (`src-tauri/src/browser/`, `src/browserManager.ts`, `crates/tabmuxd/src/manager/browser.rs`):**
   - Pages are native child webviews of the main window and cover the interface. Hide them before showing anything else in their place. Whatever opens above the content goes through `Popup` (`src/popup.ts`) or asks for room itself (`BrowserManager.makeRoom`), one thing at a time. Call `popup.place()` when its size changes, or pages cover the rest. `tabmuxd` only stores each tab's address, title and profile ID.
   - Pages choose their own address and title and change them at any time. Keep the `MAX_BROWSER_URL_LEN` checks, because every state message carries all addresses and must fit in one frame. In `src/ui.ts`, redraw the lists through `drawLists`, which waits while a name is typed or an item is pressed.
   - Pages never get app access. `capabilities/default.json` lists the `main` webview only. Tauri and its plugins also inject scripts into every webview, which hijack links and make `confirm()` always say yes. `remove_injected_scripts` (`macos::prepare` on macOS) must run on every page and popup, and again when a plugin is added.
   - Only the main window may close the app (`quits_app`). Closing a sign-in popup must not stop `tabmuxd`.
   - A profile never silently falls back to another one. A tab whose profile is missing shows a message and opens no page. New tabs opened by the interface pass the workspace's profile explicitly.
   - Send browser requests only to daemons that report `supports_browser_tabs`. Older ones drop the connection on an unknown request, which closes the GUI.
   - `Browser::release` must run before `Restart` starts the new window, because just one process at a time may use the profile folders.
   - On macOS keep `titleBarStyle` at `Transparent`. With the others the content of the window begins under the title bar. The interface starts below it, but pages and menus are placed from the top, so pages cover their toolbar.
   - On macOS the interface is a child view too, and Tauri withholds `Cmd` keys from those. The event monitor in `shortcuts.rs` hands them over. Keys nobody uses go on to the menu bar, so `menu.rs` must never contain the standard "Close Window" or "Quit": the first stops every shell, the second leaves `tabmuxd` running.
   - Before WebKit gives a `Cmd` key to the menu bar, it asks the views around the page whether they use it (`doCommandBySelector:`). Tauri's view stays silent, which counts as a yes, and `Cmd+A/C/V/X/Z` do nothing in any text field. `pass_on_commands` in `browser/macos.rs` answers instead. Keep it quiet at other times, or unused keys beep, and for everything but `noop:`, or `Esc` leaves full screen.
   - On macOS `browser/macos.rs` adds what Tauri's web view lacks: dialogs, error pages, popups that close themselves, and telling links from scripts. Every call back from WebKit there must answer exactly once, or WebKit stops the app.
   - On Linux `accept_embedded_cookies` lets sites embedded in other pages stay signed in. Check this over HTTPS only: such cookies need `SameSite=None; Secure`. `httpbin.org` is no use for it, because it is on the public suffix list and no browser keeps its cookies.
   - Logins are encrypted (`docs/superpowers/specs/2026-12-29-encrypted-logins-design.md`). WebKit has the cookies in memory only: `cookies.rs` puts them back before a profile's first page loads, and `vault.rs` writes them down. No page may open before `Browser::prepare` has asked the keyring, and nothing may ask it on the main thread, because the system may be waiting for a password.
   - A key that is missing or refused never leads to pages that open signed out, or the next change would replace the saved logins. Only a computer without a keyring and without encrypted logins keeps them plain.
   - `keep_webkit_out` puts files where WebKit wants folders for its cookies (macOS) and its cache, which holds cookies too. WebKit then stores nothing there. macOS updates WebKit by itself, so when something about logins seems wrong, sign in to a test page and look for the cookie's value in all folders (`find … -type f | xargs grep`).
   - On macOS a profile's cookies go away with its last page, unless something holds the data store. The `Store` in `cookies/macos.rs` does.
   - When WebKit's network process crashes, all cookies are gone from memory and WebKit reports no changes any more. `mark()` in `cookies.rs` is a cookie that shows it. If it is missing, put the known cookies back and never save what is left. Nothing may be saved either before the saved cookies are in.
   - `cookies::finish` saves the last changes. It must run on the main thread before the window ends or another one takes over.
   - Tests must never reach the keyring of whoever runs them: use `Browser::with_keyring` or the stand-in in `keyring.rs`.
   - Site icons (`browser/icons.rs`) come from a script that runs apart from the page's own ones. Its answer is still the page's word: check that the content is an image and within `MAX_ICON_BYTES`, and show it only through `<img>`. Fetch icons the page may not read without any logins.
   - Pages open without the focus (`open_page`), or macOS puts tabmux in front of whatever the user works in. The interface gives them the keyboard itself.
   - A page that shows one message after another could lock the window on macOS. `messages.rs` decides when it may be stopped.
   - Pages have a use of their own for `Ctrl+Shift+F` and `Cmd+F`, so `page_shortcut` leaves it to them.
   - A focused page receives all keys. Add shortcuts to `src/shortcuts.ts` and `src-tauri/src/browser/shortcuts.rs`, and cover both in `src/shortcuts.cases.json`.

9. **Agent status (`crates/tabmuxd/src/status.rs`, `src/attention.ts`):**
   - Programs report what they do with OSC 7501. `tabmuxd` reads the reports from terminal output and answers the question whether it understands them. It answers straight from the thread that reads the output, because a program gives up as soon as the window answers its next question. That answer may never block, or the program and the thread wait for each other.
   - Reports are untrusted text. Keep the limits, and show messages only as text. `tabmuxd` never repeats anything from a report back to a program, and never saves one.
   - Programs that report nothing are noticed too: `notice_agents` looks every 2 seconds which agents run.
   - `tabmuxd` decides what is seen: finished and failed marks go when their tab is on screen, requests only when the program takes them back or ends. The interface just hides the mark of the tab on screen.
   - `src/agentState.ts` has the four states (needs, failed, done, work), their order, words and signs, for the window and the phone. Colour never stands alone: each has a shape too.
   - The card with details opens beside the sidebar, where pages would cover it. `BrowserManager.makeRoom` keeps it visible: on Linux pages leave a hole for it, both when they paint and for the mouse, and on macOS they step aside. Check this with a page on screen and look at the picture, because the mouse can reach a card that nobody sees.

10. **Phone page (`crates/tabmuxd/src/phone/`, `src/phone/`, `src/phonePanel.ts`):**
   - Off by default. Served only on this computer's Tailscale addresses, only to devices of the same Tailscale user, and of those only to the ones allowed here by comparing a number. Keep the `Host` and `Origin` checks (own addresses, and pages of the user's other laptops) and the strict content security policy. Never store a token, only its hash.
   - A program draws for one width, so a terminal has one size: that of the screen used last. `manager/phone.rs` decides it. Everyone must hear about a new size before the output drawn for it, tabs in the back included, and output is only ever replayed in the size it was printed for (`history.rs`, `SizeChange`).
   - While a phone has a terminal, `resizeTab` only tells `tabmuxd` the size of the window. Only real keys, clicks and pastes take the terminal back (`useTabHere`), never what xterm.js answers by itself.
   - A message has an ID and is typed once. After an unclear result the page says so. It must never send again on its own what may have arrived.
   - `tabmuxd` types one message at a time, and never holds the manager's lock while it waits for a phone or for Tailscale.
   - Send phone requests only to daemons that report `phone` in their state, and `agent` in `CreateTab` only to those with `supports_agent_tabs`.
   - New tabs from the phone (`phone/new_tab.rs`) go through the same memory of IDs as messages, so none opens twice. An agent gets its first message as an argument, through `TABMUX_MESSAGE`: typed later, it could answer a question the agent asks at its start, and as part of the command the shell would read it.
   - The menu at the top is about the tab, the one beside the keys about the agent (`agentActions.ts`). `←` moves a chat of Claude Code to the background, so it is a named action there and no key, unless the agent asks something.
   - Copying (`copyView.ts`) works in a still picture of the text, because what an agent writes would undo a selection. The page has no encrypted connection, so only `execCommand("copy")` works.
   - The keyboard and the answers of an agent take room from the terminal, which keeps its size meanwhile. `lift.ts` decides how far it moves up. `choices.ts` reads the answers from the screen, and a tap on one counts only after a moment, so nobody answers what has just appeared under the finger.
   - What is typed in the menu (`newTab.ts`, `rename.ts`) must survive news from the laptops, and the terminal must not change its size for the keyboard meanwhile (`drawMenu` and `settle` in `src/phone/app.ts`).
   - On the home screen the page stays open for days and has no reload button. After each new connection it compares its scripts and styles with those the laptop has now, and loads itself again (`pageUpdate.ts`). It waits while the user types or has something open (`isBusy` in `src/phone/app.ts`), so whatever a new page would lose or close has to be added there.
   - When a computer stays awake (`StayAwake`, `phone/awake.rs`) can be chosen on it, on the phone and on connected laptops. Each says so itself (`stays_awake`), and nothing is assumed before that. Send it only to those that did. `src/stayAwake.ts` has the words for all.
   - Closing a tab from the phone needs no answer, because the list tells when it is gone. After a lost connection the page must not ask again on its own: somebody may use the tab by then.
   - Several laptops share one page (`src/phone/laptops.ts`). The page connects to each one directly and has a token for each. A laptop never passes on anything but the names and addresses of the others. The page only asks to be allowed when the user taps **Connect**. Laptops may run different versions: ignore unknown requests, and add new fields as optional ones.
   - Tab IDs alone do not say where a tab is. Answers count only if they come from the laptop that was asked (`openOn` in `src/phone/app.ts`).
   - Claude Code scrolls wide tables and code with the mouse, which cuts them off on phones. `fit_to_every_screen` in `pty.rs` makes it fit them to the screen instead, unless the user set that variable.
   - Files (`phone/files.rs`) are served at `/file/<token>/`. A token belongs to one file, opens only the folder it is in, and is given only to allowed devices through their connection. Forgetting a device ends all of them. Requests for files may wait for a dead network drive, so they never hold up the rest of a connection. Keep `sandbox` in the `Content-Security-Policy` of that path, and never let a previewed page read other files as text.
   - Whoever shows a file asks for its version of a file every 2 seconds. Nothing is watched, so nothing has to be cleaned up.
   - What a phone shows or opens never changes what is selected here. Agent results count as seen only while the window has the focus or a phone shows the tab.

11. **Other laptops (`crates/tabmuxd/src/laptops/`, `crates/tabmuxd/src/manager/laptops.rs`, `src/laptopPanel.ts`):**
   - `tabmuxd` connects to `/laptop` on the other laptop's phone server. That path refuses everything with an `Origin`, because browsers always send one. Never accept a laptop's token on `/ws` or a phone's on `/laptop`.
   - One permission counts for both directions, and so does forgetting. A laptop keeps the token for another one in `phone.json` (readable by the user only), and stores hashes for those it lets in.
   - Everything there has the ID `laptop/id` (`far_id`). `Errand::from` in `requests.rs` decides what goes there. Requests that wait for an answer must not hold up typing (`Errand::Slow`), and are never sent again after a lost connection. What is typed while a laptop is away is dropped, not kept. Only a terminal that still loads keeps it, for 5 seconds.
   - Terminals there arrive as events: `TabPicture` starts one over, `TabOutput` follows. Everybody hears about a size before the output drawn for it.
   - The screen used last decides the size: selecting, clicking and typing count, a new window size alone does not. Only that screen answers programs' questions (`src/terminalAnswers.ts`), and nobody answers what is replayed. A new kind of question that xterm.js learns to answer has to be added there.
   - Files there are fetched by the loopback server for previews (`src-tauri/src/preview/server.rs`). The window never loads from another laptop directly. Ask for files only if the laptop reports `shows_files`.
   - The selection is kept here (`manager/laptops.rs`) and never changes the other laptop's. While something there is selected, no own tab is on the screen, so results in own tabs stay unseen.
   - Send requests about laptops only to daemons that report `laptops` in their state. Laptops may run different versions: ignore what is unknown and make new fields optional.
   - `tests/laptops.rs` runs two real daemons, at `127.0.0.1` and `::1`, because macOS has no other loopback addresses.

12. **Without a window (`docs/superpowers/specs/2026-12-24-server-design.md`):**
   - The file of the service is the only place that says whether it is on (`service::is_on`). Never keep a second one.
   - The service runs `tabmuxd serve`, a window starts plain `tabmuxd`. If the service is on, plain `tabmuxd` lets the system start it instead and ends.
   - Tests must never reach the real systemd, launchd or Tailscale of whoever runs them. `find_the_socket` finds the user's own folder even with an empty environment, so `tests/server_mode.rs` puts stand-ins first in the `PATH` and always sets `TABMUX_SOCKET`.
   - `tabmux server restart` may be typed in a terminal that ends with it. The part that waits and starts again is a process of its own.
   - On `SIGTERM` `tabmuxd` saves everything and ends programs gently. The service gives it a minute for that.
   - Servers use the same package as laptops. `background::is_server` tells them apart by whether there is a desktop. In `tests/laptops.rs` a stand-in for `systemctl` answers that.
   - `tabmux` must say what to do where no window can open (`run` in `src-tauri/src/lib.rs`), and every subcommand must work there.
   - Never add a second `.deb` or `.rpm` to a release: `tabmux update` takes the first one.

13. **Moving and pinning tabs (`crates/tabmuxd/src/manager/arrange.rs`, `src/tabDrag.ts`, `src/pins.ts`):**
   - A pin is a number in the tab (`pinned`), kept by the computer that has the tab. No computer knows all pins, so whoever moves one works out its number (`pinAt`). Never keep a list of pins anywhere else.
   - Tabs move only within their computer. The view goes along with the tab it shows, also with one on another laptop (`follow_moved_tab`).
   - Send `pin` and `move` only to those that report `supports_arranging_tabs` or `arranges_tabs` (`canArrange` in `src/state.ts`).
   - Nothing may redraw the lists while a tab is dragged, and until `tabmuxd` has answered (`TabDrag.isBusy`), or the tab jumps back for a moment.
   - What follows the mouse stays inside the sidebar while the mouse is there, because web pages cover the rest.
   - WebKit does not look again at `:has()` with `:empty` when children come and go. Code shows and hides such things.
   - The colour of a profile is a short line at the left of a tab. Never put it along the top or the bottom, where it looks like the mark of the selected tab.
   - On the phone the list of workspaces to move to appears under the finger that opened it, so taps count only after a moment.

## Release & Versioning Checklist

When cutting a release (`vX.Y.Z`), keep the version synchronized across all manifests and lockfiles before tagging:
- `Cargo.toml` (`[workspace.package]`) and `Cargo.lock`
- `package.json` and `package-lock.json`
- `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, and `src-tauri/tauri.conf.json`

Pushing a `v*` tag triggers `.github/workflows/release.yml` to build and attach Linux (`.deb`, `.rpm`, `.AppImage`) and macOS (`aarch64` `.dmg`, no Intel) installers to the GitHub Release.
