# Browser Tabs Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Web pages open as tabs beside terminals, per workspace, with logins shared through profiles, on Linux and macOS.

**Architecture:** `tabmuxd` stores browser tabs as ordinary tabs with no PTY (address, profile ID, name). `src-tauri` owns the live pages as native child webviews of the main window, plus popups, profiles and login storage. `src` draws the tab and toolbar and reports where the page area is.

**Tech Stack:** Rust, Tauri 2.13 (`unstable` feature), wry 0.58, WebKitGTK 4.1 / WKWebView, TypeScript, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-22-browser-tabs-design.md`

## Global Constraints

- Linux and macOS both build at every commit: guard with `#[cfg(target_os = "linux")]` / `#[cfg(target_os = "macos")]`.
- Browser tabs need macOS 14 or newer, and stay off on macOS until Task 9 passes.
- Never send a new request type to a daemon whose state lacks `supports_browser_tabs`: an older daemon drops the connection, which closes the GUI.
- Only the window labelled `main` may quit the app.
- Pages get no app access: the capability lists `"webviews": ["main"]` and no `windows`.
- Never fall back to another profile silently.
- Nothing browser-related starts until a page is first shown.
- No new npm dependencies. New Rust dependencies only for native calls: `webkit2gtk = "3.1"` on Linux; `objc2`, `objc2-app-kit`, `objc2-web-kit` on macOS if Task 9 needs them.
- Development runs must set `TABMUX_SOCKET`, `TABMUX_DATA_DIR` and `TABMUX_CONFIG_DIR` to scratch paths, so the owner's live tabmux is never touched.
- Refused by pages: camera, microphone, location, notifications.

## Review Focus

1. Closing a login popup with its own × while shells run: only the popup closes. (Task 4)
2. `Cmd+W` / `Cmd+Q` on macOS with a page focused: closes the tab / does a normal full quit, never the default menu's action. (Task 9)
3. A page that rewrites its title or address many times a second: the daemon gets at most one update per 500 ms per tab, and the last value wins. (Task 5)
4. Empty, multi-line or very long page titles: one line, at most 200 characters, and the site's host when empty. (Task 2)
5. Clicking a terminal link after updating tabmux but before fully quitting: the link opens in the default browser and the window stays open. (Task 7)

## File Structure

| File | Responsibility |
|---|---|
| `crates/tabmux-protocol/src/lib.rs` | New tab kind, fields, requests, support flag |
| `crates/tabmuxd/src/manager/browser.rs` (new) | Browser tab rules: open, reuse, update, profile choice |
| `crates/tabmuxd/src/persistence.rs` | New fields, private file mode, one-time backup |
| `src-tauri/src/browser/mod.rs` (new) | Commands, availability, folder lock |
| `src-tauri/src/browser/profiles.rs` (new) | Profile list and storage folders |
| `src-tauri/src/browser/policy.rs` (new) | Pure rules: allowed addresses, download names, identity, macOS version |
| `src-tauri/src/browser/pages.rs` (new) | Live pages and popups |
| `src-tauri/src/browser/shortcuts.rs` (new) | Native shortcut capture |
| `src/shortcuts.ts` (new) | One shared list of shortcuts |
| `src/address.ts` (new) | Address bar rules |
| `src/browserManager.ts` (new) | Toolbar, page area, notices |

Order: Tasks 1–8 deliver Linux. Task 9 turns on macOS. Task 9 Step 1 needs the owner's Mac and can run at any time in parallel. Do not publish a macOS release between Task 4 and Task 9: Task 4 already changes how the window is hosted there.

---

### Task 1: Protocol types

**Files:** Modify and test `crates/tabmux-protocol/src/lib.rs`; add the new fields as `None`/`false` wherever `TabDto`, `WorkspaceDto` or `StateSnapshot` is built in `crates/tabmuxd/src/manager.rs`.

**Interfaces — Produces:**

```rust
pub const DEFAULT_BROWSER_PROFILE_ID: &str = "6f0c1f5e-3f0b-4b8e-9d57-1f2a7c9e4d10";
pub enum TabKind { Terminal, Markdown, Html, Browser }
pub struct BrowserTab { pub requested_url: String, pub url: String, pub profile_id: String, #[serde(default)] pub renamed: bool }
// TabDto:        pub browser: Option<BrowserTab>          (default, skipped when None)
// WorkspaceDto:  pub browser_profile_id: Option<String>   (default, skipped when None)
// StateSnapshot: pub supports_browser_tabs: bool          (default)
// ClientRequest:
OpenBrowserTab { workspace_id: Option<String>, source_tab_id: Option<String>, url: String, profile_id: Option<String>, reuse: bool }
UpdateBrowserTab { tab_id: String, url: Option<String>, title: Option<String> }
SetWorkspaceBrowserProfile { workspace_id: String, profile_id: Option<String> }
```

`OpenBrowserTab` answers `TabCreated`; the other two answer `Ok`.

- [ ] **Step 1: Write failing tests**
  - `browser_requests_roundtrip`: each new request survives `write_frame`/`read_frame`; `OpenBrowserTab` serializes with `"type":"open_browser_tab"`.
  - `old_state_without_browser_fields_still_parses`: a literal v0.1.12 state JSON parses with `supports_browser_tabs == false`, `browser == None`, `browser_profile_id == None`.
- [ ] **Step 2:** `cargo test -p tabmux-protocol` → fails to compile.
- [ ] **Step 3:** Add the types above and fix the constructors.
- [ ] **Step 4:** `cargo test` → all pass.
- [ ] **Step 5:** Commit `feat: add browser tab protocol types`.

### Task 2: Browser tabs in the daemon

**Files:** Create `crates/tabmuxd/src/manager/browser.rs` (declared `mod browser;` in `manager.rs`, so it can reach private fields); modify `manager.rs`, `persistence.rs`, `server.rs:152-330`; test `crates/tabmuxd/tests/browser_tabs.rs`.

**Interfaces**
- Consumes: Task 1 types.
- Produces:

```rust
impl SessionManager {
    pub fn open_browser_tab(&mut self, workspace_id: Option<String>, source_tab_id: Option<String>, url: String, profile_id: Option<String>, reuse: bool) -> Result<(String, TabDto), String>;
    pub fn update_browser_tab(&mut self, tab_id: &str, url: Option<String>, title: Option<String>) -> Result<(), String>;
    pub fn set_workspace_browser_profile(&mut self, workspace_id: &str, profile_id: Option<String>) -> Result<(), String>;
    fn resolve_workspace_index(&self, workspace_id: Option<&str>, source_tab_id: Option<&str>) -> Result<usize, String>; // moved out of open_preview_tab, used by both
}
pub fn backup_before_browser_tabs(data_dir: &Path) -> std::io::Result<()>; // persistence.rs
```

`PersistedTab` gains `browser: Option<BrowserTab>`; `PersistedWorkspace` gains `browser_profile_id: Option<String>`.

- [ ] **Step 1: Write failing tests**
  - `opens_beside_source_without_a_pty`: inserted right after the source tab and selected; `kind == Browser`; `attach_tab` returns `Err`.
  - `profile_choice_order`: explicit beats source browser tab, which beats the workspace's preferred profile, which beats `DEFAULT_BROWSER_PROFILE_ID`; a terminal source falls through to the workspace.
  - `reuse_matches_requested_or_current_address`: open `http://localhost:3000/`, update its address to `http://localhost:3000/login`; `reuse: true` with either address returns the same ID; with `reuse: false`, another profile or another workspace a new tab is made.
  - `rejects_non_web_addresses`: `file:///etc/passwd` and `javascript:alert(1)` return `Err`; `about:blank` is accepted and never reused.
  - `title_becomes_one_clean_line`: `"  A\n B "` → `A B`; 500 characters → 200; empty → host of the current address (`localhost:3000`); `about:blank` → `New tab`.
  - `renamed_tab_keeps_its_name`: after `rename_tab`, a title update leaves `name` unchanged.
  - `survives_restart_in_order`: terminal, browser, terminal are restored in that order with both addresses, profile, `renamed` and the workspace's preferred profile.
  - `browser_only_workspace_survives_restart`, and `closing_the_last_tab_opens_a_shell` for a final browser tab in the only workspace.
  - `session_file_is_private`: mode is `0o600` after saving.
  - `backs_up_old_session_once`: an existing `session.json` is copied to `session.json.before-browser-tabs`; a second start does not overwrite the copy.
- [ ] **Step 2:** `cargo test -p tabmuxd --test browser_tabs` → fails.
- [ ] **Step 3:** Implement. In `restore_from_persisted`, handle `Browser` before the `file_path` branch, which would otherwise drop it. `open_preview_tab` accepts only `Markdown` and `Html`; today it rejects only `Terminal`. Report `supports_browser_tabs: true`. `update_browser_tab` must not call `emit_state` or save when nothing changed. Call the backup from `SessionManager::new` before `load_session`. Set the file mode on the temporary file, before the rename.
- [ ] **Step 4:** `cargo test` → all pass, including the existing preview and restore tests.
- [ ] **Step 5:** Commit `feat: store browser tabs in the daemon`.

### Task 3: Pure rules and profiles

**Files:** Create `src-tauri/src/browser/{mod,policy,profiles}.rs`, with tests in each file; declare `mod browser;` in `src-tauri/src/lib.rs`.

**Interfaces — Produces:**

```rust
// policy.rs
pub enum Navigation { Allow, OpenExternally, Block }
pub fn navigation_for(url: &Url) -> Navigation;
pub fn unique_download_path(dir: &Path, suggested: &str) -> PathBuf;
pub fn safari_user_agent(installed: Option<&str>) -> String;
pub fn macos_supports_browser_tabs(product_version: &str) -> bool;
// profiles.rs
#[derive(Clone, Serialize, Deserialize)] pub struct Profile { pub id: String, pub name: String, pub color: String }
pub struct ProfileStore { /* root = <data dir>/browser */ }
impl ProfileStore {
    pub fn open(root: PathBuf) -> std::io::Result<Self>;   // creates root as 0700, finishes pending deletions
    pub fn list(&self) -> Vec<Profile>;                    // Default first, then by name
    pub fn create(&mut self, name: &str) -> Result<Profile, String>;
    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), String>;
    pub fn delete(&mut self, id: &str) -> Result<(), String>;
    pub fn storage_dir(&self, id: &str) -> Result<PathBuf, String>; // Err when the profile is unknown
    pub fn storage_id(&self, id: &str) -> Result<[u8; 16], String>;
}
```

- [ ] **Step 1: Write failing tests**
  - `navigation_rules`: `http`, `https`, `about`, `blob`, `data` → `Allow`; `mailto` → `OpenExternally`; `tauri`, `ipc`, `asset`, `file`, `javascript`, `zoommtg` → `Block`.
  - `download_names`: `report.pdf` when taken → `report (1).pdf`; `../../.bashrc` and `/etc/passwd` stay inside `dir`; empty → `download`.
  - `safari_identity`: `None` and `"18.1"` contain `Version/26.6 Safari/605.1.15`; `"27.0"` contains `Version/27.0`.
  - `macos_versions`: `13.6` → false; `14.0`, `26.6`, `27.0.1` → true; `""` → false.
  - `default_profile_always_exists`: a fresh store lists one profile, ID `DEFAULT_BROWSER_PROFILE_ID`, name `Default`; renaming or deleting it is `Err`.
  - `profiles_persist_and_are_private`: a created profile is there after reopening; `root` and each storage folder are `0700`.
  - `names_are_checked`: blank and case-insensitive duplicate names are `Err`.
  - `unknown_profile_is_an_error`: `storage_dir("nope")` is `Err` and creates nothing; so is `"../x"`.
  - `delete_removes_logins_at_next_open`: the folder still exists after `delete`, the profile is unlisted, and the folder is gone after `ProfileStore::open`.
  - `damaged_list_is_kept`: an unreadable `profiles.json` is renamed to `profiles.json.damaged`, storage folders stay, and the store opens with Default.
- [ ] **Step 2:** `cargo test --manifest-path src-tauri/Cargo.toml browser` → fails.
- [ ] **Step 3:** Implement. Write `profiles.json` to a temporary file, then rename. It holds `{ "version": 1, "profiles": [...], "pending_deletion": [ids] }`.
- [ ] **Step 4:** Rerun → pass.
- [ ] **Step 5:** In `.github/workflows/ci.yml`, change the last command from `cargo check` to `cargo test --manifest-path src-tauri/Cargo.toml`, so these tests also run on macOS.
- [ ] **Step 6:** Commit `feat: add browser profiles and page rules`.

### Task 4: Make the app safe for more than one webview

**Files:** Modify `src-tauri/Cargo.toml` (`tauri` feature `unstable`), `src-tauri/capabilities/default.json`, `src-tauri/src/lib.rs:95-125` and `:550-562`, `src/ui.ts:157,169,427,429`, `src/backend.ts`.

**Interfaces — Produces:** `fn quits_app(window_label: &str) -> bool`; command `show_message(text: String)`, exposed as `backend.showMessage(text): Promise<void>`.

- [ ] **Step 1: Write failing tests** in `lib.rs`
  - `only_main_window_quits`: true for `main`; false for `popup-0` and `""`.
  - `capability_covers_only_the_interface`: parse `capabilities/default.json`; `webviews == ["main"]` and there is no `windows` key.
- [ ] **Step 2:** `cargo test --manifest-path src-tauri/Cargo.toml` → fails.
- [ ] **Step 3:** Implement. `on_window_event` returns early unless `quits_app(window.label())`. `pick_workspace_folder` takes `tauri::Window`. Replace all four `window.alert` calls with `backend.showMessage`, using the dialog plugin's non-blocking `show`.
- [ ] **Step 4:** Tests pass; `npm test && npm run build` pass.
- [ ] **Step 5: Check by hand** with `./scripts/dev.sh` and scratch paths: the folder picker opens; `claude` or `htop` keeps its size after switching tabs, resizing and toggling the sidebar; restart and full quit still work.
- [ ] **Step 6:** Commit `refactor: prepare the window for embedded pages`.

### Task 5: Live pages (Linux)

**Files:** Create `src-tauri/src/browser/pages.rs`; modify `browser/mod.rs`, `src-tauri/src/lib.rs` (commands, state, `restart_ui`), `src-tauri/Cargo.toml` (`webkit2gtk`).

**Interfaces**
- Consumes: Task 3 rules and `ProfileStore`; `DaemonClient::request`.
- Produces (commands, camelCase from TypeScript):

```rust
struct Rect { x: f64, y: f64, w: f64, h: f64 }          // CSS pixels in the interface webview
browser_availability() -> Availability { available: bool, reason: Option<String> }
browser_show(tab_id, url, profile_id, rect) -> Result<(), String>   // creates the page if needed, hides others; Err("missing-profile")
browser_set_rect(tab_id, rect); browser_hide_all(); browser_retain(live_ids: Vec<String>)
browser_navigate(tab_id, url); browser_go(tab_id, action: "back"|"forward"|"reload"|"stop")
browser_zoom(tab_id, factor: f64); browser_focus(tab_id: Option<String>)
browser_profiles() / browser_profile_create(name) / browser_profile_rename(id, name) / browser_profile_delete(id)
open_browser_tab(workspace_id, source_tab_id, url, profile_id, reuse) -> TabDto
set_workspace_browser_profile(workspace_id, profile_id)
confirm_message(text) -> bool
// events to "main":  "browser-notice" { tab_id, text }
struct Throttle { /* per tab */ }  fn Throttle::due(&mut self, tab_id: &str, now: Instant) -> bool   // 500 ms
```

- [ ] **Step 1: Write failing tests:** `throttle_sends_first_then_every_500ms`, `throttle_keeps_last_value` (the final address and title are sent after the burst ends), and `second_window_cannot_take_the_lock` (a second lock on the same folder makes `browser_availability` report `Browser tabs are in use by another tabmux window.`).
- [ ] **Step 2:** Run them → fail.
- [ ] **Step 3: Implement pages.** `Window::add_child` with `data_directory(storage_dir)`, clipboard access, `navigation_for` in `on_navigation`, all permission requests refused, downloads to `unique_download_path`, engine-default identity. Address and title changes go through `Throttle` to `UpdateBrowserTab`. macOS availability returns `Browser tabs are not ready on macOS yet.` until Task 9.
- [ ] **Step 4: Implement new windows.** Connect WebKit's `decide-policy`: for a new-window action whose navigation type is a link click, ignore it and open a browser tab beside this one in the same profile. Everything else reaches `on_new_window` and becomes a `popup-<n>` window built with `window_features`, the same `data_directory`, the same navigation, permission and download rules, and a title of `<host> — <page title>`. Close the popup's window on WebKit's `close` signal.
- [ ] **Step 5:** `restart_ui` closes every page and popup and releases the lock before starting the new process.
- [ ] **Step 6:** Tests and `cargo clippy` pass. Commit `feat: host live browser pages on Linux`.

### Task 6: Shared shortcuts

**Files:** Create `src/shortcuts.ts`, `src/shortcuts.test.ts`, `src-tauri/src/browser/shortcuts.rs`; modify `src/ui.ts:485-600`.

**Interfaces — Produces:**

```ts
export type AppAction = "new-tab" | "close-tab" | "new-workspace" | "rename-workspace" | "rename-tab" | "toggle-sidebar"
  | "full-quit" | "next-workspace" | "prev-workspace" | "next-tab" | "prev-tab" | `workspace-${number}`
  | "zoom-in" | "zoom-out" | "zoom-reset" | "address-bar";
export interface KeyPress { key: string; ctrl: boolean; shift: boolean; alt: boolean; meta: boolean }
export function matchShortcut(ev: KeyPress, isMac: boolean): AppAction | null;
```

```rust
pub fn match_shortcut(key: &str, ctrl: bool, shift: bool, alt: bool, meta: bool, mac: bool) -> Option<String>; // same IDs
```

Native code emits `"app-shortcut"` with the action ID; `ui.ts` runs both sources through one `runAction(action: AppAction)`.

- [ ] **Step 1: Write failing tests.** Put the cases in `src/shortcuts.cases.json` (`{ key, ctrl, shift, alt, meta, mac, action }`) and check both implementations against that one file. Cover every row of the README shortcut table on both platforms; `Ctrl+Shift+L` / `Cmd+L` → `address-bar`; and `null` for plain `a`, `Ctrl+C`, `Ctrl+L` on Linux and `Cmd+C` on macOS.
- [ ] **Step 2:** `npm test` and the Rust test → fail.
- [ ] **Step 3:** Implement both, move the existing key handling into `runAction` without changing behaviour, and install the GTK `key-press-event` handler on the main window. It acts only when a page has focus, and otherwise lets the interface handle the key as today.
- [ ] **Step 4:** Tests pass. By hand: every existing shortcut still works in a terminal tab.
- [ ] **Step 5:** Commit `feat: handle shortcuts while a page has focus`.

### Task 7: Tabs, toolbar and links

**Files:** Create `src/address.ts`, `src/address.test.ts`, `src/browserManager.ts`; modify `src/types.ts`, `src/backend.ts`, `src/state.ts`, `src/state.test.ts`, `src/ui.ts`, `src/terminalManager.ts:253-257`, `src/styles.css`.

**Interfaces**
- Consumes: Task 5 commands, Task 6 `runAction`.
- Produces:

```ts
export function toAddress(input: string): string | null;      // null for blank input
export function linkTarget(state: StateSnapshot, available: boolean): "tab" | "external";
export class BrowserManager { constructor(host: HTMLElement); showTab(ws: WorkspaceDto, tab: TabDto): Promise<void>; hideAll(): void; pruneRemovedTabs(live: Set<string>): void; focusAddress(): void; zoom(delta: 1 | -1 | "reset"): void }
// TerminalManagerHooks gains: onOpenUrl(tabId: string, url: string): void
```

- [ ] **Step 1: Write failing tests**
  - `toAddress`: `localhost:3000` → `http://localhost:3000`; `127.0.0.1`, `192.168.1.5:8080`, `10.0.0.2`, `[::1]:80` → `http://…`; `github.com/a` → `https://github.com/a`; `https://x.y` unchanged; `how to exit vim` and `foo` → `https://www.google.com/search?q=…` (encoded); `javascript:alert(1)` and `file:///x` → a search, never navigation; blank → `null`.
  - `linkTarget`: `"tab"` only when `supports_browser_tabs` is true and `available`; otherwise `"external"`.
- [ ] **Step 2:** `npm test` → fails.
- [ ] **Step 3: Implement the page area.** Toolbar as drawn in the spec: back, forward, reload/stop, address, profile menu, `↗`. Report the area with a `ResizeObserver` on every size or position change. Show the page only after layout. Hide pages before showing a terminal or preview, and return focus to the interface. Do not overwrite the address while the user is editing it.
- [ ] **Step 4: Implement the rest.** A globe button after `+`: click opens an `about:blank` browser tab with the address focused; right-click opens a native menu with "New Browser Tab in <profile>" per profile. The workspace menu gets "New Browser Tab" and "Browser Profile ▸" with the current one ticked. `address-bar` focuses the address on a browser tab, and otherwise does what the globe button does. All of these pass the workspace's profile explicitly, so the current tab's profile never applies. Workspaces whose profile is not Default show its name and colour beside their name. Tabs, toolbar and sidebar follow the approved mockup linked in the spec. Profile menu: switch (opens the same address in the new profile beside the tab, then closes the old one), New, Rename, Delete. Name entry is inline in the toolbar. Delete confirms with `Delete profile "<name>"? This closes <n> tab(s) and removes its logins.` Deleting also resets workspaces that preferred the profile. Browser tabs show a globe icon; tabs outside Default also show the profile's colour and name. A missing profile shows `This tab's profile was deleted.` with a button per remaining profile. Terminal links use `linkTarget`, with `reuse: true`.
- [ ] **Step 5:** `npm test && npm run build` pass.
- [ ] **Step 6: Check by hand:** open, reuse, rename, reorder by opening beside, switch workspace and back (page state kept), profile switch, delete with open tabs, sidebar toggle, window resize, and a page for a dev server that isn't running, then started and reloaded.
- [ ] **Step 7:** Commit `feat: add browser tabs to the interface`.

### Task 8: `tabmux open <url>`, docs and Linux acceptance

**Files:** Modify `src-tauri/src/preview.rs:273-316`, `src-tauri/src/main.rs`, `README.md`, `AGENTS.md`.

**Interfaces — Produces:** `fn send_cli_request(request: ClientRequest) -> Result<ResponsePayload, String>` (split out of `open_file_cli`); `pub fn open_url_cli(raw: &str) -> Result<(), String>`; `pub fn is_web_url(raw: &str) -> bool`.

- [ ] **Step 1: Write failing tests:** `is_web_url` is true for `http://localhost:3000` and `HTTPS://x.y`, false for `./a.html`, `file:///a.html`, `x.md`; and `open_url_refuses_old_daemon`: against a fake socket whose state lacks the flag, it returns `Err` containing `Fully quit and reopen tabmux` and sends nothing after `GetState`.
- [ ] **Step 2:** Run → fails. **Step 3:** Implement, with `reuse: true`, `TABMUX_TAB_ID` as the source, and help text `tabmux open <path|url>`. **Step 4:** Run → passes.
- [ ] **Step 5:** Update `README.md` (feature, shortcuts, CLI, limits, login storage and who can read it) and `AGENTS.md` (overview, layout, the four invariants from the spec).
- [ ] **Step 6: Linux acceptance.** Run the full test suites, then the spec's by-hand list. The owner does the real Google and "Sign in with…" sign-ins.
- [ ] **Step 7:** Commit `feat: open web addresses from the command line`.

### Task 9: macOS

**Files:** Modify `src-tauri/src/browser/{mod,pages,shortcuts}.rs`, `src-tauri/src/lib.rs`, `src-tauri/Cargo.toml`; temporary copy of the throwaway app, not committed.

**Interfaces — Consumes:** `macos_supports_browser_tabs`, `safari_user_agent`, `storage_id`, `match_shortcut`. **Produces:** `fn app_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>>`.

- [ ] **Step 1: Mac check with the throwaway app (owner).** Port it to build on macOS and give the owner one command. It must answer: Google sign-in with the Safari identity; shared and separate profiles, before and after restart; whether popups report a size and links do not; whether a popup closes when the page calls `window.close()` and when its opener closes it; page placement after resizing; whether a Keychain question appears, and again after rebuilding. Record the answers in the spec. **If sign-in or separation fails, stop and bring it to the owner.**
- [ ] **Step 2: Write failing test:** `mac_menu_has_no_default_close_or_quit`: the list of menu entries behind `app_menu` maps `Cmd+W` to `close-tab` and `Cmd+Q` to `full-quit`, and contains neither the predefined "Close Window" nor "Quit" item.
- [ ] **Step 3: Implement.** Replace the default menu with `app_menu`: the standard app, Edit (undo, redo, cut, copy, paste, select all), View and Window items, plus tabmux's shortcuts as accelerators that emit `"app-shortcut"`. Make sure each shortcut runs once when the interface has focus. Use `profile_identifier(storage_id)` and `safari_user_agent`. Treat a new-window request with a size or position as a popup, anything else as a tab. Close popups when their page closes. Delete profiles with `remove_profile` once their pages are closed. Make availability depend on `sw_vers -productVersion`, with the reason `Browser tabs need macOS 14 or newer.`
- [ ] **Step 4:** Tests pass on macOS in CI, for both `aarch64` and `x86_64` builds.
- [ ] **Step 5: Mac acceptance (owner):** the spec's by-hand list, plus `Cmd+W` and `Cmd+Q` with a page focused while a shell runs `sleep 1000`.
- [ ] **Step 6:** Commit `feat: enable browser tabs on macOS`.
