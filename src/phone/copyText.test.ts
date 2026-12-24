import { expect, it } from "vitest";
import { joined, wordAt } from "./copyText";

const line = (text: string, isWrapped = false) => ({ text, isWrapped });

it("joins what the terminal had to break, and nothing else", () => {
  const { text, starts } = joined([
    line("see https://example.com/a-lo"), line("ng-address for more", true), line(""), line("next  "), line("$ "), line(""), line(""),
  ]);
  expect(text).toBe("see https://example.com/a-long-address for more\n\nnext\n$");
  // Where each line of the terminal starts in it.
  expect(starts.map((at) => text.slice(at, at + 4))).toEqual(["see ", "ng-a", "\nnex", "next", "$", "", ""]);
});

it("keeps the spaces inside a line that was broken there", () => {
  expect(joined([line("one   "), line("  two", true)]).text).toBe("one     two");
});

it("is empty for an empty screen", () => {
  expect(joined([line(""), line("  ")])).toEqual({ text: "", starts: [0, 0] });
  expect(joined([])).toEqual({ text: "", starts: [] });
});

it("finds the word under the finger", () => {
  const word = (text: string, at: string) => {
    const found = wordAt(text, text.indexOf(at));
    return found && text.slice(...found);
  };
  expect(word("run npm test now", "pm")).toBe("npm");
  expect(word("npm", "m")).toBe("npm");
  expect(word("first\nsecond line", "sec")).toBe("second");
  expect(word("see https://example.com/a?b=1&c=(2), then", "exa")).toBe("https://example.com/a?b=1&c=(2)");
  expect(word("call main() (or start) now", "main")).toBe("main()");
  expect(word("call main() (or start) now", "start")).toBe("start");
  expect(word("wrote `src/phone/app.ts`.", "phone")).toBe("src/phone/app.ts");
  expect(word("│ ./dev.sh │", "dev")).toBe("./dev.sh");
  expect(word("cp .env /etc/hosts:", "env")).toBe(".env");
  expect(word("cp .env /etc/hosts:", "etc")).toBe("/etc/hosts");
  expect(word("它在 “资料” 里", "资")).toBe("资料");
});

it("finds nothing between words", () => {
  expect(wordAt("one  two", 4)).toBeNull();
  expect(wordAt("one ── two", 5)).toBeNull();
  expect(wordAt("one", 3)).toBeNull();
  expect(wordAt("", 0)).toBeNull();
});
