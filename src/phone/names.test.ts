import { describe, expect, it } from "vitest";
import { FileNames } from "./names";

function names() {
  const asked: { id: string; names: string[] }[] = [];
  let connected = true;
  const files = new FileNames((id, wanted) => {
    if (connected) asked.push({ id, names: wanted });
    return connected;
  });
  return { files, asked, connect: (is: boolean) => { connected = is; } };
}

describe("FileNames", () => {
  it("asks once for each name, and knows those that exist", () => {
    const { files, asked } = names();
    expect([...files.see(["a.md", "b.md", "a.md"], 0)]).toEqual([]);
    expect(asked.map((a) => a.names)).toEqual([["a.md", "b.md"]]);
    // Nothing is asked twice while the answer is on its way.
    files.see(["a.md", "c.md"], 100);
    expect(asked[1]!.names).toEqual(["c.md"]);
    files.answered(asked[0]!.id, ["a.md"]);
    expect([...files.see(["a.md", "b.md"], 200)]).toEqual(["a.md"]);
    expect(asked).toHaveLength(2);
  });

  it("asks again for missing files, because agents name them before they write them", () => {
    const { files, asked } = names();
    files.see(["a.md", "b.md"], 0);
    files.answered(asked[0]!.id, ["a.md"]);
    files.see(["a.md", "b.md"], 1_000);
    expect(asked).toHaveLength(1);
    files.see(["a.md", "b.md"], 5_000);
    expect(asked[1]!.names).toEqual(["b.md"]);
  });

  it("asks later if there is no connection, and forgets everything for another tab", () => {
    const { files, asked, connect } = names();
    connect(false);
    files.see(["a.md"], 0);
    connect(true);
    files.see(["a.md"], 10);
    expect(asked).toHaveLength(1);
    files.clear();
    // The late answer is about the other tab.
    files.answered(asked[0]!.id, ["a.md"]);
    expect([...files.see(["a.md"], 20)]).toEqual([]);
    expect(asked).toHaveLength(2);
  });
});
