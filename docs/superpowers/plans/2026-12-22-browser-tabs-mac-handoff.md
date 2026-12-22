# Browser tabs on macOS: handoff

For the agent working on a Mac. Read `AGENTS.md` first, above all "Browser tabs". The design is in
`docs/superpowers/specs/2026-12-22-browser-tabs-design.md`.

## Where things stand

The feature works on Linux and was tested by clicking through the real app. The macOS code was written on
Linux from the sources of Tauri 2.13.0 and wry 0.58.2. It compiles for `aarch64-apple-darwin` but **has never
run**. It was released in v0.1.13. Your job is to run it, find what is wrong and fix it on a new branch from
`main`.

The owner is the only user and works on Linux, so Linux must keep working. tabmux was never installed on this
Mac, so there is no running copy or old data to protect. Intel Macs are not supported.

## Running it

Needs macOS 14 or newer, Rust, Node.js and Apple's command line tools.

```bash
npm ci
./scripts/dev.sh        # quick runs
```

Logins, quitting and permissions depend on the app bundle, so check those with a real one:

```bash
npm run tauri build -- --debug --bundles app   # after dev.sh has built tabmuxd once
src-tauri/target/debug/bundle/macos/tabmux.app/Contents/MacOS/tabmux
```

Debug builds can be inspected from Safari's Develop menu.

## Check in this order

The first group matters even to someone who never opens a browser tab.

1. **Interface.** Right after launch, typing reaches the terminal without a click. `Cmd+T`, `Cmd+W`, `Cmd+N`,
   `Cmd+B`, `Cmd+C`, `Cmd+V` (pastes once), `Cmd+A` and `Ctrl+C` work. `Cmd+W` closes a tab, never the window.
   Renaming a tab still takes every key, and `Cmd+W` there does nothing. The menu bar has no "Close Window",
   and its "Quit tabmux" stops `tabmuxd`. Check the shortcuts with a Russian keyboard layout too.
   The interface fills the window after resizing and full screen.
2. **Page placement.** The page sits exactly below the toolbar, also after resizing and hiding the sidebar.
   Switching to a terminal hides it, and the terminal gets the keyboard.
3. **Keys with a page focused.** `Cmd+T`, `Cmd+W`, `Cmd+L`, `Ctrl+Tab` and zoom do what tabmux does. The page
   still gets its own keys, such as `Cmd+C`, `Cmd+V` and a web app's `Cmd+K`. `Cmd+Q` quits fully: no
   `tabmuxd` is left, and a shell running `sleep 1000` is gone.
4. **Logins.** Google sign-in works. A second profile starts signed out. Both survive quitting and reopening.
   A deleted profile's logins are gone after the next start.
5. **Popups.** "Sign in with Google" opens a window, finishes, and the window closes itself. Closing it with `×`
   or `Cmd+W` leaves tabmux and its shells running. A link that asks for a new tab becomes a browser tab, and
   so does `Cmd`+click or a middle click, without changing the page. A page that calls `window.open` while
   loading opens nothing.
6. **What Tauri leaves out.** `alert`, `confirm` and `prompt` show and return the right answer. An address
   with nothing behind it, such as `http://localhost:9`, shows the error page, and Reload tries again.
7. **The rest.** `http://` pages load. Downloads land in Downloads once. Back, Forward, Reload and Stop are
   enabled at the right times. Files and cards can be dropped on a page.
   **Restart** keeps the shells and brings the browser tabs back.

## Where to look

| Code | Does |
|---|---|
| `src-tauri/src/browser/macos.rs` | Everything that talks to WebKit and AppKit |
| `src-tauri/src/browser/shortcuts.rs`, second `install` | The event monitor for keys and lost keyboard focus |
| `src-tauri/src/browser/pages.rs` | Pages and popups, shared with Linux |
| `src-tauri/Info.plist` | Lets pages use `http://` |

Assumptions worth doubting first:

- The event monitor calls `WKWebView`'s own `performKeyEquivalent:`, because wry's version refuses `Cmd` keys
  for child views. If keys arrive twice or not at all, start here.
- `complete_delegates` adds methods to wry's delegate classes at runtime and wraps the ones for navigation and
  new windows. `navigate` assumes WebKit reports the middle button as 4.
- Scripts injected by Tauri are removed after the page was told to load. Check in a page that
  `window.__TAURI_INTERNALS__` is undefined.
- `Observer` reports address, loading and history. It must be dropped with its page.

Known and not fixed yet:

- A page that calls `alert()` in a loop blocks the window. Consider an offer to stop it.
- `tabmux open`, run by an agent in a terminal, may bring tabmux to the front, because wry activates the app for
  each new page.

## Finishing

- Run `cargo test`, `cargo test --manifest-path src-tauri/Cargo.toml`, `npm test` and `npm run build`.
- Linux code is not compiled on a Mac. Keep changes inside the macOS parts where possible, and say which
  shared code changed so it can be tested on Linux again.
- Correct the spec where the Mac proved it wrong, and delete this file.
- Ask the owner before pushing, merging or releasing.
