import { describe, expect, it } from "vitest";
import { extractPreviewCandidates, fileKindOf, findNames } from "./paths";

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

  it("extracts images", () => {
    const line = "Saved shots/home@2x.png, ./b.JPEG and /tmp/chart.svg";
    const hits = extractPreviewCandidates(line).map((c) => c.raw);
    expect(hits).toEqual(["shots/home@2x.png", "./b.JPEG", "/tmp/chart.svg"]);
  });

  it("ignores non-preview extensions", () => {
    const line = "Edited src/main.rs, a.pngx and package.json";
    expect(extractPreviewCandidates(line)).toEqual([]);
  });
});

describe("findNames", () => {
  const names = (lines: string[]) => findNames(lines).map(({ name }) => name);

  it("finds names and where they are", () => {
    expect(findNames(["● Wrote docs/plan.md and a.html."])).toEqual([
      { name: "docs/plan.md", parts: [{ row: 0, start: 8, end: 20 }] },
      { name: "a.html", parts: [{ row: 0, start: 25, end: 31 }] },
    ]);
    expect(names(["no names", "", "https://example.com/a.html"])).toEqual([]);
  });

  it("puts wrapped names together", () => {
    const wrapped = findNames(["● Wrote docs/specs/2026-12-23-", "  files-design.md for you", "  and more"]);
    expect(wrapped[0]).toEqual({
      name: "docs/specs/2026-12-23-files-design.md",
      parts: [{ row: 0, start: 8, end: 30 }, { row: 1, start: 2, end: 17 }],
    });
    // The second line could also be a name of its own.
    expect(wrapped.map(({ name }) => name)).toEqual(["docs/specs/2026-12-23-files-design.md", "files-design.md"]);
    const boxed = ["│ /home/a/very/long/  │", "│ name/that/takes-    │", "│ three.html          │"];
    expect(names(boxed)).toContain("/home/a/very/long/name/that/takes-three.html");
  });

  it("does not join lines that belong to different things", () => {
    expect(names(["- a.md", "- b.md"])).toEqual(["a.md", "b.md"]);
    expect(names(["a.md", "", "b.md"])).toEqual(["a.md", "b.md"]);
    expect(names(["one/", "two words", "three.md"])).toEqual(["wordsthree.md", "three.md"]);
  });
});

it("is quick with long ways up", () => {
  for (const way of ["../", "./", "~/", "a/"]) {
    const started = performance.now();
    expect(findNames([`cat ${way.repeat(60)}etc/passwd`])).toEqual([]);
    expect(performance.now() - started).toBeLessThan(200);
  }
  expect(findNames(["see ../../docs/a.md and ./b.html"]).map(({ name }) => name)).toEqual(["../../docs/a.md", "./b.html"]);
});

it("tells what a file is by its name", () => {
  expect(["a.md", "a.HTM", "b.png", "c.JPG", "png"].map(fileKindOf)).toEqual(["markdown", "html", "image", "image", "markdown"]);
});
