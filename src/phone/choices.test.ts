import { expect, it } from "vitest";
import { choices } from "./choices";

const said = (lines: string[], cols = 80) => choices(lines, cols).map(({ number, text }) => `${number} ${text}`);

it("finds the choices of a question, with their words", () => {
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
  expect(said(screen, 44)).toEqual([
    "1 Yes",
    "2 Yes, and don't ask again for npm commands in this folder",
    "3 No, and tell Claude what to do",
  ]);
  expect(said(["│ › 1) Allow │", "│   2) Deny  │"])).toEqual(["1 Allow", "2 Deny"]);
});

it("leaves out what explains a choice below it", () => {
  const screen = [" ❯ 1. Postgres", "      Needs a server", "   2. SQLite", "      One file"];
  expect(said(screen)).toEqual(["1 Postgres", "2 SQLite"]);
});

it("takes the last question only", () => {
  expect(said(["1. Old", "2. Older", "3. Oldest", "text", "❯ 1. Yes", "  2. No"])).toEqual(["1 Yes", "2 No"]);
});

it("does not mistake other text for choices", () => {
  expect(said(["I did three things:", "2. Tests", "3. Docs"])).toEqual([]);
  expect(said(["1. Only one step"])).toEqual([]);
  expect(said(["12. A dozen", "3.5 seconds", "v1.2 is out"])).toEqual([]);
  expect(said([])).toEqual([]);
});
