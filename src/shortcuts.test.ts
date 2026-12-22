import { describe, expect, it } from "vitest";
import cases from "./shortcuts.cases.json";
import { keyPress, matchShortcut } from "./shortcuts";

// The same cases check the native list in src-tauri/src/browser/shortcuts.rs.
describe("matchShortcut", () => {
  it.each(cases)("$key ctrl=$ctrl shift=$shift alt=$alt meta=$meta mac=$mac → $action", (c) => {
    expect(matchShortcut(c, c.mac)).toBe(c.action);
  });
});

describe("keyPress", () => {
  const press = (key: string, code: string) =>
    keyPress({ key, code, ctrlKey: true, shiftKey: true, altKey: false, metaKey: false });

  it("recognises Shift+Tab, which WebKit on Linux calls Unidentified", () => {
    expect(press("Unidentified", "Tab").key).toBe("Tab");
    expect(matchShortcut(press("Unidentified", "Tab"), false)).toBe("prev-tab");
    expect(press("Unidentified", "KeyA").key).toBe("Unidentified");
  });
});
