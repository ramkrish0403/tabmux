import type { IBufferLine, ILink, ILinkProvider, Terminal } from "@xterm/xterm";
import { backend } from "./backend";
import { isMacPlatform } from "./state";
import type { ResolvedPreview } from "./types";

export interface PathCandidate {
  raw: string;
  start: number;
  end: number;
}

export interface TerminalTabContext {
  workspaceId: string;
  cwd: string;
}

// Matches absolute, ~/, file://, or relative paths ending in .md/.markdown/.mdx/.html/.htm
// with optional :line[:col] / :line-line or #fragment suffixes.
const PREVIEW_PATH_REGEX =
  /(?:file:\/\/(?:localhost)?)?(?:~\/|\/|\.{1,2}\/|[A-Za-z0-9_@.-]+\/)*[A-Za-z0-9_@.%+-]+\.(?:markdown|mdx|md|html|htm)(?::\d+(?:-\d+)?(?::\d+)?)?(?:#[A-Za-z0-9_.-]+)?/gi;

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

interface CacheEntry {
  resolved: ResolvedPreview | null;
  expiresAt: number;
}

const CACHE_TTL_MS = 4000;

let sharedTooltip: HTMLDivElement | null = null;

function showLinkTooltip(ev: MouseEvent, text: string): void {
  if (!sharedTooltip) {
    sharedTooltip = document.createElement("div");
    sharedTooltip.className = "preview-link-tooltip";
    document.body.appendChild(sharedTooltip);
  }
  sharedTooltip.textContent = text;
  sharedTooltip.style.left = `${Math.min(window.innerWidth - 260, ev.clientX + 12)}px`;
  sharedTooltip.style.top = `${Math.max(8, ev.clientY - 32)}px`;
  sharedTooltip.classList.add("visible");
}

function hideLinkTooltip(): void {
  sharedTooltip?.classList.remove("visible");
}

/**
 * Collect the full unwrapped logical line containing 1-based `bufferLineNumber`,
 * returning its text and per-row column offsets so wrapped paths still highlight
 * and open cleanly.
 */
function readLogicalLine(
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

function offsetToBufferPos(
  offset: number,
  startRow: number,
  rowLengths: number[],
): { x: number; y: number } {
  let remaining = offset;
  for (let i = 0; i < rowLengths.length; i++) {
    const len = rowLengths[i];
    if (remaining < len || i === rowLengths.length - 1) {
      return { x: remaining + 1, y: startRow + i };
    }
    remaining -= len;
  }
  return { x: 1, y: startRow };
}

export function registerPreviewLinkProvider(
  term: Terminal,
  getContext: () => TerminalTabContext | null,
  onOpen: (ctx: TerminalTabContext, resolved: ResolvedPreview) => void,
): void {
  const cache = new Map<string, CacheEntry>();
  const isMac = isMacPlatform();
  const hintKey = isMac ? "⌘+Click" : "Ctrl+Click";

  const provider: ILinkProvider = {
    provideLinks(bufferLineNumber: number, callback: (links: ILink[] | undefined) => void): void {
      const ctx = getContext();
      if (!ctx) {
        callback(undefined);
        return;
      }

      const logical = readLogicalLine(term, bufferLineNumber);
      if (!logical || !logical.text) {
        callback(undefined);
        return;
      }

      const candidates = extractPreviewCandidates(logical.text);
      if (candidates.length === 0) {
        callback(undefined);
        return;
      }

      const now = Date.now();
      const missing: string[] = [];
      const seenMissing = new Set<string>();
      for (const c of candidates) {
        const key = `${ctx.cwd}\0${c.raw}`;
        const hit = cache.get(key);
        if (!hit || hit.expiresAt < now) {
          if (!seenMissing.has(c.raw)) {
            seenMissing.add(c.raw);
            missing.push(c.raw);
          }
        }
      }

      const buildLinks = (): ILink[] => {
        const links: ILink[] = [];
        for (const c of candidates) {
          const hit = cache.get(`${ctx.cwd}\0${c.raw}`)?.resolved;
          if (!hit) continue;

          const startPos = offsetToBufferPos(c.start, logical.startRow, logical.rowLengths);
          const endPos = offsetToBufferPos(c.end - 1, logical.startRow, logical.rowLengths);
          if (bufferLineNumber < startPos.y || bufferLineNumber > endPos.y) {
            continue;
          }

          links.push({
            range: { start: startPos, end: endPos },
            text: c.raw,
            decorations: { pointerCursor: true, underline: true },
            hover(ev: MouseEvent) {
              showLinkTooltip(ev, `${hintKey} to preview ${hit.file_name}`);
            },
            leave() {
              hideLinkTooltip();
            },
            activate(ev: MouseEvent) {
              const modPressed = isMac ? ev.metaKey : ev.ctrlKey;
              if (!modPressed) return;
              hideLinkTooltip();
              onOpen(ctx, hit);
            },
          });
        }
        return links;
      };

      if (missing.length === 0) {
        const links = buildLinks();
        callback(links.length > 0 ? links : undefined);
        return;
      }

      void backend
        .resolvePreviewPaths(ctx.cwd, missing)
        .then((resolvedList) => {
          const byRaw = new Map<string, ResolvedPreview>();
          for (const item of resolvedList) {
            byRaw.set(item.raw, item);
          }
          const expiresAt = Date.now() + CACHE_TTL_MS;
          for (const raw of missing) {
            cache.set(`${ctx.cwd}\0${raw}`, {
              resolved: byRaw.get(raw) ?? null,
              expiresAt,
            });
          }
          const links = buildLinks();
          callback(links.length > 0 ? links : undefined);
        })
        .catch(() => {
          callback(undefined);
        });
    },
  };

  term.registerLinkProvider(provider);
}
