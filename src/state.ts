import type { LaptopDto, StateSnapshot, TabDto, WorkspaceDto } from "./types";

/** IDs of what is on another laptop start with that laptop. */
export function isFar(id: string): boolean {
  return id.includes("/");
}

/** The laptop in such an ID, or null for this one. */
export function laptopIdOf(id: string): string | null {
  return isFar(id) ? id.slice(0, id.indexOf("/")) : null;
}

/** The own workspaces and then those of the other laptops, as in the sidebar. */
export function allWorkspaces(state: StateSnapshot, folded?: ReadonlySet<string>): WorkspaceDto[] {
  const laptops = (state.laptops ?? []).filter((laptop) => !folded?.has(laptop.id));
  return [...state.workspaces, ...laptops.flatMap((laptop) => laptop.workspaces)];
}

/** The laptop a workspace is on, or null for this one. */
export function laptopOf(state: StateSnapshot, workspaceId: string): LaptopDto | null {
  return state.laptops?.find((l) => l.workspaces.some((ws) => ws.id === workspaceId)) ?? null;
}

export function getActiveWorkspace(state: StateSnapshot): WorkspaceDto | null {
  const active = allWorkspaces(state).find((ws) => ws.id === state.active_workspace_id);
  return active ?? state.workspaces[0] ?? null;
}

export function getActiveTab(ws: WorkspaceDto | null): TabDto | null {
  if (!ws || ws.tabs.length === 0) return null;
  if (ws.active_tab_id) {
    const found = ws.tabs.find((t) => t.id === ws.active_tab_id);
    if (found) return found;
  }
  return ws.tabs[0];
}

/** Whether nothing can be done there at the moment. */
export function isAwayFrom(laptop: LaptopDto): boolean {
  return laptop.status !== "open";
}

/** Whether the tabs of a workspace can be pinned and moved now. */
export function canArrange(state: StateSnapshot, workspaceId: string): boolean {
  const laptop = laptopOf(state, workspaceId);
  if (laptop) return laptop.arranges_tabs === true && !isAwayFrom(laptop);
  return state.supports_arranging_tabs === true;
}

/** The name of a tab and where it is, for when the mouse rests on it. */
export function fullName(tab: TabDto, ...more: (string | false | null | undefined)[]): string {
  const place = tab.browser?.url ?? tab.file_path ?? shortPath(tab.cwd);
  return [...new Set([tab.name, place, ...more])].filter(Boolean).join("\n");
}

/** A folder as people write it, on whichever computer it is. */
export function shortPath(path: string): string {
  return path.replace(/^(\/home\/[^/]+|\/Users\/[^/]+|\/root)(?=\/|$)/, "~");
}

export function getAdjacentWorkspaceId(
  state: StateSnapshot,
  delta: -1 | 1,
  folded?: ReadonlySet<string>,
): string | null {
  const active = getActiveWorkspace(state);
  const listed = allWorkspaces(state, folded);
  // One that is folded away is left past the end of its list.
  const at = listed.findIndex((ws) => ws.id === active?.id);
  const from = at < 0 && delta < 0 ? listed.length : at < 0 ? -1 : at;
  const next = listed[(from + delta + listed.length) % listed.length];
  return next && next.id !== active?.id ? next.id : null;
}

export function getAdjacentTabId(ws: WorkspaceDto | null, delta: -1 | 1): string | null {
  if (!ws || ws.tabs.length <= 1) return null;
  const active = getActiveTab(ws);
  if (!active) return null;
  const idx = ws.tabs.findIndex((t) => t.id === active.id);
  const next = (idx + delta + ws.tabs.length) % ws.tabs.length;
  return ws.tabs[next].id;
}

export function collectAllTabIds(state: StateSnapshot): Set<string> {
  const ids = new Set<string>();
  for (const ws of allWorkspaces(state)) {
    for (const tab of ws.tabs) {
      ids.add(tab.id);
    }
  }
  return ids;
}

/** Where a link clicked in a terminal opens. A daemon from before browser tabs
 * drops the connection when asked for one, which would close the window. */
export function linkTarget(state: StateSnapshot, available: boolean): "tab" | "external" {
  return state.supports_browser_tabs && available ? "tab" : "external";
}

export function isMacPlatform(navigatorPlatform?: string): boolean {
  const plat = (
    navigatorPlatform ??
    (typeof navigator !== "undefined" ? navigator.platform : "")
  ).toLowerCase();
  return plat.includes("mac");
}

/**
 * Compute the target viewportY line to preserve scroll position after a terminal resize/reflow.
 * Returns null when the viewport was anchored at the bottom (caller should scrollToBottom).
 */
export function computePreservedScrollLine(
  prevViewportY: number,
  prevBaseY: number,
  newBaseY: number,
): number | null {
  const linesFromBottom = Math.max(0, prevBaseY - prevViewportY);
  if (linesFromBottom <= 1) {
    return null;
  }
  return Math.max(0, newBaseY - linesFromBottom);
}
