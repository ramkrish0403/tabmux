# Browser tabs and login profiles

Status: approved 2026-12-22. Nothing here is built yet.

Labels used below: **[Decided]** was asked for or agreed by the project owner. **[Proposed]** is the
author's call, open to correction. **[Verified]** was seen working in a throwaway app on Linux
(Pop!_OS, COSMIC on Wayland, WebKitGTK 2.52.6, Tauri 2.13.0). **[From source]** comes from reading
Tauri/wry/cmux code and has not been run.

## What this is

Browser tabs that sit next to terminal tabs in the same tab bar, so a web page that belongs to a
project lives in that project's workspace.

Requirements:

- Browser tabs belong to a workspace, like terminal tabs. **[Decided]**
- Logins are shared between workspaces. Sign in once, use it everywhere. **[Decided]**
- Extra profiles hold separate sets of logins, for example two accounts on one site. **[Decided]**
- Linux and macOS are both supported. **[Decided]**

### Goals

- Signing in to normal sites works, including Google. **[Verified on Linux by the owner]**
- Browser tabs come back after a restart or quit, with logins kept.
- Workspaces that never open a page pay nothing: no extra processes, no extra memory.
- Nothing about terminals gets worse.

### Not goals for the first version

Bookmarks, browsing history, extensions, password managers, cookie import from other browsers, split
panes, an automation API for agents, private/incognito tabs.

Passkeys and video calls, on either platform. Linux's WebKit has neither **[Verified]**. On macOS, passkeys
need an Apple-granted permission in a signed app and current builds are unsigned; video calls would need
permission prompts. **[Proposed]**

### What would make this a failure

- Any browser action can stop a shell or an agent.
- Logins from one profile show up in another.
- A web page can reach tabmux commands or a terminal.
- An update of tabmux loses workspaces.

## Approaches considered

1. **The browser engine built into each OS, embedded in the tabmux window (picked).** WebKitGTK on
   Linux, WKWebView on macOS, through Tauri's multi-webview support. Small, and already a dependency.
   Costs: no passkeys or video calls, no extensions, WebKit-only site compatibility, and it
   needs Tauri's `unstable` feature.
2. **Bundle Chromium.** Best compatibility and extensions. cmux moved this way in 2.0: its Apple
   Silicon nightly is 277 MB, against 76 MB for the WebKit one. Too much weight and upkeep here.
3. **Drive the user's installed Chrome.** Every login works, but pages live in a separate window, not
   beside the terminals. This was the fallback if Google refused sign-in. It did not, so it is dropped.

The owner agreed to embedding if Google sign-in worked in the throwaway app. It did.

## How it behaves

```
┌───────────────┬──────────────────────────────────────────────────────────┐
│ tabmux        │ [zsh] [claude] [◍ Pull requests ×] [◍ Work Billing]  + ◍  │
│               ├──────────────────────────────────────────────────────────┤
│ 1 api         │ ←  →  ⟳  https://github.com/acme/api/pulls   Default ▾  ↗ │
│   Pull reque… ├──────────────────────────────────────────────────────────┤
│ 2 site [Work] │                                                          │
│   zsh         │                      the web page                        │
│               │                                                          │
└───────────────┴──────────────────────────────────────────────────────────┘
```

All of this section is **[Proposed]** unless marked. The look was approved from a clickable mockup:
<https://claude.ai/artifact/86z6TUS5gpwCtnRTa2pFB5> (private to the owner).

**Opening a page**

- A globe button sits next to `+`. Clicking it opens a browser tab with the address bar focused.
  Right-clicking it lists "New Browser Tab in <profile>" for each profile. `+` still opens a terminal.
  **[Decided]**
- Right-click a workspace: "New Browser Tab".
- `Ctrl+Shift+L` (`Cmd+L` on macOS): on a browser tab, focus the address bar. On any other tab, the same
  as clicking the globe button.
- The globe button, the workspace menu and the shortcut always use the workspace's profile, even when the
  current tab uses another one. **[Decided]**
- `tabmux open <http(s) URL>` from a shell opens it beside that tab. File paths keep working as now.
- Clicking an `http(s)` link in terminal output opens it in a browser tab beside that terminal.
  Today it opens the default browser.
- New tabs go right beside the tab they came from.
- A terminal link or `tabmux open` for an address already open in the same workspace and profile selects
  that tab instead of adding another. It matches either the address first requested or the one showing now,
  so `localhost:3000` still matches after redirecting to `/login`. It never reloads, so a half-filled form
  is safe. Links clicked inside a page always open a new tab.

**Address bar**

- `localhost`, loopback and private IP addresses without a scheme get `http://`; other hostnames get
  `https://`. Anything that is not an address becomes a Google search.
- `↗` opens the current page in the default browser. This is the way out for passkeys and video calls.

**Tab name.** Follows the page title until the user renames the tab; after that the name stays.

**Addresses** can be up to 64 KB. A tab keeps its last shorter address when a page sets a longer one.

**Links and popups inside a page**

- A link that asks for a new tab, or is clicked with `Ctrl` (`Cmd` on macOS) or the middle button, opens a
  browser tab beside the current one, in the same profile. The page it was on does not change.
- A script-opened window (the usual "Sign in with…" popup) opens as a small real window in the same
  profile and stays connected to the page that opened it. The title bar shows the site's address, so
  the user can see where they are typing a password. When the page closes itself, the window closes.

**Shortcuts.** Existing tabmux shortcuts keep working while a page has focus. Font zoom keys zoom the
page when a browser tab is active. All other keys go to the page.

**Downloads** go to the user's Downloads folder without overwriting existing files, with a short notice
in the toolbar. **Camera, microphone, location and notification requests** are refused.
**`mailto:` links** go to the OS. Other non-web links are ignored.

**Restart and quit.** Pages reload from their saved address, and only when their tab is first shown.
Shells keep running through a UI restart as now; pages do not. Sites that use session-only cookies
will ask for sign-in again after either. **[Verified]**

## Profiles

All **[Proposed]** except sharing and separation.

- One built-in profile, "Default", is used by every workspace. It cannot be renamed or deleted.
- More profiles can be created, renamed and deleted from the profile menu in the toolbar.
- Each workspace has a preferred profile (Default at first), set from "Browser Profile ▸" in the
  workspace's right-click menu. When it is not Default, the sidebar shows its colour as a dot beside the
  workspace name. **[Decided]**
  New browser tabs use, in order: a profile chosen explicitly, the profile of the browser tab they were
  opened from, the workspace's preferred profile, then Default.
- A tab's profile is fixed when it opens, because the engine binds storage at creation. Choosing another
  one in the toolbar menu reopens the same address in that profile, replacing the tab.
- Browser tabs show the icon of their site, or a globe without one. Icons are saved, so tabs that were not
  opened yet show them too.
- Colour is the only sign of a profile on tabs, so accounts are not mixed up by accident. Tabs outside Default
  are tinted. The toolbar button and the tab's tooltip tell which name a colour stands for. **[Decided]**
- Deleting a profile asks first, names how many tabs will close, then removes its logins. Workspaces that
  preferred it go back to Default, and their coloured dot disappears.
- If a saved tab names a profile that no longer exists, the tab shows a message and offers to reopen in
  another profile. It never falls back to Default silently.
- Browser tabs need macOS 14 or newer. Older versions cannot separate logins, and would mix them with
  tabmux's own interface without any error. There, browser actions say why they are unavailable and
  terminal links open in the default browser. The rest of tabmux is unaffected.

## How it is built

### Who owns what

- **`tabmuxd`** owns which browser tabs exist, their order, workspace, address, name and profile ID, and
  each workspace's preferred profile ID. It starts no process for them and treats profile IDs as opaque.
- **`src-tauri`** owns the live pages, popups, the profile list and login storage.
- **`src`** draws the tab, toolbar and an empty area, and reports that area's position to `src-tauri`.

Pages are native views drawn on top of the interface, so HTML menus or dialogs cannot overlap them.
Anything that must overlap a page has to be native. tabmux's menus already are; its messages are not (see
"Changes needed in existing code").

### Storage

- Profile list: `<data dir>/browser/profiles.json`, written atomically, separate from `session.json`.
  Each entry has a random ID, name and colour, and nothing tied to the browser engine. cmux users lost
  their profile lists in an engine change; this avoids the same trap.
- Linux logins: one folder per profile ID, `<data dir>/browser/profiles/<id>/`, passed as the webview's
  data directory. macOS logins: the same ID passed as Tauri's `profile_identifier`.
- Default has its own ID and storage. It never shares storage with tabmux's own interface.
- `<data dir>/browser` is readable only by the user. Cookies on Linux are stored as plain text, so any
  program the user runs, including agents in tabs, can read them. The README must say so.
- `session.json` will now hold page addresses, so it becomes readable only by the user as well.
- Linux removes a deleted profile's folder at the next start, before any page opens, because the engine
  can hold it open until exit. macOS does the same with `remove_profile`, which
  also refuses while the logins are in use.
- Two tabmux windows must not use one profile folder at the same time. The GUI takes a lock on
  `<data dir>/browser`; a second window shows a message in browser tabs instead of the page. The Restart
  button closes all pages and releases the lock before starting the new GUI.

### Saved sessions across versions

- A browser tab is a new tab kind in the existing tab list. An older tabmux cannot read a session file
  containing one and would start with a fresh workspace. The owner is the only user, so there is no special
  format for downgrades. Instead, the first start of a version with browser tabs copies the existing file to
  `session.json.before-browser-tabs`, once.
- Both the address first requested and the current one are saved.
- The daemon reports `supports_browser_tabs`, checked as `supports_workspace_folders` is today, because
  a daemon can outlive a UI update. This check is essential: an older daemon drops the connection when it
  gets a request it does not know, which closes the window. Without the flag, browser actions explain that a
  full quit is needed, and terminal links open in the default browser.

### Changes needed in existing code

- **Closing a window.** `on_window_event` in `src-tauri/src/lib.rs` fully quits tabmux when *any* window
  closes. It must act only on the main window, or closing a login popup would stop every shell.
- **Mac menu.** Tauri's default Mac menu has "Close Window" on `Cmd+W` and "Quit" on `Cmd+Q`. Today the
  interface handles those keys first. With a page focused they would reach the menu: `Cmd+W` would close the
  main window and fully quit. tabmux catches its own shortcuts before the menu sees them, so `Cmd+W` closes
  the tab and `Cmd+Q` does the normal full quit. In a sign-in popup, `Cmd+W` closes only the popup.
  tabmux also has its own menu without those two items, for keys that nothing else handles.
  **[From source]**
- **`unstable` Tauri feature.** Required for embedded pages. It changes how tabmux's own interface is
  hosted. Terminal sizing stayed correct through resizes and tab switches. **[Verified]** On macOS it also
  stops `Cmd` keys from reaching the interface, and the interface no longer gets the keyboard at launch.
  tabmux must hand both back, with or without browser tabs. **[From source]**
- **Folder picker.** `pick_workspace_folder` takes a `WebviewWindow`, which fails once a page is open.
  **[Verified]** Take a `Window` instead.
- **Messages.** `src/ui.ts` uses `window.alert` in four places. WebKit is likely to draw these inside the
  interface, hidden under a page, while the interface waits for an answer. **[From source]** Use native
  dialogs, which the existing dialog plugin provides.
- **Permissions.** `capabilities/default.json` grants access to every webview in the window. Grant it to
  the `main` webview only.
- **Shortcuts.** They are a listener inside the interface and do not fire while a page has focus. On Linux,
  catch them on the GTK window before the page sees them. **[Verified with simulated keys]** On macOS, use
  an event monitor. Both feed one shared list of shortcuts.

### Keeping pages contained

- Pages get no access to tabmux commands. A test page's attempt was refused. **[Verified]**
- Pages, including frames, cannot navigate to `tauri:`, `ipc:`, `asset:` or `file:` addresses.
- HTML preview tabs keep their stricter sandboxed iframe. Browser tabs do not replace them.

### Sign-in compatibility

- Popups must be created as related to their opener, or "Sign in with…" flows hang. **[Verified on Linux
  with a local page; cmux hit this on macOS]**
- Telling a new-tab link from a script-opened window: Tauri's callback does not say which it was. On
  Linux, handle link clicks in WebKit's new-window policy decision first. On macOS, wrap Tauri's function
  for new windows, because WebKit passes it the kind of click. **[From source; check on the Mac]**
- When a popup page closes itself on Linux, wry removes the page but not its window. Close the window too.
  On macOS wry does not react to the page closing itself at all, so that needs adding.
  **[From source; check on the Mac]**
- wry also leaves out `alert`, `confirm`, `prompt` and error pages on macOS, so tabmux adds them.
  **[From source; check on the Mac]**
- Browser identity: engine default on Linux; the current Safari identity on macOS, as cmux does.

## Checking it

- Automated: protocol round trips; saving and restoring browser tabs, including order; loading a new
  session file and state message with the previous format's reader, including a browser-only workspace;
  matching an already open address; profile choice order; missing profile; address bar
  rules; blocked address types; window-close handling for main and popup windows.
- By hand on Linux and macOS before release: Google sign-in, a "Sign in with…" popup including its
  closing, "Sign in with Google" using a different Google account in each of two profiles, shared and separate logins, restart and full quit, closing a popup while shells run, every
  shortcut with a page focused, terminal sizing after switching tabs, resizing and sidebar toggling.
- The macOS parts were written from source and only type-checked. The owner chose to build them first and
  fix what a real Mac shows. Go through the list above on a Mac before a release.
- Expected memory: about 140–175 MB for each of the two sign-in pages measured, plus about 25 MB per
  profile in use. **[Verified]**

## Signing on macOS

Browser tabs do not need a signed app, so signing is not part of this work. Staying unsigned means:

- `xattr -cr` is still needed after a manual install, as today. `tabmux update` already does it.
- Passkeys inside pages stay unavailable. They need a paid Apple Developer account, a signed app and a
  browser permission that Apple grants on request.
- macOS may ask for Keychain access the first time a site stores encryption keys, and could ask again after
  an update. WebKit's developers call this expected for apps without a real signature (WebKit bug 251321).
  Check how often it appears on the Mac.

## Documentation

Update `README.md` (feature, shortcuts, `tabmux open`, limits, login storage) and `AGENTS.md` (project
overview, plus new invariants: only the main window can quit the app, pages never get app access, profiles
never fall back silently, browser requests are sent only to daemons that report support).

## Left to the builder

Module layout, message names, how often address changes are saved, colours, icons and exact wording, the
macOS shortcut mechanism, and how downloads are announced.
