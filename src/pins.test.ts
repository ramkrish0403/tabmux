import { describe, expect, it } from "vitest";
import { pinAt, sortPins } from "./pins";

const MINUTE = 60_000_000;
const NOW = 1_800_000_000_000;
const pins = (...ranks: number[]) => ranks.map((pinned, i) => ({ id: "abcdef"[i], pinned }));
/** The order after a tab was dropped at a place. */
const after = (others: ReturnType<typeof pins>, place: number) => {
  const changes = new Map(pinAt(others, "new", place, NOW).map((change) => [change.id, change.rank]));
  const all = [...others, { id: "new", pinned: 0 }];
  return sortPins(all.map((tab) => ({ ...tab, pinned: changes.get(tab.id) ?? tab.pinned }))).map((tab) => tab.id).join(" ");
};

describe("the order of pinned tabs", () => {
  it("lists only what is pinned, and the same everywhere", () => {
    const tabs = [{ id: "x" }, { id: "c", pinned: 5 }, { id: "b", pinned: 5 }, { id: "a", pinned: 9 }, { id: "d", pinned: null }, { id: "e", pinned: 0 }];
    expect(sortPins(tabs).map((tab) => tab.id)).toEqual(["e", "b", "c", "a"]);
  });

  it("puts a new one last, also if the clock of another computer is ahead", () => {
    expect(pinAt([], "new", 0, NOW)).toEqual([{ id: "new", rank: NOW * 1000 }]);
    expect(pinAt(pins(5), "new", 1, NOW)).toEqual([{ id: "new", rank: NOW * 1000 }]);
    const ahead = NOW * 1000 + 5 * MINUTE;
    expect(pinAt(pins(ahead), "new", 1, NOW)).toEqual([{ id: "new", rank: ahead + MINUTE }]);
  });

  it("changes only the one that moves", () => {
    const others = pins(100, 200, 300);
    expect(pinAt(others, "new", 1, NOW)).toEqual([{ id: "new", rank: 150 }]);
    expect(pinAt(others, "new", 2, NOW)).toEqual([{ id: "new", rank: 250 }]);
    const far = pins(NOW * 1000, NOW * 1000 + MINUTE);
    expect(pinAt(far, "new", 0, NOW)).toEqual([{ id: "new", rank: NOW * 1000 - MINUTE }]);
  });

  it("makes room where there is none", () => {
    for (const others of [pins(7, 8, 9), pins(7, 7, 7), pins(0, 0, 1), pins(0, 1, NOW * 1000)]) {
      expect(after(others, 0)).toBe("new a b c");
      expect(after(others, 1)).toBe("a new b c");
      expect(after(others, 2)).toBe("a b new c");
      expect(after(others, 3)).toBe("a b c new");
    }
    // What is far enough behind stays as it is.
    expect(pinAt(pins(7, 8, NOW * 1000), "new", 1, NOW).map(({ id }) => id)).toEqual(["new", "b"]);
  });

  it("uses whole numbers that are not negative, as the daemon stores them", () => {
    let tabs = pins(0, 3);
    for (let i = 0; i < 80; i++) {
      for (const { rank } of pinAt(tabs, "new", 0, NOW)) {
        expect(Number.isSafeInteger(rank) && rank >= 0).toBe(true);
      }
      const [first] = pinAt(tabs, "new", 0, NOW);
      tabs = [{ id: "new", pinned: first.rank }, tabs[1]];
    }
  });
});
