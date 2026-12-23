/** Something the user sent whose arrival is not confirmed yet. */
export interface Pending {
  id: string;
  tabId: string;
  text: string;
  /** Single keys rather than a message. */
  keys: boolean;
  sentAt: number;
  /** The run of `tabmuxd` it was sent to. Only that one remembers it. */
  startId: string;
}

export type Request =
  | { type: "message"; id: string; tab_id: string; text: string }
  | { type: "keys"; id: string; tab_id: string; data: string }
  | { type: "check"; id: string };

export type Answer =
  | { type: "sent"; id: string }
  | { type: "failed"; id: string; reason: string }
  | { type: "unknown"; id: string };

interface OutboxHooks {
  send: (request: Request) => boolean;
  /** A message or key did not work. `text` is empty for keys. */
  onReturned: (tabId: string, text: string, reason: string) => void;
  onChanged: () => void;
}

const STORAGE_KEY = "pending";
/** After this the program may ask something else by now. */
const STILL_FRESH_MS = 30_000;

/** Sends messages until `tabmuxd` confirms them. It types each ID once, so sending
 * again is safe. Phones reload pages they had in the background, so this is saved. */
export class Outbox {
  private pending: Pending[];
  private startId: string | null = null;

  constructor(
    private readonly storage: Pick<Storage, "getItem" | "setItem">,
    private readonly hooks: OutboxHooks,
    private readonly now: () => number = Date.now,
  ) {
    this.pending = JSON.parse(storage.getItem(STORAGE_KEY) ?? "[]") as Pending[];
  }

  public waiting(tabId: string): Pending[] {
    return this.pending.filter((p) => p.tabId === tabId);
  }

  /** False if there is no connection. Then the text stays with the user. */
  public submit(tabId: string, text: string, keys = false): boolean {
    if (this.startId === null) return false;
    const item = { id: newId(), tabId, text, keys, sentAt: this.now(), startId: this.startId };
    if (!this.hooks.send(request(item))) return false;
    this.keep([...this.pending, item]);
    return true;
  }

  public connected(startId: string): void {
    this.startId = startId;
    for (const item of this.pending) {
      if (item.startId !== startId) {
        this.giveBack(item, "tabmux was restarted while this was on its way. Check whether it arrived.");
      } else if (item.keys || this.now() - item.sentAt > STILL_FRESH_MS) {
        this.hooks.send({ type: "check", id: item.id });
      } else {
        this.hooks.send(request(item));
      }
    }
  }

  public disconnected(): void {
    this.startId = null;
  }

  public answered(answer: Answer): void {
    const item = this.pending.find((p) => p.id === answer.id);
    if (!item) return;
    if (answer.type === "failed") this.giveBack(item, answer.reason);
    else if (answer.type === "unknown") this.giveBack(item, "This did not arrive.");
    else this.keep(this.pending.filter((p) => p !== item));
  }

  private giveBack(item: Pending, reason: string): void {
    this.keep(this.pending.filter((p) => p !== item));
    this.hooks.onReturned(item.tabId, item.keys ? "" : item.text, reason);
  }

  private keep(pending: Pending[]): void {
    this.pending = pending;
    this.storage.setItem(STORAGE_KEY, JSON.stringify(pending));
    this.hooks.onChanged();
  }
}

function request(item: Pending): Request {
  const { id, tabId: tab_id, text } = item;
  return item.keys ? { type: "keys", id, tab_id, data: text } : { type: "message", id, tab_id, text };
}

/** `crypto.randomUUID` is missing on pages without HTTPS. */
export function newId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}
