import type { IModes, Terminal } from "@xterm/xterm";

export type JumpTarget = "top" | "bottom";

/** How long after a wheel turn or key press a scroll still counts as the user's. */
const GESTURE_MS = 300;

/** Keeps a terminal at its last line until the user scrolls up.
 *
 * Some agents redraw their whole history on every resize. The browser then reports
 * scrolling nobody did, which xterm.js takes for the user's and stops following. */
export class BottomKeeper {
  /** A mouse button is down, as when dragging the scroll bar. */
  private pressed = false;
  private following = true;
  private actedAt = -Infinity;

  constructor(
    private readonly term: {
      buffer: { active: Pick<Terminal["buffer"]["active"], "baseY" | "viewportY"> };
      scrollToBottom(): void;
    },
  ) {}

  public get follows(): boolean {
    return this.following;
  }

  public userActed(now: number): void {
    this.actedAt = now;
  }

  public press(): void {
    this.pressed = true;
  }

  public release(now: number): void {
    if (this.pressed) this.actedAt = now;
    this.pressed = false;
  }

  /** The view moved, for whatever reason. */
  public scrolled(now: number): void {
    if (this.atBottom()) this.following = true;
    else if (this.pressed || now - this.actedAt < GESTURE_MS) this.following = false;
    else this.keep();
  }

  /** Something was drawn, which may have moved the view. */
  public keep(): void {
    if (this.following && !this.atBottom()) this.term.scrollToBottom();
  }

  public stopFollowing(): void {
    this.following = false;
  }

  private atBottom(): boolean {
    const { baseY, viewportY } = this.term.buffer.active;
    return viewportY >= baseY;
  }
}

/** What to type so that a full-screen program, which keeps its own history, jumps.
 * Agents take `Home` and `End` for the line being typed. Pagers such as `less` know
 * only those two, and `Ctrl+Home` opens their help. Agents use the mouse; pagers don't. */
export function jumpKeys(
  to: JumpTarget,
  modes: Pick<IModes, "mouseTrackingMode" | "applicationCursorKeysMode">,
): string {
  const key = to === "top" ? "H" : "F";
  if (modes.mouseTrackingMode !== "none") return `\x1b[1;5${key}`;
  return (modes.applicationCursorKeysMode ? "\x1bO" : "\x1b[") + key;
}
