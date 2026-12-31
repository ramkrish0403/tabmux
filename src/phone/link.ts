import type { PreviewKind } from "../previewKinds";
import type { Attention, ListedFile, StaysAwake } from "../types";
import type { NewTabAnswer } from "./newTab";
import type { Answer } from "./outbox";

export interface PhoneTab {
  id: string;
  name: string;
  agent: string | null;
  attention: Attention | null;
  working: boolean;
  /** What it says it is working on. */
  doing?: string | null;
  ended: boolean;
  /** The last answer of the agent, if it reports them. */
  said?: string;
  /** It is the only tab of its workspace, which is closed with it. */
  closes_workspace: boolean;
  /** Its place among the pinned tabs, see `pins.ts`. */
  pinned?: number | null;
}

export interface PhoneWorkspace {
  id: string;
  name: string;
  folder: string | null;
  tabs: PhoneTab[];
}

/** Another laptop of the user that can run tabmux. */
export interface LaptopInfo {
  /** Stays the same, whatever its name or address. */
  id: string;
  name: string;
  /** Without the port, which is the same everywhere. */
  address: string;
  online: boolean;
  /** It has no window. */
  server?: boolean;
}

/** A file that this phone may load. */
export interface SharedFile {
  path: string;
  name: string;
  /** As people write it. */
  folder: string;
  kind: PreviewKind;
  /** Changes when the file does, or something its page loaded. */
  version: number;
  /** Where it is on that laptop's server. */
  address: string;
}

export type FileAnswer =
  | ({ type: "file"; id: string } & SharedFile)
  | { type: "no_file"; id: string; reason: string };

/** What `tabmuxd` tells the page. See `crates/tabmuxd/src/phone/connection.rs`. */
export type FromLaptop =
  | { type: "state"; workspaces: PhoneWorkspace[] }
  | ({ type: "stays_awake" } & StaysAwake)
  | { type: "picture"; tab_id: string }
  | { type: "size"; cols: number; rows: number }
  | { type: "ready" }
  | { type: "closed"; tab_id: string; reason: string }
  | { type: "laptops"; laptops: LaptopInfo[] }
  | FileAnswer
  | { type: "files"; id: string; files: ListedFile[] }
  | { type: "found"; id: string; files: { raw: string }[] }
  | NewTabAnswer
  | Answer;

type Greeting =
  | { type: "compare"; code: string; laptop: string; server?: boolean }
  | { type: "refused" }
  | { type: "allowed"; token: string }
  | { type: "welcome"; start_id: string; laptop: string; files?: boolean; arranges_tabs?: boolean; server?: boolean }
  | { type: "tick" };

export type Status =
  | { state: "open" }
  | { state: "compare"; code: string; laptop: string; isServer: boolean }
  | { state: "refused" }
  /** Another laptop runs tabmux, but does not know this phone. */
  | { state: "found" }
  /** `reason` is set if the laptop answered, but not with a connection. */
  | { state: "lost"; since: number; reason: string | null };

export interface LinkHooks {
  onWelcome: (startId: string, laptop: string, can: { showsFiles: boolean; arrangesTabs: boolean; isServer: boolean }) => void;
  onMessage: (message: FromLaptop) => void;
  onOutput: (bytes: Uint8Array) => void;
  onStatus: (status: Status) => void;
}

/** A laptop that did not send the page. Nobody there is asked until the user wants to. */
export interface Elsewhere {
  /** With the port. */
  address: string;
  tokenKey: string;
}

const TOKEN_KEY = "token";
/** `tabmuxd` says something every 3 seconds. */
const SILENCE_MS = 9_000;
const SILENCE_AFTER_SLEEP_MS = 4_000;
const MAX_PAUSE_MS = 5_000;
/** Most computers that do not know this phone do not run tabmux at all. */
const PAUSE_FOR_STRANGERS_MS = 20_000;

/** Keeps a connection to the laptop, and opens a new one whenever it breaks. */
export class Link {
  private status: Status = { state: "lost", since: performance.now(), reason: null };
  private socket: WebSocket | null = null;
  private heardAt = 0;
  private failures = 0;
  private timer: number | undefined;
  private watch: number | undefined;
  /** The user wants to be allowed there. */
  private asking = false;
  private readonly onOnline = () => this.wake();

  constructor(private readonly hooks: LinkHooks, private readonly elsewhere: Elsewhere | null = null) {}

  public start(): void {
    this.connect();
    // A dead connection looks like a quiet one.
    this.watch = window.setInterval(() => {
      if (this.socket && performance.now() - this.heardAt > SILENCE_MS) this.lose();
    }, 1000);
    window.addEventListener("online", this.onOnline);
  }

  public stop(): void {
    this.hangUp();
    window.clearInterval(this.watch);
    window.removeEventListener("online", this.onOnline);
  }

  /** The laptop has allowed this phone before. */
  public get isAllowed(): boolean {
    return this.token !== null;
  }

  /** Its address in the Tailscale network can change. */
  public set address(address: string) {
    if (this.elsewhere) this.elsewhere.address = address;
  }

  /** With the port. */
  public get host(): string {
    return this.elsewhere?.address ?? location.host;
  }

  private get token(): string | null {
    return localStorage.getItem(this.tokenKey);
  }

  private get tokenKey(): string {
    return this.elsewhere?.tokenKey ?? TOKEN_KEY;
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
    if (this.isSettled) return;
    if (this.socket && performance.now() - this.heardAt < SILENCE_AFTER_SLEEP_MS) return;
    this.failures = 0;
    this.lose();
    this.connect();
  }

  /** Asks to be allowed. */
  public ask(): void {
    this.asking = true;
    this.update({ state: "lost", since: performance.now(), reason: null });
    this.connect();
  }

  /** The user does not want to be allowed any more. */
  public stopAsking(): void {
    this.asking = false;
    if (this.isOpen) return;
    this.hangUp();
    this.update({ state: "found" });
  }

  /** Nothing happens until the user wants it. */
  private get isSettled(): boolean {
    return this.status.state === "refused" || this.status.state === "found";
  }

  private connect(): void {
    this.hangUp();
    const socket = new WebSocket(`ws://${this.host}/ws`);
    socket.binaryType = "arraybuffer";
    this.socket = socket;
    this.heardAt = performance.now();
    let answered = false;
    socket.onopen = () => {
      answered = true;
      const { token } = this;
      const quiet = this.elsewhere !== null && !this.asking;
      if (quiet && !token) {
        this.hangUp();
        this.update({ state: "found" });
        return;
      }
      socket.send(JSON.stringify({ type: "hello", token, images: true, ...(quiet && { ask: false }) }));
    };
    socket.onmessage = (ev) => {
      this.heardAt = performance.now();
      if (typeof ev.data === "string") this.receive(JSON.parse(ev.data) as FromLaptop | Greeting);
      else this.hooks.onOutput(new Uint8Array(ev.data as ArrayBuffer));
    };
    socket.onclose = () => {
      this.lose();
      if (!answered && !this.elsewhere) void this.findReason();
    };
  }

  private receive(message: FromLaptop | Greeting): void {
    switch (message.type) {
      case "tick":
        this.socket?.send(JSON.stringify({ type: "tick" }));
        break;
      case "compare":
        this.update({ state: "compare", code: message.code, laptop: message.laptop, isServer: message.server ?? false });
        break;
      case "refused":
        if (this.elsewhere && !this.asking) {
          localStorage.removeItem(this.tokenKey);
          this.update({ state: "found" });
        } else this.update({ state: "refused" });
        this.asking = false;
        break;
      case "allowed":
        localStorage.setItem(this.tokenKey, message.token);
        break;
      case "welcome":
        this.failures = 0;
        this.asking = false;
        this.update({ state: "open" });
        this.hooks.onWelcome(message.start_id, message.laptop, {
          showsFiles: message.files ?? false, arrangesTabs: message.arranges_tabs ?? false, isServer: message.server ?? false,
        });
        break;
      default:
        this.hooks.onMessage(message);
    }
  }

  private hangUp(): void {
    window.clearTimeout(this.timer);
    if (!this.socket) return;
    this.socket.onopen = this.socket.onmessage = this.socket.onclose = null;
    this.socket.close();
    this.socket = null;
  }

  private lose(): void {
    this.hangUp();
    if (this.isSettled) return;
    if (this.status.state !== "lost") {
      this.update({ state: "lost", since: performance.now(), reason: null });
    }
    const isStranger = this.elsewhere !== null && !this.isAllowed && !this.asking;
    const pause = isStranger ? PAUSE_FOR_STRANGERS_MS : Math.min(MAX_PAUSE_MS, 250 * 2 ** this.failures++);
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
