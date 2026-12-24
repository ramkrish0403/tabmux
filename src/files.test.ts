import { describe, expect, it } from "vitest";
import { fileGroups } from "./files";
import type { ListedFile } from "./types";

const file = (name: string, opened?: boolean): ListedFile => ({ path: `/${name}`, name, folder: "~", kind: "markdown", modified_ms: 0, opened });

describe("the list of files", () => {
  it("shows those opened last on top", () => {
    const [a, b, c] = [file("a", true), file("b", true), file("c")];
    expect(fileGroups([a, b, c])).toEqual([["Opened last", [a, b]], ["Newest first", [c]]]);
  });

  it("leaves out an empty part", () => {
    expect(fileGroups([file("c")]).map(([title]) => title)).toEqual(["Newest first"]);
    expect(fileGroups([file("a", true)]).map(([title]) => title)).toEqual(["Opened last"]);
    expect(fileGroups([])).toEqual([]);
  });
});
