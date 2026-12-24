import { describe, expect, it } from "vitest";
import { headsFor, rowText, telling, waiting } from "./attention";
import type { Attention, StateSnapshot, TabDto } from "./types";

const tab = (id: string, reason?: Attention["reason"], more: Partial<TabDto> = {}): TabDto => ({
  id,
  name: id,
  cwd: "/tmp",
  attention: reason ? { reason, message: `about ${id}`, since_ms: 1000 } : null,
  ...more,
});

const state: StateSnapshot = {
  active_workspace_id: "here",
  workspaces: [
    { id: "here", name: "here", active_tab_id: "viewed", tabs: [tab("viewed", "question", { working: true }), tab("a", "finished"), tab("b")] },
    {
      id: "there",
      name: "there",
      active_tab_id: "c",
      tabs: [tab("c", "finished"), tab("d", "permission"), tab("e", undefined, { working: true }), tab("f", "error"), tab("g", "sign_in")],
    },
    { id: "quiet", name: "quiet", active_tab_id: "h", tabs: [tab("i"), tab("h")] },
  ],
};
const ids = (tabs: TabDto[]) => tabs.map((t) => t.id);

describe("which tabs have something to tell", () => {
  it("leaves out the tab on screen, but not the selected tab of another workspace", () => {
    expect(ids(telling(state, state.workspaces[0]))).toEqual(["a"]);
    expect(ids(telling(state, state.workspaces[1]))).toContain("c");
    expect(telling(state, state.workspaces[2])).toEqual([]);
  });

  it("puts what waits for the user first, then what failed, what is finished and what goes on", () => {
    expect(ids(telling(state, state.workspaces[1]))).toEqual(["d", "g", "f", "c", "e"]);
  });

  it("shows that the tab on screen is at work", () => {
    const busy = { ...state, workspaces: [{ ...state.workspaces[0], tabs: [tab("viewed", undefined, { working: true })] }] };
    expect(ids(telling(busy, busy.workspaces[0]))).toEqual(["viewed"]);
  });

  it("works with a daemon that knows nothing about it", () => {
    const old: StateSnapshot = { workspaces: [{ id: "w", name: "w", tabs: [{ id: "t", name: "t", cwd: "/" }] }] };
    expect(telling(old, old.workspaces[0])).toEqual([]);
    expect(waiting(old)).toEqual([]);
  });
});

describe("who waits for the user", () => {
  it("goes through all computers, the most urgent first, and leaves out what is at work", () => {
    const far: StateSnapshot = {
      ...state,
      laptops: [{ id: "mac", name: "mac", status: "open", workspaces: [{ id: "mac/w", name: "w", tabs: [tab("mac/x", "waiting")] }] }],
    };
    expect(waiting(far).map((w) => [w.ws.name, w.tab.id])).toEqual([
      ["there", "d"], ["there", "g"], ["w", "mac/x"], ["there", "f"], ["here", "a"], ["there", "c"],
    ]);
  });
});

describe("the second line of a workspace", () => {
  const line = (n: number) => {
    const { tab, state: is, text } = rowText(state, state.workspaces[n]);
    return [tab?.id, is, text];
  };

  it("says the most urgent thing, or names the selected tab", () => {
    expect(line(0)).toEqual(["a", "done", "about a"]);
    expect(line(1)).toEqual(["d", "needs", "Needs permission"]);
    expect(line(2)).toEqual(["h", null, "h"]);
    expect(rowText(state, { id: "x", name: "x", tabs: [] })).toEqual({ tab: null, state: null, text: "No tabs" });
  });
});

describe("moving from a workspace to its card", () => {
  const card = { left: 200, top: 100, bottom: 300 };

  it("knows a way that leads to the card, also across other workspaces", () => {
    expect(headsFor({ x: 100, y: 110 }, { x: 110, y: 110 }, card)).toBe(true);
    expect(headsFor({ x: 100, y: 110 }, { x: 110, y: 125 }, card)).toBe(true);
  });

  it("takes moving along the list for a move to another workspace", () => {
    expect(headsFor({ x: 100, y: 110 }, { x: 100, y: 130 }, card)).toBe(false);
    expect(headsFor({ x: 100, y: 110 }, { x: 102, y: 130 }, card)).toBe(false);
    expect(headsFor({ x: 110, y: 110 }, { x: 100, y: 112 }, card)).toBe(false);
  });
});
