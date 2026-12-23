import { expect, it } from "vitest";
import { choices } from "./choices";

it("finds the choices of a question", () => {
  const screen = [
    "● Bash(npm run db:migrate)",
    "",
    " Do you want to proceed?",
    " ❯ 1. Yes",
    "   2. Yes, and don't ask again for npm",
    "      commands in this folder",
    "   3. No, and tell Claude what to do (esc)",
    "",
    " Esc to cancel",
  ];
  expect(choices(screen)).toEqual([1, 2, 3]);
  expect(choices(["│ › 1) Allow │", "│   2) Deny  │"])).toEqual([1, 2]);
});

it("takes the last question only", () => {
  expect(choices(["1. Old", "2. Older", "3. Oldest", "text", "❯ 1. Yes", "  2. No"])).toEqual([1, 2]);
});

it("does not mistake other text for choices", () => {
  expect(choices(["I did three things:", "2. Tests", "3. Docs"])).toEqual([]);
  expect(choices(["1. Only one step"])).toEqual([]);
  expect(choices(["12. A dozen", "3.5 seconds", "v1.2 is out"])).toEqual([]);
  expect(choices([])).toEqual([]);
});
