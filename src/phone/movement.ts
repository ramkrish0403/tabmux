/** How many lines the text on a screen moved down, or up if negative. Parts that stay in
 * place, such as the box for typing, do not matter. */
export function linesMoved(before: string[], after: string[]): number {
  const same = (by: number) =>
    before.filter((line, row) => line.trim() !== "" && after[row + by] === line).length;
  let best = 0;
  let most = same(0);
  for (let distance = 1; distance < before.length; distance++) {
    for (const by of [distance, -distance]) {
      const found = same(by);
      if (found > most) [best, most] = [by, found];
    }
  }
  return best;
}

/** A program that has not moved its text by then is at the end of it. */
const PATIENCE_MS = 150;
/** After this pause, a program no longer speeds up. */
const PAUSE_MS = 400;

interface FollowerHooks {
  /** The text on the screen. */
  lines: () => string[];
  /** Turns the wheel. Positive turns move the text down. */
  turn: (turns: number) => void;
}

/** Keeps the text of a full-screen program under the finger. Only the program can move
 * it, and each does so differently: editors move three lines for a turn of the wheel,
 * and agents one, or many if turns come fast. So this looks how far the text came, and
 * asks for what is missing. */
export class Follower {
  /** Where the finger went last: 1 is down, -1 is up. */
  private direction = 0;
  /** How many lines the text still has to move to be where the finger is. */
  private missing = 0;
  private linesPerTurn = 1;
  /** The same for the first turn after a pause. */
  private linesPerFirstTurn: number | null = null;
  private asked: { turns: number; first: boolean; timer: number } | null = null;
  private askedAt = -Infinity;
  private seen: string[] = [];

  constructor(private readonly hooks: FollowerHooks) {}

  /** The finger moved by this many lines, down if positive. */
  public follow(lines: number): void {
    if (lines === 0) return;
    const direction = Math.sign(lines);
    if (direction !== this.direction) {
      this.direction = direction;
      // The text turns around with the finger, wherever it is.
      this.missing = 0;
    }
    this.missing += lines;
    this.ask();
  }

  /** The program has drawn something. */
  public drawn(): void {
    if (performance.now() - this.askedAt > PAUSE_MS) return;
    const lines = this.hooks.lines();
    const moved = linesMoved(this.seen, lines);
    this.seen = lines;
    this.missing -= moved;
    if (!this.asked || moved * this.asked.turns <= 0) return;
    // Less than one means that the text ended on the way.
    this.linesPerTurn = Math.max(1, moved / this.asked.turns);
    if (this.asked.first) this.linesPerFirstTurn = this.linesPerTurn;
    this.answered();
  }

  /** Another program may follow. */
  public reset(): void {
    window.clearTimeout(this.asked?.timer);
    this.asked = null;
    this.askedAt = -Infinity;
    this.missing = 0;
    this.linesPerFirstTurn = null;
  }

  private ask(): void {
    if (this.asked) return;
    const now = performance.now();
    const first = now - this.askedAt > PAUSE_MS;
    if (first) this.linesPerTurn = this.linesPerFirstTurn ?? 1;
    // Text that is ahead of the finger waits for it.
    if (this.missing * this.direction < Math.max(1, this.linesPerTurn / 2)) return;
    // The first turn shows how far the program moves.
    const turns = first ? this.direction : Math.round(this.missing / this.linesPerTurn) || this.direction;
    if (first) this.seen = this.hooks.lines();
    const timer = window.setTimeout(() => {
      // Unless the finger has turned around since.
      if (turns * this.direction > 0) this.missing -= turns * this.linesPerTurn;
      this.answered();
    }, PATIENCE_MS);
    this.asked = { turns, first, timer };
    this.askedAt = now;
    this.hooks.turn(turns);
  }

  private answered(): void {
    window.clearTimeout(this.asked?.timer);
    this.asked = null;
    this.ask();
  }
}
