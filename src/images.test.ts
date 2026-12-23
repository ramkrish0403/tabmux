import { describe, expect, it } from "vitest";
import { imageAddress } from "./images";

describe("imageAddress", () => {
  const folder = "http://127.0.0.1:4000/0123abcd/";
  const address = (name: string) => imageAddress(name, folder, 7);

  it("leads to images in the folder of the text", () => {
    expect(address("a.png")).toBe(`${folder}a.png?v=7`);
    expect(address("./shots/a%20b.png#x")).toBe(`${folder}shots/a%20b.png?v=7`);
    expect(address("x/../a b.png?raw")).toBe(`${folder}a%20b.png?v=7`);
  });

  it("leads nowhere else", () => {
    for (const name of [
      "../a.png", "/a.png", "/home/dev/a.png", "//evil.example/a.png", "https://evil.example/a.png", "file:///a.png",
      "x/../../a.png", "%2e%2e/a.png", "\\\\evil.example\\a.png", "http://", "",
    ]) expect(address(name), name).toBeNull();
  });
});
