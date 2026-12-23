import { expect, it, vi } from "vitest";
import { Outbox, type Request } from "./outbox";

function setUp() {
  const saved = new Map<string, string>();
  const storage = {
    getItem: (key: string) => saved.get(key) ?? null,
    setItem: (key: string, value: string) => void saved.set(key, value),
  };
  const sent: Request[] = [];
  const clock = { now: 1_000 };
  const online = { yes: true };
  const returned = vi.fn();
  const open = () =>
    new Outbox(
      storage,
      {
        send: (request) => online.yes && sent.push(request) > 0,
        onReturned: returned,
        onChanged: () => {},
      },
      () => clock.now,
    );
  return { open, sent, clock, online, returned };
}

it("keeps a message until it is confirmed", () => {
  const { open, sent, returned } = setUp();
  const outbox = open();
  outbox.connected("run 1");
  expect(outbox.submit("tab", "hello")).toBe(true);
  expect(sent).toEqual([{ type: "message", id: expect.any(String), tab_id: "tab", text: "hello" }]);
  expect(outbox.waiting("tab").map((p) => p.text)).toEqual(["hello"]);
  outbox.answered({ type: "sent", id: (sent[0] as { id: string }).id });
  expect(outbox.waiting("tab")).toEqual([]);
  expect(returned).not.toHaveBeenCalled();
});

it("leaves the text with the user while there is no connection", () => {
  const { open, online } = setUp();
  const outbox = open();
  expect(outbox.submit("tab", "too early")).toBe(false);
  outbox.connected("run 1");
  online.yes = false;
  expect(outbox.submit("tab", "lost")).toBe(false);
  outbox.disconnected();
  online.yes = true;
  expect(outbox.submit("tab", "also lost")).toBe(false);
  expect(outbox.waiting("tab")).toEqual([]);
});

it("sends the same message again after a lost connection, even from a reloaded page", () => {
  const { open, sent } = setUp();
  const outbox = open();
  outbox.connected("run 1");
  outbox.submit("tab", "hello");
  outbox.connected("run 1");
  open().connected("run 1");
  expect(sent).toHaveLength(3);
  expect(sent[1]).toEqual(sent[0]);
  expect(sent[2]).toEqual(sent[0]);
});

it("only asks about keys and old messages", () => {
  const { open, sent, clock, returned } = setUp();
  const outbox = open();
  outbox.connected("run 1");
  outbox.submit("tab", "2", true);
  outbox.submit("tab", "do it");
  const [key, message] = sent as { id: string }[];
  clock.now += 31_000;
  outbox.connected("run 1");
  expect(sent.slice(2)).toEqual([
    { type: "check", id: key!.id },
    { type: "check", id: message!.id },
  ]);
  outbox.answered({ type: "unknown", id: key!.id });
  outbox.answered({ type: "unknown", id: message!.id });
  expect(returned.mock.calls.map((c) => c.slice(0, 2))).toEqual([["tab", ""], ["tab", "do it"]]);
  expect(outbox.waiting("tab")).toEqual([]);
});

it("never sends again to a restarted tabmux, which has forgotten the message", () => {
  const { open, sent, returned } = setUp();
  open().connected("run 1");
  const outbox = open();
  outbox.connected("run 1");
  outbox.submit("tab", "hello");
  outbox.connected("run 2");
  expect(sent).toHaveLength(1);
  expect(returned).toHaveBeenCalledWith("tab", "hello", expect.stringContaining("Check whether"));
  expect(outbox.waiting("tab")).toEqual([]);
});

it("gives back what could not be typed", () => {
  const { open, sent, returned } = setUp();
  const outbox = open();
  outbox.connected("run 1");
  outbox.submit("tab", "hello");
  const id = (sent[0] as { id: string }).id;
  outbox.answered({ type: "failed", id, reason: "This tab was closed on the laptop." });
  expect(returned).toHaveBeenCalledWith("tab", "hello", "This tab was closed on the laptop.");
});
