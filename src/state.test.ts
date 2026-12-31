import { describe, expect, it } from "vitest";
import {
  allWorkspaces,
  canArrange,
  collectAllTabIds,
  computePreservedScrollLine,
  fullName,
  getActiveTab,
  getActiveWorkspace,
  getAdjacentTabId,
  getAdjacentWorkspaceId,
  isMacPlatform,
  laptopIdOf,
  laptopOf,
  linkTarget,
  shortPath,
} from "./state";
import type { StateSnapshot } from "./types";

const sampleState: StateSnapshot = {
  active_workspace_id: "ws-2",
  workspaces: [
    {
      id: "ws-1",
      name: "Backend",
      active_tab_id: "t-2",
      tabs: [
        { id: "t-1", name: "shell", cwd: "/tmp" },
        { id: "t-2", name: "claude", cwd: "/tmp", agent: { tool: "claude" } },
      ],
    },
    {
      id: "ws-2",
      name: "Frontend",
      active_tab_id: "t-3",
      tabs: [{ id: "t-3", name: "dev-server", cwd: "/tmp" }],
    },
  ],
};

describe("workspace & tab state helpers", () => {
  it("resolves the active workspace and its active tab", () => {
    const activeWs = getActiveWorkspace(sampleState);
    expect(activeWs?.name).toBe("Frontend");
    expect(getActiveTab(activeWs)?.name).toBe("dev-server");
  });

  it("writes folders as people do, on Linux and on a Mac", () => {
    expect(shortPath("/home/sam/dev/shop")).toBe("~/dev/shop");
    expect(shortPath("/Users/sam")).toBe("~");
    expect(shortPath("/root/x")).toBe("~/x");
    expect(shortPath("/srv/home/sam")).toBe("/srv/home/sam");
    expect(shortPath("/rooted")).toBe("/rooted");
  });

  it("says the whole name of a tab and where it is", () => {
    const tab = { id: "t", name: "Checkout", cwd: "/home/sam/dev/shop" };
    expect(fullName(tab)).toBe("Checkout\n~/dev/shop");
    expect(fullName(tab, false, "Profile: Work", null)).toBe("Checkout\n~/dev/shop\nProfile: Work");
    const file = { ...tab, name: "/srv/a.md", file_path: "/srv/a.md" };
    expect(fullName(file)).toBe("/srv/a.md");
    const browser = { requested_url: "", url: "https://example.com/", profile_id: "default", renamed: false };
    expect(fullName({ ...tab, browser })).toBe("Checkout\nhttps://example.com/");
  });

  it("moves tabs only where the daemon can", () => {
    expect(canArrange(sampleState, "ws-1")).toBe(false);
    const laptop = { id: "mac", name: "macbook", status: "open" as const, workspaces: [{ id: "mac/ws", name: "iOS", tabs: [] }] };
    const state = { ...sampleState, supports_arranging_tabs: true, laptops: [laptop] };
    expect(canArrange(state, "ws-1")).toBe(true);
    expect(canArrange(state, "mac/ws")).toBe(false);
    const newer = { ...laptop, arranges_tabs: true };
    expect(canArrange({ ...sampleState, laptops: [newer] }, "mac/ws")).toBe(true);
    expect(canArrange({ ...sampleState, laptops: [{ ...newer, status: "asleep" }] }, "mac/ws")).toBe(false);
  });

  it("wraps workspace and tab cycling cleanly", () => {
    expect(getAdjacentWorkspaceId(sampleState, 1)).toBe("ws-1");
    expect(getAdjacentWorkspaceId(sampleState, -1)).toBe("ws-1");
    expect(getAdjacentTabId(sampleState.workspaces[0], 1)).toBe("t-1");
    expect(getAdjacentTabId(sampleState.workspaces[0], -1)).toBe("t-1");
    expect(getAdjacentTabId(sampleState.workspaces[1], 1)).toBeNull();
  });

  it("collects all live tab IDs across workspaces", () => {
    expect(collectAllTabIds(sampleState)).toEqual(new Set(["t-1", "t-2", "t-3"]));
  });

  it("detects macOS vs Linux platforms", () => {
    expect(isMacPlatform("MacIntel")).toBe(true);
    expect(isMacPlatform("Linux x86_64")).toBe(false);
  });

  it("preserves scroll position across terminal reflows", () => {
    // Anchored at bottom -> stay at bottom
    expect(computePreservedScrollLine(120, 120, 145)).toBeNull();
    expect(computePreservedScrollLine(119, 120, 145)).toBeNull();
    // Scrolled 25 lines up -> stay 25 lines from bottom after reflow
    expect(computePreservedScrollLine(95, 120, 145)).toBe(120);
    // Clamps cleanly to 0 if new scrollback is shorter than prior offset
    expect(computePreservedScrollLine(10, 100, 30)).toBe(0);
  });
});

describe("linkTarget", () => {
  const supported = { ...sampleState, supports_browser_tabs: true };

  it("opens links in a tab only when the daemon and the window can", () => {
    expect(linkTarget(supported, true)).toBe("tab");
  });

  it("keeps using the default browser with a daemon from before the update", () => {
    // Such a daemon drops the connection on requests it does not know.
    expect(linkTarget(sampleState, true)).toBe("external");
    expect(linkTarget({ ...sampleState, supports_browser_tabs: false }, true)).toBe("external");
  });

  it("uses the default browser when pages cannot be shown here", () => {
    expect(linkTarget(supported, false)).toBe("external");
  });
});

describe("other laptops", () => {
  const far = (id: string, name: string) => ({ id: `mac/${id}`, name, tabs: [{ id: `mac/${id}-t`, name: "shell", cwd: "/" }] });
  const state: StateSnapshot = {
    ...sampleState,
    laptops: [
      { id: "mac", name: "macbook", status: "open", workspaces: [far("a", "widget"), far("b", "dotfiles")] },
      { id: "old", name: "old", status: "found", workspaces: [] },
    ],
  };

  it("lists their workspaces after the own ones, unless they are folded away", () => {
    const names = (folded?: Set<string>) => allWorkspaces(state, folded).map((ws) => ws.name);
    expect(names()).toEqual(["Backend", "Frontend", "widget", "dotfiles"]);
    expect(names(new Set(["mac"]))).toEqual(["Backend", "Frontend"]);
    expect(allWorkspaces(sampleState)).toEqual(sampleState.workspaces);
  });

  it("knows where a workspace is", () => {
    expect(laptopOf(state, "mac/b")?.name).toBe("macbook");
    expect(laptopOf(state, "ws-1")).toBeNull();
    expect(laptopIdOf("mac/b-t")).toBe("mac");
    expect(laptopIdOf("ws-1")).toBeNull();
  });

  it("goes on to their workspaces and tabs", () => {
    const there = { ...state, active_workspace_id: "mac/a" };
    expect(getActiveWorkspace(there)?.name).toBe("widget");
    expect(getAdjacentWorkspaceId(state, 1)).toBe("mac/a");
    expect(getAdjacentWorkspaceId(there, -1)).toBe("ws-2");
    expect(getAdjacentWorkspaceId({ ...state, active_workspace_id: "mac/b" }, 1)).toBe("ws-1");
    expect(collectAllTabIds(state)).toContain("mac/b-t");
  });

  it("skips what is folded away, but finds the way out of it", () => {
    const folded = new Set(["mac"]);
    expect(getAdjacentWorkspaceId(state, 1, folded)).toBe("ws-1");
    const inside = { ...state, active_workspace_id: "mac/a" };
    expect(getAdjacentWorkspaceId(inside, 1, folded)).toBe("ws-1");
    expect(getAdjacentWorkspaceId(inside, -1, folded)).toBe("ws-2");
  });
});
