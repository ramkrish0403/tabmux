import { describe, expect, it } from "vitest";
import { find, type Place } from "./goTo";

const place = (kind: Place["kind"], text: string, words = "", rank = 0): Place => ({ id: text, kind, text, words, rank, open: () => {} });
const all = [
  place("tab", "shell", "Notes linux"),
  place("tab", "Apple Pay", "Shop linux Claude Code", 4),
  place("tab", "Widget", "iOS app macbook Claude Code"),
  place("file", "checkout.md", "docs/checkout.md Shop linux"),
  place("command", "New workspace"),
  place("command", "Hide the list"),
];
const texts = (query: string) => find(query, all).map((p) => p.text);

describe("finding a place", () => {
  it("shows tabs and commands before anything is typed, the most urgent first", () => {
    expect(texts("")).toEqual(["Apple Pay", "shell", "Widget", "New workspace", "Hide the list"]);
  });

  it("finds every word, in any order, in names, workspaces and computers", () => {
    expect(texts("claude mac")).toEqual(["Widget"]);
    expect(texts("SHOP")).toEqual(["Apple Pay", "checkout.md"]);
    expect(texts("new")).toEqual(["New workspace"]);
    expect(texts("nothing like it")).toEqual([]);
  });

  it("prefers names that start with what was typed", () => {
    const tabs = [place("tab", "old tests", ""), place("tab", "x", "tests"), place("tab", "Tests", "")];
    expect(find("te", tabs).map((p) => p.text)).toEqual(["Tests", "old tests", "x"]);
  });

  it("does not list more than fits", () => {
    const many = Array.from({ length: 40 }, (_, i) => place("tab", `tab ${i}`));
    expect(find("tab", many)).toHaveLength(8);
    expect(find("", many)).toHaveLength(6);
  });
});
