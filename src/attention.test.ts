import { describe, expect, it } from "vitest";
import { ageText, attentionItems, headsFor, reasonText, strongestMark, summary } from "./attention";
import type { Attention, StateSnapshot, TabDto } from "./types";

const tab = (id: string, reason?: Attention["reason"], message?: string): TabDto => ({
  id,
  name: id,
  cwd: "/tmp",
  attention: reason ? { reason, message, since_ms: 1000 } : null,
});

const state: StateSnapshot = {
  active_workspace_id: "here",
  workspaces: [
    { id: "here", name: "here", active_tab_id: "viewed", tabs: [tab("viewed", "question"), tab("a", "finished"), tab("b")] },
    {
      id: "there",
      name: "there",
      active_tab_id: "c",
      tabs: [tab("c", "finished"), tab("d", "permission"), tab("e"), tab("f", "error"), tab("g", "sign_in")],
    },
    { id: "quiet", name: "quiet", active_tab_id: "h", tabs: [tab("h")] },
  ],
};
const ids = (n: number) => attentionItems(state, state.workspaces[n]).map((i) => i.tab.id);

describe("which tabs want the user", () => {
  it("leaves out the tab on screen, but not the selected tab of another workspace", () => {
    expect(ids(0)).toEqual(["a"]);
    expect(ids(1)).toContain("c");
    expect(ids(2)).toEqual([]);
  });

  it("puts what waits for the user before what is finished", () => {
    expect(ids(1)).toEqual(["d", "f", "g", "c"]);
  });

  it("works with a daemon that knows nothing about it", () => {
    const old: StateSnapshot = { workspaces: [{ id: "w", name: "w", tabs: [{ id: "t", name: "t", cwd: "/" }] }] };
    expect(attentionItems(old, old.workspaces[0])).toEqual([]);
    expect(strongestMark(old)).toBeNull();
  });

  it("finds the most urgent mark of all workspaces", () => {
    expect(strongestMark(state)).toBe("needs");
    expect(strongestMark({ ...state, workspaces: [state.workspaces[0]] })).toBe("done");
    expect(strongestMark({ ...state, workspaces: [state.workspaces[2]] })).toBeNull();
  });
});

describe("how it is put in words", () => {
  it("names the reason", () => {
    expect(reasonText("permission")).toBe("Needs permission");
    expect(reasonText("question")).toBe("Has a question");
    expect(reasonText("sign_in")).toBe("Needs you to sign in");
    expect(reasonText("waiting")).toBe("Needs you");
    expect(reasonText("error")).toBe("Stopped with an error");
    expect(reasonText("finished")).toBe("Finished");
  });

  it("counts for people who cannot see the colours", () => {
    expect(summary(2, 3)).toBe("2 need you, 3 finished");
    expect(summary(1, 0)).toBe("1 needs you");
    expect(summary(0, 1)).toBe("1 finished");
  });

  it("shows how long ago in a few characters", () => {
    const minute = 60_000;
    const ages = [-5000, 0, 59_999, minute, 59 * minute, 60 * minute, 47 * 60 * minute, 48 * 60 * minute];
    expect(ages.map((age) => ageText(1_000_000_000 - age, 1_000_000_000))).toEqual(
      ["now", "now", "now", "1m", "59m", "1h", "47h", "2d"],
    );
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
