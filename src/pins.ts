import { allWorkspaces } from "./state";
import type { StateSnapshot, TabDto, WorkspaceDto } from "./types";

/** The order is a number in each tab: when it was pinned, in microseconds, or something
 * between those of its neighbours. */
interface Pin {
  id: string;
  pinned?: number | null;
}

/** How far apart they are if nothing else decides it: a minute. */
const GAP = 60_000_000;

/** The pinned ones of these, in the order of the list. */
export function sortPins<T extends Pin>(tabs: readonly T[]): T[] {
  const pinned = tabs.filter((tab) => tab.pinned != null);
  return pinned.sort((a, b) => a.pinned! - b.pinned! || (a.id < b.id ? -1 : 1));
}

/** The pinned tabs of all computers. */
export function pinnedTabs(state: StateSnapshot): { ws: WorkspaceDto; tab: TabDto }[] {
  const all = allWorkspaces(state).flatMap((ws) => ws.tabs.map((tab) => ({ ...tab, at: { ws, tab } })));
  return sortPins(all).map(({ at }) => at);
}

/** What to change so that a tab comes to this place among the other pinned ones. These are
 * more than one only if there is no room left between two. */
export function pinAt(others: readonly Pin[], id: string, place: number, nowMs: number): { id: string; rank: number }[] {
  const before = others[place - 1]?.pinned;
  const after = others[place]?.pinned;
  if (after == null) return [{ id, rank: Math.max(nowMs * 1000, before == null ? 0 : before + GAP) }];
  const low = before ?? Math.max(-1, after - 2 * GAP);
  const middle = Math.floor((low + after) / 2);
  if (middle > low) return [{ id, rank: middle }];
  let last = low + GAP;
  const changes = [{ id, rank: last }];
  for (const next of others.slice(place)) {
    if (next.pinned! > last) break;
    last += GAP;
    changes.push({ id: next.id, rank: last });
  }
  return changes;
}
