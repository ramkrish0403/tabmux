import { describe, expect, it } from "vitest";
import { extractPreviewCandidates, namesAt } from "./paths";

describe("extractPreviewCandidates", () => {
  it("extracts absolute, relative, home, and file:// markdown/html paths", () => {
    const line =
      "Wrote `/tmp/report.html`, ./docs/plan.md:12-20, ~/notes/todo.markdown#L5, and file:///home/user/index.htm.";
    const hits = extractPreviewCandidates(line).map((c) => c.raw);
    expect(hits).toEqual([
      "/tmp/report.html",
      "./docs/plan.md:12-20",
      "~/notes/todo.markdown#L5",
      "file:///home/user/index.htm",
    ]);
  });

  it("extracts repo-relative and bare filenames", () => {
    const line = "See Sync/own_projects/git/tabmux/README.md and AGENTS.md for details.";
    const hits = extractPreviewCandidates(line).map((c) => c.raw);
    expect(hits).toEqual([
      "Sync/own_projects/git/tabmux/README.md",
      "AGENTS.md",
    ]);
  });

  it("ignores http and https URLs", () => {
    const line = "Visit https://example.com/docs/index.html or http://localhost:3000/a.md";
    expect(extractPreviewCandidates(line)).toEqual([]);
  });

  it("ignores non-preview extensions", () => {
    const line = "Edited src/main.rs and package.json";
    expect(extractPreviewCandidates(line)).toEqual([]);
  });
});

describe("namesAt", () => {
  const at = (lines: string[], word: string) => {
    const row = lines.findIndex((line) => line.includes(word));
    return namesAt(lines, row, lines[row]!.indexOf(word));
  };

  it("finds the name at a place, and nothing beside it", () => {
    const lines = ["Wrote docs/plan.md and a.html."];
    expect(at(lines, "plan")).toEqual(["docs/plan.md"]);
    expect(at(lines, "a.html")).toEqual(["a.html"]);
    expect(at(lines, "and")).toEqual([]);
    expect(at(["no names", ""], "names")).toEqual([]);
  });

  it("puts wrapped names together, wherever they are tapped", () => {
    const lines = ["● Wrote docs/specs/2026-12-23-", "  files-design.md for you", "  and more"];
    for (const part of ["docs/", "files"]) {
      expect(at(lines, part)[0]).toBe("docs/specs/2026-12-23-files-design.md");
    }
    // The second line could also be a name of its own.
    expect(at(lines, "files")).toContain("files-design.md");
    expect(at(lines, "Wrote")).toEqual([]);
    const boxed = ["│ /home/a/very/long/  │", "│ name/that/takes-    │", "│ three.html          │"];
    for (const part of ["home", "takes", "three"]) {
      expect(at(boxed, part)[0]).toBe("/home/a/very/long/name/that/takes-three.html");
    }
  });

  it("does not join lines that belong to different things", () => {
    expect(at(["- a.md", "- b.md"], "b.md")).toEqual(["b.md"]);
    expect(at(["a.md", "", "b.md"], "b.md")).toEqual(["b.md"]);
  });
});
