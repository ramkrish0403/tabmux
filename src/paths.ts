import type { IBufferLine, Terminal } from "@xterm/xterm";

/** Names of files in the output of terminals. */
export interface PathCandidate {
  raw: string;
  start: number;
  end: number;
}

// Matches absolute, ~/, file://, or relative paths ending in .md/.markdown/.mdx/.html/.htm
// with optional :line[:col] / :line-line or #fragment suffixes.
const PREVIEW_PATH_REGEX =
  /(?:file:\/\/(?:localhost)?)?(?:~\/|\/|\.{1,2}\/|[A-Za-z0-9_@.-]+\/)*[A-Za-z0-9_@.%+-]+\.(?:markdown|mdx|md|html|htm)(?::\d+(?:-\d+)?(?::\d+)?)?(?:#[A-Za-z0-9_.-]+)?/gi;

/** A name takes at most this many lines when a program wraps it. */
const MAX_WRAPPED = 4;

/**
 * Extract candidate `.md`/`.html` file paths from a logical line of terminal output.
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

/** The names that a place in the text can belong to, the most likely one first. Programs
 * wrap long names themselves, so words that lines end and begin with are tried together. */
export function namesAt(lines: string[], row: number, column: number): string[] {
  const words = lines.map((line) => {
    const start = line.search(/[^\s│┃|]/);
    const text = line.replace(/[\s│┃|]+$/, "").slice(Math.max(0, start));
    return { text, start: Math.max(0, start) };
  });
  const isWord = (at: number) => words[at] !== undefined && words[at].text !== "" && !/\s/.test(words[at].text);
  const names: string[] = [];
  const add = (text: string, place: number) => {
    for (const { raw, start, end } of extractPreviewCandidates(text)) {
      if (start <= place && place < end && !names.includes(raw)) names.push(raw);
    }
  };
  // Every run of lines around this one that a single name can fill.
  const runs: [number, number][] = [];
  for (let first = row; first >= 0 && first > row - MAX_WRAPPED; first--) {
    for (let last = row; last < lines.length && last < first + MAX_WRAPPED; last++) runs.push([first, last]);
    if (first !== row && !isWord(first)) break;
  }
  for (const [first, last] of runs) {
    let text = "";
    let place = -1;
    let fits = true;
    for (let at = first; at <= last; at++) {
      const line = words[at]!;
      // Lines between the first and the last consist of nothing but the name.
      if (at !== first && at !== last && !isWord(at)) fits = false;
      if (line.text === "" && first !== last) fits = false;
      if (at === row) place = text.length + column - line.start;
      text += line.text;
    }
    if (fits && place >= 0) add(text, place);
  }
  // The longest is the most complete one.
  return names.sort((a, b) => b.length - a.length);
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
