import { describe, expect, it } from "vitest";
import { extractPreviewCandidates } from "./pathLinks";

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
