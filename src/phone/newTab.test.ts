import { expect, it } from "vitest";
import { nameFrom } from "./newTab";

it("names a tab after the first words of its message", () => {
  expect(nameFrom("  Fix the failing login test in the auth module\nand more")).toBe("Fix the failing login test");
  expect(nameFrom("npm test")).toBe("npm test");
  expect(nameFrom("https://example.com/a/very/long/address")).toBe("https://example.com/a/very");
  expect(nameFrom(" \n ")).toBe("");
});
