import type { StateSnapshot, TabDto, WorkspaceDto } from "./types";

export function getActiveWorkspace(state: StateSnapshot): WorkspaceDto | null {
  if (state.workspaces.length === 0) return null;
  if (state.active_workspace_id) {
    const found = state.workspaces.find((w) => w.id === state.active_workspace_id);
    if (found) return found;
  }
  return state.workspaces[0];
}

export function getActiveTab(ws: WorkspaceDto | null): TabDto | null {
  if (!ws || ws.tabs.length === 0) return null;
  if (ws.active_tab_id) {
    const found = ws.tabs.find((t) => t.id === ws.active_tab_id);
    if (found) return found;
  }
  return ws.tabs[0];
}

/** Label shown under each workspace in the vertical sidebar. */
export function getWorkspaceSubtitle(ws: WorkspaceDto): string {
  const active = getActiveTab(ws);
  if (!active) return "No tabs";
  return active.name;
}

export function getAdjacentWorkspaceId(
  state: StateSnapshot,
  delta: -1 | 1,
): string | null {
  if (state.workspaces.length <= 1) return null;
  const active = getActiveWorkspace(state);
  if (!active) return null;
  const idx = state.workspaces.findIndex((w) => w.id === active.id);
  const next = (idx + delta + state.workspaces.length) % state.workspaces.length;
  return state.workspaces[next].id;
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
  for (const ws of state.workspaces) {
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
