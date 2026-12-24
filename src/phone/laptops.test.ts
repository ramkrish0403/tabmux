import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Laptops, type LaptopHooks } from "./laptops";

class FakeSocket {
  static readonly OPEN = 1;
  static all: FakeSocket[] = [];
  readyState = 1;
  sent: Record<string, unknown>[] = [];
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((ev: { data: string }) => void) | null = null;
  constructor(readonly url: string) { FakeSocket.all.push(this); }
  send(text: string) { this.sent.push(JSON.parse(text)); }
  close() { this.readyState = 3; }
  says(...messages: object[]) { for (const m of messages) this.onmessage?.({ data: JSON.stringify(m) }); }
}

const to = (address: string) => FakeSocket.all.filter((s) => s.url === `ws://${address}:7620/ws`);
const MAC = { id: "n2", name: "mac", address: "100.64.0.2", online: true };
const welcome = (laptop: string) => ({ type: "welcome", start_id: `start-${laptop}`, laptop });
let saved: Map<string, string>;
let laptops: Laptops;
const hooks: LaptopHooks = {
  onWelcome: vi.fn(), onMessage: vi.fn(), onOutput: vi.fn(), onStatus: vi.fn(), onOutbox: vi.fn(), onReturned: vi.fn(),
};

beforeEach(() => {
  vi.useFakeTimers();
  FakeSocket.all = [];
  saved = new Map();
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal("location", { host: "laptop:7620", port: "7620" });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => saved.get(key) ?? null,
    setItem: (key: string, value: string) => saved.set(key, value),
    removeItem: (key: string) => saved.delete(key),
  });
  vi.stubGlobal("window", Object.assign(Object.create(globalThis), { addEventListener: vi.fn(), removeEventListener: vi.fn() }));
  vi.stubGlobal("fetch", vi.fn(async () => { throw new Error("no network"); }));
  laptops = new Laptops(hooks);
  laptops.start();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const names = () => laptops.shown.map((l) => l.name);

it("shows other laptops once they answer", () => {
  to("laptop")[0]!.onopen?.();
  to("laptop")[0]!.says(welcome("laptop"));
  laptops.update([MAC, { ...MAC, id: "n3", name: "nas", address: "100.64.0.3" }]);
  expect(names()).toEqual(["laptop"]);
  to("100.64.0.2")[0]!.onopen?.();
  expect(names()).toEqual(["laptop", "mac"]);
  expect(laptops.find("n2")!.status.state).toBe("found");
});

it("knows a server, which has no window", () => {
  const isServer = () => laptops.all.map((l) => l.isServer);
  to("laptop")[0]!.onopen?.();
  to("laptop")[0]!.says({ type: "compare", code: "12 34", laptop: "laptop", server: true });
  laptops.update([{ ...MAC, server: true }, { ...MAC, id: "n3", name: "pc", address: "100.64.0.3" }]);
  expect(isServer()).toEqual([true, true, false]);
  // Each one knows best itself.
  to("laptop")[0]!.says(welcome("laptop"));
  expect(isServer()).toEqual([false, true, false]);
});

it("connects to a known laptop right away, even while this one is asleep", () => {
  saved.set("token:n2", "secret");
  laptops.update([MAC]);
  FakeSocket.all = [];
  const later = new Laptops(hooks);
  later.start();
  expect(to("100.64.0.2")).toHaveLength(1);
  // It is shown although it does not answer, because the user knows it.
  expect(later.shown.map((l) => l.name)).toEqual(["", "mac"]);
  to("100.64.0.2")[0]!.onopen?.();
  expect(to("100.64.0.2")[0]!.sent).toEqual([{ type: "hello", token: "secret", images: true, ask: false }]);
});

it("does not save laptops that never allowed this phone", () => {
  laptops.update([MAC]);
  FakeSocket.all = [];
  new Laptops(hooks).start();
  expect(to("100.64.0.2")).toHaveLength(0);
});

it("follows a new name and address, and forgets what is gone", () => {
  laptops.update([MAC]);
  const mac = laptops.find("n2");
  laptops.update([{ ...MAC, name: "macbook", address: "100.64.0.9" }]);
  expect(laptops.find("n2")).toBe(mac);
  expect(mac!.name).toBe("macbook");
  to("100.64.0.2")[0]!.onclose?.();
  vi.advanceTimersByTime(20_000);
  expect(to("100.64.0.9")).toHaveLength(1);
  laptops.update([]);
  expect(laptops.find("n2")).toBeNull();
  expect(to("100.64.0.9")[0]!.readyState).toBe(3);
});

it("tries again as soon as a laptop is back", () => {
  laptops.update([{ ...MAC, online: false }]);
  to("100.64.0.2")[0]!.onclose?.();
  laptops.update([MAC]);
  expect(to("100.64.0.2")).toHaveLength(2);
});

it("keeps the messages of each laptop apart", () => {
  saved.set("token:n2", "secret");
  laptops.update([MAC]);
  const mac = laptops.find("n2")!;
  to("100.64.0.2")[0]!.onopen?.();
  to("100.64.0.2")[0]!.says(welcome("mac"));
  expect(mac.outbox.submit("t1", "hello")).toBe(true);
  expect(laptops.own.outbox.waiting("t1")).toEqual([]);
  expect(to("100.64.0.2")[0]!.sent.at(-1)).toMatchObject({ type: "message", text: "hello" });
  expect(saved.has("pending")).toBe(false);
  expect(saved.has("pending:n2")).toBe(true);
});
