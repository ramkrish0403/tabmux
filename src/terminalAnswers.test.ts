import { Terminal } from "@xterm/xterm";
import { expect, it } from "vitest";
import { answerOnlyWhile } from "./terminalAnswers";

it("answers the questions of programs only while it may", async () => {
  const term = new Terminal({ allowProposedApi: true });
  let mayAnswer = true;
  answerOnlyWhile(term, () => mayAnswer);
  const said: string[] = [];
  term.onData((data) => said.push(data));
  const print = (text: string) => new Promise<void>((done) => term.write(text, done));
  const questions = ["c", ">c", "6n", "?6n", "5n", "?2026$p", "4$p"].map((q) => `\x1b[${q}`).concat("\x1bP$qm\x1b\\");

  for (const question of questions) await print(question);
  expect(said).toHaveLength(questions.length);
  mayAnswer = false;
  for (const question of questions) await print(question);
  expect(said).toHaveLength(questions.length);
  // What the user types and what programs draw stays as it is.
  term.input("a");
  expect(said.at(-1)).toBe("a");
  await print("\r\x1b[2Kdrawn");
  expect(term.buffer.active.getLine(0)?.translateToString(true)).toBe("drawn");
});
