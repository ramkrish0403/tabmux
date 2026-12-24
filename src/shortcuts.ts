/** tabmux's shortcuts. `src-tauri/src/browser/shortcuts.rs` has the same list for
 * keys pressed inside a web page; `shortcuts.cases.json` checks both. */

export type AppAction =
  | "new-tab"
  | "close-tab"
  | "new-workspace"
  | "rename-workspace"
  | "rename-tab"
  | "toggle-sidebar"
  | "full-quit"
  | "address-bar"
  | "go-to"
  | "find"
  | "next-workspace"
  | "prev-workspace"
  | "next-tab"
  | "prev-tab"
  | `workspace-${number}`
  | "zoom-in"
  | "zoom-out"
  | "zoom-reset";

export interface KeyPress {
  key: string;
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  meta: boolean;
}

const LETTERS = new Map<string, AppAction>([
  ["t", "new-tab"],
  ["w", "close-tab"],
  ["n", "new-workspace"],
  ["r", "rename-workspace"],
  ["e", "rename-tab"],
  ["b", "toggle-sidebar"],
  ["q", "full-quit"],
  ["l", "address-bar"],
  ["p", "go-to"],
  ["f", "find"],
]);

/** The shortcuts by what they do, as they are written on Linux and on a Mac. */
export const SHORTCUT_NAMES: readonly [name: string, linux: string, mac: string][] = [
  ["Go to…", "Ctrl ⇧ P", "⌘P"],
  ["Find in a terminal", "Ctrl ⇧ F", "⌘F"],
  ["New tab", "Ctrl ⇧ T", "⌘T"],
  ["Close tab", "Ctrl ⇧ W", "⌘W"],
  ["Rename tab", "Ctrl ⇧ E", "⌘E"],
  ["New workspace", "Ctrl ⇧ N", "⌘N"],
  ["Rename workspace", "Ctrl ⇧ R", "⌘R"],
  ["Workspace 1 to 9", "Alt 1–9", "⌥1–9"],
  ["Next workspace", "Ctrl ⇧ ↓", "⌃⇧↓"],
  ["Previous workspace", "Ctrl ⇧ ↑", "⌃⇧↑"],
  ["Next tab", "Ctrl Tab", "⌃Tab"],
  ["Previous tab", "Ctrl ⇧ Tab", "⌃⇧Tab"],
  ["Address bar", "Ctrl ⇧ L", "⌘L"],
  ["Hide the list", "Ctrl ⇧ B", "⌘B"],
  ["Text size", "Ctrl + − 0", "⌘+ − 0"],
  ["Quit", "Ctrl ⇧ Q", "⌘Q"],
];

const ZOOM = new Map<string, AppAction>([
  ["=", "zoom-in"],
  ["+", "zoom-in"],
  ["-", "zoom-out"],
  ["0", "zoom-reset"],
]);

export function keyPress(
  ev: Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "shiftKey" | "altKey" | "metaKey">,
): KeyPress {
  return {
    // WebKit on Linux does not name the key when Shift is held with Tab.
    key: ev.key === "Unidentified" && ev.code === "Tab" ? "Tab" : ev.key,
    ctrl: ev.ctrlKey,
    shift: ev.shiftKey,
    alt: ev.altKey,
    meta: ev.metaKey,
  };
}

export function matchShortcut(ev: KeyPress, isMac: boolean): AppAction | null {
  const mod = isMac ? ev.meta : ev.ctrl && ev.shift;
  const letter = LETTERS.get(ev.key.toLowerCase());
  if (mod && letter) return letter;

  if (ev.ctrl && ev.shift && ev.key === "ArrowUp") return "prev-workspace";
  if (ev.ctrl && ev.shift && ev.key === "ArrowDown") return "next-workspace";
  if (ev.ctrl && ev.key === "Tab") return ev.shift ? "prev-tab" : "next-tab";
  if (ev.alt && !ev.ctrl && !ev.meta && /^[1-9]$/.test(ev.key)) {
    return `workspace-${Number(ev.key)}`;
  }
  return ((isMac ? ev.meta : ev.ctrl) && ZOOM.get(ev.key)) || null;
}
