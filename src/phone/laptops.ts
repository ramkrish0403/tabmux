import type { StaysAwake } from "../types";
import { Link, type FromLaptop, type LaptopInfo, type PhoneWorkspace, type Status } from "./link";
import { Outbox } from "./outbox";

export interface LaptopHooks {
  onWelcome: (laptop: Laptop) => void;
  onMessage: (laptop: Laptop, message: FromLaptop) => void;
  onOutput: (laptop: Laptop, bytes: Uint8Array) => void;
  onStatus: (laptop: Laptop) => void;
  onOutbox: (laptop: Laptop) => void;
  onReturned: (tabId: string, text: string, reason: string) => void;
}

const SAVED_KEY = "laptops";

/** One laptop, with a connection of its own. */
export class Laptop {
  public name: string;
  /** Whether Tailscale sees it. */
  public online: boolean;
  public workspaces: PhoneWorkspace[] | null = null;
  public status: Status = { state: "lost", since: performance.now(), reason: null };
  /** The run of `tabmuxd` it is connected to. */
  public startId: string | null = null;
  /** Its version can show files here. */
  public showsFiles = false;
  /** Its version can pin and move tabs. */
  public arrangesTabs = false;
  /** While it is connected, if its version can be asked for it. */
  public staysAwake: StaysAwake | null = null;
  /** It has no window where somebody could answer. */
  public isServer: boolean;
  public readonly link: Link;
  public readonly outbox: Outbox;
  /** Empty for the one that the page came from. */
  public readonly id: string;

  constructor(hooks: LaptopHooks, info: LaptopInfo | null = null) {
    const id = info?.id ?? "";
    this.id = id;
    this.name = info?.name ?? "";
    this.online = info?.online ?? true;
    this.isServer = info?.server ?? false;
    this.link = new Link({
      onWelcome: (startId, name, { showsFiles, arrangesTabs, isServer }) => {
        this.name = name;
        this.showsFiles = showsFiles;
        this.arrangesTabs = arrangesTabs;
        this.isServer = isServer;
        this.startId = startId;
        this.outbox.connected(startId);
        hooks.onWelcome(this);
      },
      onMessage: (message) => {
        if (message.type === "state") this.workspaces = message.workspaces;
        if (message.type === "stays_awake") this.staysAwake = { when: message.when, ignores_lid: message.ignores_lid };
        hooks.onMessage(this, message);
      },
      onOutput: (bytes) => hooks.onOutput(this, bytes),
      onStatus: (status) => {
        this.status = status;
        if (status.state === "compare") this.isServer = status.isServer;
        if (status.state !== "open") {
          this.startId = null;
          this.staysAwake = null;
          this.outbox.disconnected();
        }
        // It no longer knows this phone, so what it showed is not for this phone either.
        if (status.state === "found" || status.state === "refused") this.workspaces = null;
        hooks.onStatus(this);
      },
    }, info && { address: withPort(info.address), tokenKey: `token:${id}` });
    const named = (key: string) => (id ? `${key}:${id}` : key);
    const storage = {
      getItem: (key: string) => localStorage.getItem(named(key)),
      setItem: (key: string, value: string) => localStorage.setItem(named(key), value),
    };
    this.outbox = new Outbox(storage, {
      send: (request) => this.link.send(request),
      onChanged: () => hooks.onOutbox(this),
      onReturned: hooks.onReturned,
    });
  }

  public get isOpen(): boolean {
    return this.status.state === "open";
  }

  /** What to call it, and its sign. */
  public get kind(): "laptop" | "server" {
    return this.isServer ? "server" : "laptop";
  }

  public update({ name, address, online, server }: LaptopInfo): void {
    const isBack = online && !this.online;
    this.online = online;
    if (!this.isOpen) [this.name, this.isServer] = [name, server ?? false];
    this.link.address = withPort(address);
    if (isBack && this.status.state === "lost") this.link.wake();
  }
}

/** All laptops that this page can show. They do not know of the page's other
 * connections, so one that sleeps does not disturb the rest. */
export class Laptops {
  /** The one that the page came from. */
  public readonly own: Laptop;
  private others: Laptop[] = [];

  constructor(private readonly hooks: LaptopHooks) {
    this.own = new Laptop(hooks);
  }

  public start(): void {
    this.own.link.start();
    const saved = JSON.parse(localStorage.getItem(SAVED_KEY) ?? "[]") as LaptopInfo[];
    for (const info of saved) {
      const laptop = new Laptop(this.hooks, info);
      if (laptop.link.isAllowed) this.add(laptop);
    }
  }

  public get all(): Laptop[] {
    return [this.own, ...this.others];
  }

  /** Those worth a word. The others may not even run tabmux. */
  public get shown(): Laptop[] {
    return this.all.filter((l) => l === this.own || l.status.state !== "lost" || l.link.isAllowed);
  }

  public find(id: string): Laptop | null {
    return this.all.find((l) => l.id === id) ?? null;
  }

  /** What the laptop of this page says about the others. */
  public update(infos: LaptopInfo[]): void {
    localStorage.setItem(SAVED_KEY, JSON.stringify(infos));
    for (const laptop of this.others) {
      if (!infos.some((info) => info.id === laptop.id)) laptop.link.stop();
    }
    this.others = this.others.filter((l) => infos.some((info) => info.id === l.id));
    for (const info of infos) {
      const known = this.others.find((l) => l.id === info.id);
      if (known) known.update(info);
      else this.add(new Laptop(this.hooks, info));
    }
    this.others.sort((a, b) => a.name.localeCompare(b.name));
  }

  private add(laptop: Laptop): void {
    this.others.push(laptop);
    laptop.link.start();
  }
}

function withPort(address: string): string {
  return location.port ? `${address}:${location.port}` : address;
}
