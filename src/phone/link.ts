import type { Attention } from "../types";
import type { NewTabAnswer } from "./newTab";
import type { Answer } from "./outbox";

export interface PhoneTab {
  id: string;
  name: string;
  agent: string | null;
  attention: Attention | null;
  working: boolean;
  ended: boolean;
  /** It is the only tab of its workspace, which is closed with it. */
  closes_workspace: boolean;
}

export interface PhoneWorkspace {
  id: string;
  name: string;
  folder: string | null;
  tabs: PhoneTab[];
}

/** What `tabmuxd` tells the page. See `crates/tabmuxd/src/phone/connection.rs`. */
export type FromLaptop =
  | { type: "state"; workspaces: PhoneWorkspace[] }
  | { type: "picture"; tab_id: string }
  | { type: "size"; cols: number; rows: number }
  | { type: "ready" }
  | { type: "closed"; tab_id: string; reason: string }
  | NewTabAnswer
  | Answer;

type Greeting =
  | { type: "compare"; code: string; laptop: string }
  | { type: "refused" }
  | { type: "allowed"; token: string }
  | { type: "welcome"; start_id: string; laptop: string }
  | { type: "tick" };

export type Status =
  | { state: "open" }
  | { state: "compare"; code: string; laptop: string }
  | { state: "refused" }
  /** `reason` is set if the laptop answered, but not with a connection. */
  | { state: "lost"; since: number; reason: string | null };

export interface LinkHooks {
  onWelcome: (startId: string, laptop: string) => void;
  onMessage: (message: FromLaptop) => void;
  onOutput: (bytes: Uint8Array) => void;
  onStatus: (status: Status) => void;
}

const TOKEN_KEY = "token";
/** `tabmuxd` says something every 3 seconds. */
const SILENCE_MS = 9_000;
const SILENCE_AFTER_SLEEP_MS = 4_000;
const MAX_PAUSE_MS = 5_000;

/** Keeps a connection to the laptop, and opens a new one whenever it breaks. */
export class Link {
  private status: Status = { state: "lost", since: performance.now(), reason: null };
  private socket: WebSocket | null = null;
  private heardAt = 0;
  private failures = 0;
  private timer: number | undefined;

  constructor(private readonly hooks: LinkHooks) {}

  public start(): void {
    this.connect();
    // A dead connection looks like a quiet one.
    window.setInterval(() => {
      if (this.socket && performance.now() - this.heardAt > SILENCE_MS) this.lose();
    }, 1000);
    window.addEventListener("online", () => this.wake());
  }

  public get isOpen(): boolean {
    return this.status.state === "open";
  }

  /** False if there is no connection. */
  public send(message: object): boolean {
    if (!this.isOpen || this.socket?.readyState !== WebSocket.OPEN) return false;
    this.socket.send(JSON.stringify(message));
    return true;
  }

  /** The phone was put down for a while, or got its network back. */
  public wake(): void {
    if (this.status.state === "refused") return;
    if (this.socket && performance.now() - this.heardAt < SILENCE_AFTER_SLEEP_MS) return;
    this.failures = 0;
    this.lose();
    this.connect();
  }

  /** Asks to be allowed again. */
  public askAgain(): void {
    this.update({ state: "lost", since: performance.now(), reason: null });
    this.connect();
  }

  private connect(): void {
    window.clearTimeout(this.timer);
    const socket = new WebSocket(`ws://${location.host}/ws`);
    socket.binaryType = "arraybuffer";
    this.socket = socket;
    this.heardAt = performance.now();
    let answered = false;
    socket.onopen = () => {
      answered = true;
      socket.send(JSON.stringify({ type: "hello", token: localStorage.getItem(TOKEN_KEY) }));
    };
    socket.onmessage = (ev) => {
      this.heardAt = performance.now();
      if (typeof ev.data === "string") this.receive(JSON.parse(ev.data) as FromLaptop | Greeting);
      else this.hooks.onOutput(new Uint8Array(ev.data as ArrayBuffer));
    };
    socket.onclose = () => {
      this.lose();
      if (!answered) void this.findReason();
    };
  }

  private receive(message: FromLaptop | Greeting): void {
    switch (message.type) {
      case "tick":
        this.socket?.send(JSON.stringify({ type: "tick" }));
        break;
      case "compare":
        this.update({ state: "compare", code: message.code, laptop: message.laptop });
        break;
      case "refused":
        this.update({ state: "refused" });
        break;
      case "allowed":
        localStorage.setItem(TOKEN_KEY, message.token);
        break;
      case "welcome":
        this.failures = 0;
        this.update({ state: "open" });
        this.hooks.onWelcome(message.start_id, message.laptop);
        break;
      default:
        this.hooks.onMessage(message);
    }
  }

  private lose(): void {
    if (this.socket) {
      this.socket.onopen = this.socket.onmessage = this.socket.onclose = null;
      this.socket.close();
      this.socket = null;
    }
    // Only the user can ask again.
    if (this.status.state === "refused") return;
    if (this.status.state !== "lost") {
      this.update({ state: "lost", since: performance.now(), reason: null });
    }
    window.clearTimeout(this.timer);
    const pause = Math.min(MAX_PAUSE_MS, 250 * 2 ** this.failures++);
    this.timer = window.setTimeout(() => this.connect(), pause);
  }

  /** WebSockets do not say why they failed, but the page's own address does. */
  private async findReason(): Promise<void> {
    try {
      const answer = await fetch("/", { cache: "no-store" });
      const reason = answer.ok ? null : await answer.text();
      if (this.status.state === "lost") this.update({ ...this.status, reason });
    } catch {
      // The laptop does not answer at all.
    }
  }

  private update(status: Status): void {
    this.status = status;
    this.hooks.onStatus(status);
  }
}
