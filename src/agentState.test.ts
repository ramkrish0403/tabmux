import { describe, expect, it } from "vitest";
import { closeQuestion, detail, leaveQuestion, stateOf, sortByState, waitingText, words } from "./agentState";
import type { Attention } from "./types";

const wants = (reason: Attention["reason"], message?: string) => ({ attention: { reason, message, since_ms: 0 } });

describe("what an agent is doing", () => {
  it("tells five states apart", () => {
    const states = [wants("permission"), wants("question"), wants("sign_in"), wants("waiting")].map(stateOf);
    expect(states).toEqual(["needs", "needs", "needs", "needs"]);
    expect(stateOf(wants("error"))).toBe("failed");
    expect(stateOf(wants("finished"))).toBe("done");
    expect(stateOf({ working: true })).toBe("work");
    expect(stateOf({})).toBeNull();
  });

  it("puts what the user has to do before what goes on by itself", () => {
    const tabs = [{ working: true, n: 1 }, { n: 2 }, { ...wants("finished"), n: 3 }, { ...wants("question"), n: 4 }, { ...wants("error"), n: 5 }];
    expect(sortByState(tabs).map((t) => t.n)).toEqual([4, 5, 3, 1, 2]);
  });

  it("says in a few words what a workspace has to tell", () => {
    expect(words(wants("permission", "Run npm test"))).toBe("Needs permission");
    expect(words(wants("error", "2 tests failed"))).toBe("2 tests failed");
    expect(words(wants("error"))).toBe("Stopped with an error");
    expect(words(wants("finished"))).toBe("Finished");
    expect(words({ working: true, doing: "Running the tests" })).toBe("Running the tests");
    expect(words({ working: true })).toBe("Working");
    expect(words({})).toBe("");
  });

  it("adds what the permission is for where there is room", () => {
    expect(detail(wants("permission", "Run npm test"))).toBe("Needs permission: Run npm test");
    expect(detail(wants("question"))).toBe("Has a question");
    expect(detail(wants("finished", "4 files changed"))).toBe("4 files changed");
  });
});

describe("the line at the top", () => {
  it("counts, the most important first", () => {
    expect(waitingText({ needs: 2, failed: 1, done: 3 })).toEqual(["2 wait for you", "1 failed, 3 done"]);
    expect(waitingText({ needs: 1, failed: 0, done: 0 })).toEqual(["1 waits for you", ""]);
    expect(waitingText({ needs: 0, failed: 0, done: 1 })).toEqual(["1 done", ""]);
    expect(waitingText({ needs: 0, failed: 0, done: 0 })).toBeNull();
  });
});

describe("closing", () => {
  const tab = (name: string, more: object) => ({ name, agentName: "Claude Code", ...more });

  it("asks only if an agent would stop in the middle of something", () => {
    expect(closeQuestion([tab("a", {}), tab("b", wants("finished")), tab("c", wants("error"))])).toBeNull();
    expect(closeQuestion([tab("Apple Pay", { working: true }), tab("b", {})])).toBe(
      "Claude Code is still at work on “Apple Pay” and would stop.",
    );
    expect(closeQuestion([tab("Apple Pay", wants("permission"))])).toBe(
      "Claude Code waits for your answer in “Apple Pay” and would stop.",
    );
  });

  it("counts several", () => {
    const working = (name: string) => tab(name, { working: true });
    expect(closeQuestion(["a", "b"].map(working))).toBe("2 agents are not finished and would stop.");
  });
});

describe("leaving", () => {
  const plain = { onPhone: false, isOutdated: false };

  it("counts the agents that are not finished", () => {
    const title = (...tabs: object[]) => leaveQuestion(tabs, plain).title;
    expect(title({}, wants("finished"), wants("error"))).toBe("Close tabmux?");
    expect(title({ working: true }, {})).toBe("1 agent is still working");
    expect(title({ working: true }, { working: true })).toBe("2 agents are still working");
    expect(title(wants("permission"))).toBe("1 agent waits for you");
    expect(title({ working: true }, wants("permission"))).toBe("2 agents are not finished");
  });

  it("says what each answer means", () => {
    const text = (more: object) => leaveQuestion([], { ...plain, ...more }).text;
    expect(text({})).toBe("Kept in the background, everything goes on. Stopping saves your tabs and ends all programs on this laptop.");
    expect(text({ onPhone: true })).toContain("everything goes on and your phone can still reach it.");
    expect(text({})).not.toContain("version");
    expect(text({ isOutdated: true })).toContain("new version");
  });
});
