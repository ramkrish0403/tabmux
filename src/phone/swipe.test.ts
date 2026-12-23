import { expect, it } from "vitest";
import { isSideways, swipedTo } from "./swipe";

it("tells a swipe to the side from scrolling", () => {
  expect(isSideways(-30, 5)).toBe(true);
  expect(isSideways(12, -14)).toBe(false);
  expect(isSideways(20, 12)).toBe(false);
});

it("changes the workspace after a long or a fast swipe", () => {
  expect(swipedTo(-100, 0)).toBe(1);
  expect(swipedTo(100, 0)).toBe(-1);
  expect(swipedTo(-50, -0.1)).toBe(0);
  expect(swipedTo(-50, -1)).toBe(1);
  // Pulled back at the end.
  expect(swipedTo(-50, 1)).toBe(0);
  expect(swipedTo(-100, 1)).toBe(0);
  expect(swipedTo(-15, -2)).toBe(0);
});
