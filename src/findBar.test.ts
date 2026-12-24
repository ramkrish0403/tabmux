import { expect, it, vi } from "vitest";
import { foundText, search } from "./findBar";
import { BottomKeeper } from "./terminalScroll";

// It expects a browser.
vi.mock("@xterm/addon-search", () => ({ SearchAddon: class {} }));

it("says what was found", () => {
  expect(foundText("", 0, 0)).toBe("");
  expect(foundText("fox", -1, 0)).toBe("Nothing found");
  expect(foundText("fox", 11, 12)).toBe("12 of 12");
  expect(foundText("fox", 0, 1)).toBe("1 of 1");
  // xterm.js stops counting there, and then does not know which one it is at.
  expect(foundText("e", -1, 1000)).toBe("1000 or more");
});

function scrolled(found: number) {
  const active = { baseY: 100, viewportY: 100 };
  const term = { buffer: { active }, scrollToBottom: () => { active.viewportY = active.baseY; } };
  const keeper = new BottomKeeper(term);
  search(keeper, () => { active.viewportY = found; });
  return { active, keeper };
}

it("stays at what was found while an agent goes on writing", () => {
  const { active, keeper } = scrolled(40);
  keeper.keep();
  expect(active.viewportY).toBe(40);
});

it("goes on following the agent if what was found is at the end", () => {
  const { active, keeper } = scrolled(100);
  active.baseY = 120;
  keeper.keep();
  expect(active.viewportY).toBe(120);
});
