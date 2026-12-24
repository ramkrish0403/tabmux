import { expect, it } from "vitest";
import { agentActions, moreKeys } from "./agentActions";

it("knows what each agent can do", () => {
  const says = (agent: string | null) => agentActions(agent).map(({ name, does }) => `${name}: ${does}`);
  expect(says("claude")).toEqual([
    "Focus view: /focus", "Show every step: Ctrl O", "Commands: /", "Model: /model",
    "Shorten the chat: /compact", "Go back: /rewind", "Move to the background: ←",
  ]);
  expect(says("codex")).toEqual(["Commands: /", "Model: /model", "Shorten the chat: /compact"]);
  expect(says("agy")).toEqual([]);
  expect(says(null)).toEqual([]);
});

it("tells keys from messages", () => {
  const keys = agentActions("claude").filter((action) => action.isKey).map(({ does }) => does);
  expect(keys).toEqual(["Ctrl O", "/", "←"]);
});

it("offers ← for Claude only while it asks, because it would move the chat away", () => {
  expect(moreKeys("claude", false)).toEqual(["⌫", "/", "Ctrl C"]);
  expect(moreKeys("claude", true)).toEqual(["←", "→", "⌫", "/", "Ctrl C"]);
  expect(moreKeys("codex", false)).toEqual(["←", "→", "⌫", "/", "Ctrl C"]);
  expect(moreKeys(null, false)).toEqual(["←", "→", "⌫", "/", "Ctrl C"]);
});
