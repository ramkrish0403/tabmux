import type { ILink, ILinkProvider, Terminal } from "@xterm/xterm";
import { backend } from "./backend";
import { extractPreviewCandidates, readLogicalLine } from "./paths";
import { isMacPlatform } from "./state";
import type { ResolvedPreview } from "./types";

export interface TerminalTabContext {
  workspaceId: string;
  cwd: string;
  /** The laptop the tab is on, unless it is this one. */
  laptopId: string | null;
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
        .resolvePreviewPaths(ctx.cwd, missing, ctx.laptopId)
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
