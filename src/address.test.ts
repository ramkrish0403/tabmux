import { describe, expect, it } from "vitest";
import { toAddress } from "./address";

const search = (text: string) => `https://www.google.com/search?q=${encodeURIComponent(text)}`;

describe("toAddress", () => {
  it.each([
    ["localhost:3000", "http://localhost:3000"],
    ["localhost", "http://localhost"],
    ["app.localhost:3000/x", "http://app.localhost:3000/x"],
    ["127.0.0.1", "http://127.0.0.1"],
    ["192.168.1.5:8080", "http://192.168.1.5:8080"],
    ["10.0.0.2", "http://10.0.0.2"],
    ["172.20.0.1/x?y=1", "http://172.20.0.1/x?y=1"],
    ["0.0.0.0:5173", "http://0.0.0.0:5173"],
    ["[::1]:80", "http://[::1]:80"],
    ["api:8080/health", "http://api:8080/health"],
  ])("uses http for the local address %s", (input, want) => {
    expect(toAddress(input)).toBe(want);
  });

  it.each([
    ["github.com/a", "https://github.com/a"],
    ["  github.com  ", "https://github.com"],
    ["example.com:8443", "https://example.com:8443"],
    ["8.8.8.8", "https://8.8.8.8"],
    ["172.32.0.1", "https://172.32.0.1"],
    ["https://x.y", "https://x.y"],
    ["HTTP://x.y/a?b#c", "HTTP://x.y/a?b#c"],
  ])("uses https for %s", (input, want) => {
    expect(toAddress(input)).toBe(want);
  });

  it.each([
    "how to exit vim",
    "foo",
    "foo/bar",
    "what is example.com",
    "javascript:alert(1)",
    "file:///x",
    "data:text/html,x",
    "tauri://localhost",
    "mailto:a@example.com",
    "a@example.com",
    "42",
    "3.14",
    "1.2.3",
    "C++ & more?",
    "https://",
  ])("searches for %s", (input) => {
    expect(toAddress(input)).toBe(search(input));
  });

  it("ignores blank input", () => {
    expect(toAddress("")).toBeNull();
    expect(toAddress("  \n")).toBeNull();
  });
});
