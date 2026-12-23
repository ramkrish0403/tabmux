import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Link, type Status } from "./link";

class FakeSocket {
  static readonly OPEN = 1;
  static all: FakeSocket[] = [];
  readyState = 1;
  binaryType = "";
  sent: { type: string; token?: string | null }[] = [];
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
  vi.stubGlobal("window", Object.assign(Object.create(globalThis), { addEventListener: vi.fn() }));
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
  expect(last().sent).toEqual([{ type: "hello", token: "secret" }]);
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
  link.askAgain();
  expect(FakeSocket.all).toHaveLength(2);
});
