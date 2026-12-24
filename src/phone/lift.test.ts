import { describe, expect, it } from "vitest";
import { lift, usedRows } from "./lift";

describe("lift", () => {
  it("shows the end of a full screen above the keyboard", () => {
    expect(lift({ drawn: 560, used: 560, room: 400 })).toBe(-160);
  });

  it("moves a screen only as far as its text needs", () => {
    expect(lift({ drawn: 560, used: 100, room: 400 })).toBe(0);
    expect(lift({ drawn: 560, used: 430, room: 400 })).toBe(-30);
  });

  it("leaves what is too small for a line at the top", () => {
    expect(lift({ drawn: 390, used: 390, room: 400 })).toBe(10);
    expect(lift({ drawn: 390, used: 20, room: 400 })).toBe(10);
  });
});

describe("usedRows", () => {
  it("ends at the last text or at the cursor", () => {
    expect(usedRows(["$ ls", "a", "", ""], 0)).toBe(2);
    expect(usedRows(["$ ls", "a", "", ""], 2)).toBe(3);
    expect(usedRows(["", "", "", ""], 0)).toBe(1);
    expect(usedRows(["", "", "", "status"], 0)).toBe(4);
  });
});
