import { Terminal } from "@xterm/xterm";
import { expect, it } from "vitest";
import { letProgramsCopy } from "./terminalClipboard";

function setUp() {
  const term = new Terminal({ allowProposedApi: true });
  const copied: string[] = [];
  const state = { mayCopy: true };
  letProgramsCopy(term, () => state.mayCopy, (text) => copied.push(text));
  const said: string[] = [];
  term.onData((data) => said.push(data));
  const print = (text: string) => new Promise<void>((done) => term.write(text, done));
  const base64 = (text: string) => btoa(String.fromCharCode(...new TextEncoder().encode(text)));
  return { copied, state, said, print, base64 };
}

it("copies what a program asks for", async () => {
  const { copied, print, base64 } = setUp();
  await print(`\x1b]52;c;${base64("first line\nzwölf 你好 🙂")}\x07`);
  await print(`\x1b]52;;${base64("no clipboard named")}\x1b\\`);
  expect(copied).toEqual(["first line\nzwölf 你好 🙂", "no clipboard named"]);
});

it("copies only while it may", async () => {
  const { copied, state, print, base64 } = setUp();
  state.mayCopy = false;
  await print(`\x1b]52;c;${base64("elsewhere")}\x07`);
  expect(copied).toEqual([]);
});

it("never tells a program what is on the clipboard", async () => {
  const { copied, said, print } = setUp();
  await print("\x1b]52;c;?\x07");
  expect(copied).toEqual([]);
  expect(said).toEqual([]);
});

it("leaves the clipboard alone for anything else", async () => {
  const { copied, print, base64 } = setUp();
  // Nothing at all, no base64, no text, another clipboard, and far too much.
  for (const rest of ["c;", "c;%%%", "c;/w==", `p;${base64("marked")}`, "c", `c;${"eHh4".repeat(500_000)}`]) {
    await print(`\x1b]52;${rest}\x07`);
  }
  expect(copied).toEqual([]);
});
