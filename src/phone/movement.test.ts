import { expect, it, vi } from "vitest";
import { Follower, linesMoved } from "./movement";

const history = Array.from({ length: 60 }, (_, i) => `text number ${i}`);
/** A program with a fixed last part, such as the box for typing. */
const screen = (first: number) => [...history.slice(first, first + 12), "──────", "> say something", "──────"];

it("tells how far the text moved, whatever stays in place", () => {
  expect(linesMoved(screen(20), screen(19))).toBe(1);
  expect(linesMoved(screen(20), screen(17))).toBe(3);
  expect(linesMoved(screen(20), screen(25))).toBe(-5);
});

it("says nothing moved if only a line changed", () => {
  const busy = screen(20);
  busy[11] = "Working… 12s";
  expect(linesMoved(screen(20), busy)).toBe(0);
  expect(linesMoved([], [])).toBe(0);
});

it("is not misled by lines that look the same", () => {
  const list = (first: number) => Array.from({ length: 12 }, (_, i) => ((first + i) % 2 ? "│ │" : `item ${first + i}`));
  expect(linesMoved(list(20), list(19))).toBe(1);
});

/** A finger on a program that shows its answer 30 ms after each turn of the wheel. */
function swipe(linesPerTurn: (sinceLast: number) => number, finger: number[], end = Infinity) {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  let first = 500;
  let last = -Infinity;
  const rows = Array.from({ length: 1000 }, (_, i) => `text number ${i}`);
  const follower = new Follower({
    lines: () => rows.slice(first, first + 30),
    turn: (turns) => {
      for (let i = 0; i < Math.abs(turns); i++) {
        const moves = linesPerTurn(performance.now() - last);
        last = performance.now();
        window.setTimeout(() => { first = Math.max(500 - end, first - Math.sign(turns) * moves); }, 29);
      }
      window.setTimeout(() => follower.drawn(), 30);
    },
  });
  const places = finger.map((lines) => {
    follower.follow(lines);
    vi.advanceTimersByTime(16);
    return 500 - first;
  });
  vi.advanceTimersByTime(500);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  return { places, moved: 500 - first };
}

const steps = (count: number, lines: number) => Array.from({ length: count }, () => lines);

it("keeps the text under the finger, however far a program moves for each turn", () => {
  for (const perTurn of [1, 3, 5]) {
    const { moved } = swipe(() => perTurn, steps(40, 0.75));
    expect(Math.abs(moved - 30)).toBeLessThanOrEqual(perTurn / 2 + 1);
  }
});

it("keeps up with programs that speed up by themselves", () => {
  const { places, moved } = swipe((sinceLast) => (sinceLast < 40 ? 4 : 1), steps(40, 0.75));
  expect(Math.abs(moved - 30)).toBeLessThanOrEqual(4);
  places.forEach((place, i) => expect(Math.abs(place - (i + 1) * 0.75)).toBeLessThanOrEqual(6));
});

it("turns around at once, also after the end of the text", () => {
  const { moved } = swipe(() => 1, [...steps(40, 1), ...steps(10, -1)], 5);
  expect(moved).toBeGreaterThanOrEqual(-6);
  expect(moved).toBeLessThanOrEqual(-4);
});

it("ignores a finger that only moves sideways", () => {
  const { moved } = swipe(() => 1, steps(40, 0.75).flatMap((lines) => [lines, 0]));
  expect(Math.abs(moved - 30)).toBeLessThanOrEqual(1);
});
