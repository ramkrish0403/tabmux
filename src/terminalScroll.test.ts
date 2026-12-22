import { expect, it, vi } from "vitest";
import { BottomKeeper, jumpKeys } from "./terminalScroll";

function terminal() {
  const active = { type: "normal", baseY: 100, viewportY: 100 };
  const scrollToBottom = vi.fn(() => { active.viewportY = active.baseY; });
  return { active, scrollToBottom, keeper: new BottomKeeper({ buffer: { active }, scrollToBottom }) };
}

it("goes back to the bottom after a scroll nobody made", () => {
  const { active, keeper } = terminal();
  active.viewportY = 0;
  keeper.scrolled(5000);
  expect(active.viewportY).toBe(100);
  active.viewportY = 3;
  keeper.keep();
  expect(active.viewportY).toBe(100);
});

it("stays where the user scrolled, until they return to the bottom", () => {
  const { active, scrollToBottom, keeper } = terminal();
  keeper.userActed(1000);
  active.viewportY = 40;
  keeper.scrolled(1050);
  keeper.scrolled(9000);
  keeper.keep();
  expect(active.viewportY).toBe(40);
  expect(scrollToBottom).not.toHaveBeenCalled();
  active.viewportY = 100;
  keeper.scrolled(9500);
  active.viewportY = 0;
  keeper.keep();
  expect(active.viewportY).toBe(100);
});

it("counts everything while the mouse button is held as the user's", () => {
  const { active, keeper } = terminal();
  keeper.press();
  active.viewportY = 10;
  keeper.scrolled(60000);
  expect(active.viewportY).toBe(10);
});

it("types the keys each kind of full-screen program understands", () => {
  const agent = { mouseTrackingMode: "any", applicationCursorKeysMode: false } as const;
  const less = { mouseTrackingMode: "none", applicationCursorKeysMode: true } as const;
  const plain = { mouseTrackingMode: "none", applicationCursorKeysMode: false } as const;
  expect([jumpKeys("top", agent), jumpKeys("bottom", agent)]).toEqual(["\x1b[1;5H", "\x1b[1;5F"]);
  expect([jumpKeys("top", less), jumpKeys("bottom", less)]).toEqual(["\x1bOH", "\x1bOF"]);
  expect([jumpKeys("top", plain), jumpKeys("bottom", plain)]).toEqual(["\x1b[H", "\x1b[F"]);
});
