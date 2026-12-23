import type { IBufferLine, Terminal } from "@xterm/xterm";
import type { PreviewKind } from "./previewKinds";

/** Names of files in the output of terminals. */
export interface PathCandidate {
  raw: string;
  start: number;
  end: number;
}

const PAGES = "html|htm";
// The same as in `classify_preview_extension` in `crates/tabmux-protocol/src/files.rs`.
const IMAGES = "png|jpg|jpeg|gif|webp|avif|svg|bmp";

// Matches absolute, ~/, file://, or relative paths of files that can be previewed, with
// optional :line[:col] / :line-line or #fragment suffixes. Each part of a path must match in
// one way only. Otherwise a long path that is none of these takes forever.
const PREVIEW_PATH_REGEX = new RegExp(
  String.raw`(?:file:\/\/(?:localhost)?)?(?:~\/|\/|[A-Za-z0-9_@.-]+\/)*[A-Za-z0-9_@.%+-]+` +
    String.raw`\.(?:markdown|mdx|md|${PAGES}|${IMAGES})(?::\d+(?:-\d+)?(?::\d+)?)?(?:#[A-Za-z0-9_.-]+)?`,
  "gi",
);

/** Judged by its name. What is neither a page nor an image is text. */
export function fileKindOf(name: string): PreviewKind {
  const extension = /\.([^.]*)$/.exec(name)?.[1]?.toLowerCase() ?? "";
  if (PAGES.split("|").includes(extension)) return "html";
  return IMAGES.split("|").includes(extension) ? "image" : "markdown";
}

/** A name takes at most this many lines when a program wraps it. */
const MAX_WRAPPED = 4;

/**
 * Extract candidate paths of files to preview from a logical line of terminal output.
 * Excludes `http://` and `https://` URLs so WebLinksAddon handles web links.
 */
export function extractPreviewCandidates(text: string): PathCandidate[] {
  const results: PathCandidate[] = [];
  PREVIEW_PATH_REGEX.lastIndex = 0;

  let match: RegExpExecArray | null;
  while ((match = PREVIEW_PATH_REGEX.exec(text)) !== null) {
    const raw = match[0];
    const start = match.index;
    const end = start + raw.length;

    // Skip protocol-relative URLs (//host/...) and http(s):// URLs
    if (raw.startsWith("//")) {
      continue;
    }
    const before = text.slice(Math.max(0, start - 64), start);
    if (/https?:(?:\/\/[^\s"'`<>()[\]]*)?$/i.test(before)) {
      continue;
    }

    // Skip if glued directly after an alphanumeric or email `@` (e.g. user@domain.md)
    if (start > 0 && /[A-Za-z0-9@]/.test(text[start - 1])) {
      continue;
    }

    // Skip if followed immediately by another identifier character or slash
    if (end < text.length && /[A-Za-z0-9_/]/.test(text[end])) {
      continue;
    }

    results.push({ raw, start, end });
  }

  return results;
}

/** A name on the screen, and where its pieces are. */
export interface FoundName {
  name: string;
  parts: { row: number; start: number; end: number }[];
}

/** All names in these lines. Programs wrap long names themselves, so the words that lines
 * end and begin with are tried together. Not everything found this way is a name. */
export function findNames(lines: string[]): FoundName[] {
  const texts = lines.map((line) => {
    const start = Math.max(0, line.search(/[^\s│┃|]/));
    return { start, text: line.replace(/[\s│┃|]+$/, "").slice(start) };
  });
  const found: FoundName[] = [];
  for (let first = 0; first < texts.length; first++) {
    let joined = "";
    const pieces: { row: number; from: number }[] = [];
    for (let row = first; row < Math.min(texts.length, first + MAX_WRAPPED); row++) {
      const { text } = texts[row]!;
      if (!text) break;
      pieces.push({ row, from: joined.length });
      joined += text;
      for (const { raw, start, end } of extractPreviewCandidates(joined)) {
        // The others were found with fewer lines, or will be.
        if (end <= pieces.at(-1)!.from || start >= texts[first]!.text.length) continue;
        const parts = pieces.map(({ row: at, from }) => {
          const { start: indent, text: { length } } = texts[at]!;
          return {
            row: at,
            start: indent + Math.max(0, start - from),
            end: indent + Math.min(length, end - from),
          };
        });
        found.push({ name: raw, parts });
      }
      // Between the first and the last line there is nothing but the name.
      if (row !== first && /\s/.test(text)) break;
    }
  }
  return found;
}

/**
 * Collect the full unwrapped logical line containing 1-based `bufferLineNumber`,
 * returning its text and per-row column offsets so wrapped paths still highlight
 * and open cleanly.
 */
export function readLogicalLine(
  term: Terminal,
  bufferLineNumber: number,
): { text: string; startRow: number; rowLengths: number[] } | null {
  const buf = term.buffer.active;
  const zeroRow = bufferLineNumber - 1;
  const line = buf.getLine(zeroRow);
  if (!line) return null;

  // Walk upward to the start of the wrapped sequence.
  let start = zeroRow;
  while (start > 0) {
    const cur = buf.getLine(start);
    if (!cur || !cur.isWrapped) break;
    start--;
  }

  // Walk downward while subsequent rows are wrapped continuations.
  const rows: IBufferLine[] = [];
  let r = start;
  while (r < buf.length) {
    const cur = buf.getLine(r);
    if (!cur) break;
    if (r > start && !cur.isWrapped) break;
    rows.push(cur);
    r++;
  }

  const rowLengths: number[] = [];
  let text = "";
  for (let idx = 0; idx < rows.length; idx++) {
    const isLast = idx === rows.length - 1;
    // Trim right whitespace ONLY on the final row so wrapped rows preserve exact widths.
    const segment = rows[idx].translateToString(isLast);
    rowLengths.push(segment.length);
    text += segment;
  }

  return { text, startRow: start + 1, rowLengths };
}
