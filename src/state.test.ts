import { describe, expect, it } from "vitest";
import {
  collectAllTabIds,
  computePreservedScrollLine,
  getActiveTab,
  getActiveWorkspace,
  getAdjacentTabId,
  getAdjacentWorkspaceId,
  getWorkspaceSubtitle,
  isMacPlatform,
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
  it("resolves active workspace and its active tab subtitle", () => {
    const activeWs = getActiveWorkspace(sampleState);
    expect(activeWs?.name).toBe("Frontend");
    expect(getActiveTab(activeWs)?.name).toBe("dev-server");
    expect(getWorkspaceSubtitle(sampleState.workspaces[0])).toBe("claude");
    expect(getWorkspaceSubtitle(sampleState.workspaces[1])).toBe("dev-server");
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
