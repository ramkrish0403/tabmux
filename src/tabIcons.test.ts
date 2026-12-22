import { afterEach, expect, it, vi } from "vitest";
import { TabIcons } from "./tabIcons";

afterEach(() => vi.unstubAllGlobals());

function setup() {
  const made: { src: string; onerror?: () => void }[] = [];
  vi.stubGlobal("document", {
    createElement: () => {
      const image = { src: "", setAttribute: vi.fn() };
      made.push(image);
      return image;
    },
  });
  const onBroken = vi.fn();
  return { icons: new TabIcons(onBroken), made, onBroken };
}

it("reuses an image, because a new one is blank for a moment", () => {
  const { icons, made } = setup();
  const first = icons.image("one", "tab", "data:a");
  expect(icons.image("one", "tab", "data:a")).toBe(first);
  expect(icons.image("one", "sidebar", "data:a")).not.toBe(first);
  icons.image("one", "tab", "data:b");
  expect(made[0].src).toBe("data:b");
  icons.prune(new Set());
  expect(icons.image("one", "tab", "data:b")).not.toBe(first);
});

it("gives nothing for an image that cannot be shown", () => {
  const { icons, made, onBroken } = setup();
  icons.image("one", "tab", "data:bad");
  made[0].onerror?.();
  expect(onBroken).toHaveBeenCalledTimes(1);
  expect(icons.image("one", "tab", "data:bad")).toBeNull();
  expect(icons.image("one", "tab", "data:good")).not.toBeNull();
});
