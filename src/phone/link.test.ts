import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Link, type Status } from "./link";

class FakeSocket {
  static readonly OPEN = 1;
  static all: FakeSocket[] = [];
  readyState = 1;
  binaryType = "";
  sent: { type: string; token?: string | null; ask?: boolean }[] = [];
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((ev: { data: string }) => void) | null = null;
  constructor(readonly url: string) { FakeSocket.all.push(this); }
  send(text: string) { this.sent.push(JSON.parse(text)); }
  close() { this.readyState = 3; }
  says(...messages: object[]) { for (const m of messages) this.onmessage?.({ data: JSON.stringify(m) }); }
}

const last = () => FakeSocket.all[FakeSocket.all.length - 1];
const WELCOME = { type: "welcome", start_id: "s1", laptop: "laptop" };
let saved: Map<string, string>;
let statuses: Status["state"][];
let link: Link;

beforeEach(() => {
  vi.useFakeTimers();
  FakeSocket.all = [];
  saved = new Map();
  statuses = [];
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal("location", { host: "laptop:7620" });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => saved.get(key) ?? null,
    setItem: (key: string, value: string) => saved.set(key, value),
  });
  vi.stubGlobal("window", Object.assign(Object.create(globalThis), { addEventListener: vi.fn(), removeEventListener: vi.fn() }));
  vi.stubGlobal("fetch", vi.fn(async () => { throw new Error("no network"); }));
  link = new Link({
    onWelcome: vi.fn(), onMessage: vi.fn(), onOutput: vi.fn(),
    onStatus: (status) => statuses.push(status.state),
  });
  link.start();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("asks to be allowed once, and shows its token from then on", () => {
  last().onopen?.();
  last().says({ type: "compare", code: "12 34", laptop: "laptop" }, { type: "allowed", token: "secret" }, WELCOME);
  expect(statuses).toEqual(["compare", "open"]);
  last().onclose?.();
  vi.advanceTimersByTime(300);
  last().onopen?.();
  expect(FakeSocket.all).toHaveLength(2);
  expect(last().sent).toEqual([{ type: "hello", token: "secret", images: true }]);
});

it("notices a connection that only went quiet", () => {
  last().onopen?.();
  last().says(WELCOME);
  vi.advanceTimersByTime(6_000);
  last().says({ type: "tick" });
  expect(last().sent.at(-1)).toEqual({ type: "tick" });
  vi.advanceTimersByTime(8_000);
  expect(link.isOpen).toBe(true);
  vi.advanceTimersByTime(3_000);
  expect(statuses).toEqual(["open", "lost"]);
  expect(link.send({ type: "tick" })).toBe(false);
  expect(FakeSocket.all.length).toBeGreaterThan(1);
});

it("keeps trying, at most every five seconds", () => {
  for (let i = 0; i < 10; i++) {
    last().onclose?.();
    vi.advanceTimersByTime(5_000);
  }
  expect(FakeSocket.all).toHaveLength(11);
});

it("asks again after a refusal only when the user wants to", () => {
  last().onopen?.();
  last().says({ type: "compare", code: "12 34", laptop: "laptop" }, { type: "refused" });
  last().onclose?.();
  vi.advanceTimersByTime(60_000);
  link.wake();
  expect(FakeSocket.all).toHaveLength(1);
  link.ask();
  expect(FakeSocket.all).toHaveLength(2);
});

describe("another laptop", () => {
  const found: Status["state"][] = [];
  let mac: Link;
  beforeEach(() => {
    link.stop();
    FakeSocket.all = [];
    found.length = 0;
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => saved.get(key) ?? null,
      setItem: (key: string, value: string) => saved.set(key, value),
      removeItem: (key: string) => saved.delete(key),
    });
    mac = new Link({
      onWelcome: vi.fn(), onMessage: vi.fn(), onOutput: vi.fn(),
      onStatus: (status) => found.push(status.state),
    }, { address: "100.64.0.2:7620", tokenKey: "token:n2" });
  });

  it("is found without asking anybody there", () => {
    mac.start();
    expect(last().url).toBe("ws://100.64.0.2:7620/ws");
    last().onopen?.();
    expect(last().sent).toEqual([]);
    expect(last().readyState).toBe(3);
    vi.advanceTimersByTime(120_000);
    expect(FakeSocket.all).toHaveLength(1);
    expect(found).toEqual(["found"]);
  });

  it("asks when the user wants to, and remembers the answer for this laptop only", () => {
    mac.start();
    last().onopen?.();
    mac.ask();
    last().onopen?.();
    expect(last().sent).toEqual([{ type: "hello", token: null, images: true }]);
    last().says({ type: "compare", code: "12 34", laptop: "mac" }, { type: "allowed", token: "other" }, WELCOME);
    expect(found.at(-1)).toBe("open");
    expect([...saved]).toEqual([["token:n2", "other"]]);
    last().onclose?.();
    vi.advanceTimersByTime(300);
    last().onopen?.();
    expect(last().sent).toEqual([{ type: "hello", token: "other", images: true, ask: false }]);
  });

  it("can be left while it asks", () => {
    mac.start();
    last().onopen?.();
    mac.ask();
    last().onopen?.();
    last().says({ type: "compare", code: "12 34", laptop: "mac" });
    mac.stopAsking();
    expect(last().readyState).toBe(3);
    vi.advanceTimersByTime(60_000);
    expect(FakeSocket.all).toHaveLength(2);
    expect(found).toEqual(["found", "lost", "compare", "found"]);
  });

  it("is only found again after it forgot this phone", () => {
    saved.set("token:n2", "old");
    mac.start();
    last().onopen?.();
    expect(last().sent).toEqual([{ type: "hello", token: "old", images: true, ask: false }]);
    last().says({ type: "refused" });
    last().onclose?.();
    expect(found).toEqual(["found"]);
    expect(saved.has("token:n2")).toBe(false);
  });

  it("is looked for less often until it is allowed", () => {
    mac.start();
    for (let i = 0; i < 8; i++) {
      last().onclose?.();
      vi.advanceTimersByTime(5_000);
    }
    expect(FakeSocket.all.length).toBeLessThan(8);
    mac.stop();
    const before = FakeSocket.all.length;
    vi.advanceTimersByTime(120_000);
    expect(FakeSocket.all).toHaveLength(before);
  });
});
