import { h, icon } from "../dom";
import { AGENTS } from "../tabIcons";
import type { Laptop } from "./laptops";
import type { PhoneWorkspace } from "./link";
import { newId } from "./outbox";

/** A folder on the laptop, with the names of those in it. */
export type FolderAnswer =
  | { type: "folder"; path: string; label: string; parent: string | null; folders: string[] }
  | { type: "no_folder"; reason: string };

export type NewTabAnswer = { type: "created"; id: string; tab_id: string } | FolderAnswer;

interface Create {
  type: "create";
  id: string;
  workspace_id: string | null;
  folder: string | null;
  name: string;
  agent: string | null;
  text: string;
}

interface Hooks {
  close: () => void;
  /** The tab is open, and the page knows it already. */
  created: (tabId: string) => void;
}

/** What can be started, by the name `tabmuxd` knows. */
const TOOLS: [string | null, string][] = [
  ["claude", "Claude"], ["codex", "Codex"], ["agy", "Agy"], ["pi", "Pi"], [null, "Terminal"],
];
const TEXT_KEY = "new-tab-text";
const TOOL_KEY = "new-tab-tool";
const MAX_NAME = 26;

/** The first words of a message, short enough for a tab. */
export function nameFrom(text: string): string {
  const words = text.trim().split("\n")[0]!.trim().split(/\s+/);
  let name = words.shift()!.slice(0, MAX_NAME);
  for (const word of words) {
    if (name.length + 1 + word.length > MAX_NAME) break;
    name += ` ${word}`;
  }
  return name;
}

/** Slides in from below: where to open a new tab, and what to start in it. */
export class NewTab {
  private laptops: Laptop[] = [];
  private laptop: Laptop | null = null;
  /** What is drawn, to notice changes. */
  private drawn = "";
  /** Null while a folder for a new workspace is chosen. */
  private workspaceId: string | null = null;
  private folder: Extract<FolderAnswer, { type: "folder" }> | null = null;
  private folderProblem = "";
  private agent: string | null;
  /** Sent and not answered yet, with the run of `tabmuxd` that got it. */
  private pending: { request: Create; laptop: Laptop; startId: string } | null = null;

  private readonly laptopChips = h("div", { class: "chips" });
  private readonly laptopPart = h("div", {}, h("h2", {}, "Laptop"), this.laptopChips);
  private readonly chips = h("div", { class: "chips" });
  private readonly path = h("button", { type: "button", class: "path" });
  private readonly folders = h("div", { class: "folders" });
  private readonly browser = h("div", { class: "browser" }, this.path, this.folders);
  private readonly tools = h("div", { class: "tools" });
  private readonly asks = h("h2", {});
  private readonly box = h("textarea", { rows: "2", "aria-label": "First message", autocapitalize: "sentences" });
  private readonly body: HTMLElement;
  private readonly problem = h("p", { class: "problem", role: "status" });
  private readonly go = h("button", { type: "button", class: "go" });
  public readonly element: HTMLElement;

  constructor(private readonly hooks: Hooks) {
    // The terminal has no name of its own, so it is saved as "".
    const saved = localStorage.getItem(TOOL_KEY);
    this.agent = (TOOLS.find(([id]) => (id ?? "") === saved) ?? TOOLS[0]!)[0];
    const veil = h("div", { class: "veil" });
    const close = h("button", { type: "button", class: "close", "aria-label": "Close" }, icon("close"));
    this.body = h("div", { class: "scroll" },
      this.laptopPart,
      h("h2", {}, "Workspace"), this.chips, this.browser,
      h("h2", {}, "Start"), this.tools,
      this.asks, this.box,
    );
    this.element = h("div", { class: "new", hidden: true }, veil,
      h("div", { class: "sheet", role: "dialog", "aria-label": "New tab" },
        h("header", {}, "New tab", close), this.body, this.problem, this.go));
    for (const button of [veil, close]) button.addEventListener("click", () => this.hooks.close());
    this.path.addEventListener("click", () => this.folder?.parent && this.browse(this.folder.parent));
    this.box.addEventListener("input", () => {
      localStorage.setItem(TEXT_KEY, this.box.value);
      this.fitBox();
    });
    this.go.addEventListener("click", () => this.start());
  }

  public get isOpen(): boolean {
    return !this.element.hidden;
  }

  /** Without a laptop, it is the first one that is connected. */
  public open(laptop: Laptop | null, workspaceId: string | null): void {
    this.element.hidden = false;
    this.problem.textContent = "";
    this.choose(laptop ?? this.laptops.find((l) => l.isOpen) ?? null, workspaceId);
    this.box.value = localStorage.getItem(TEXT_KEY) ?? "";
    this.draw();
    this.body.scrollTop = 0;
    this.fitBox();
  }

  public hide(): void {
    this.element.hidden = true;
    this.box.blur();
  }

  /** Something about the laptops has changed. */
  public update(laptops: Laptop[]): void {
    this.laptops = laptops;
    if (!this.isOpen) return;
    if (!this.laptop) this.choose(laptops.find((l) => l.isOpen) ?? null, null);
    // The chosen one was closed on the laptop.
    if (this.workspaceId && !this.workspaces.some((ws) => ws.id === this.workspaceId)) {
      this.workspaceId = this.workspaces[0]?.id ?? null;
      if (this.workspaceId === null) this.browse(null);
    }
    if (this.state() !== this.drawn) this.draw();
  }

  /** `tabmuxd` opens a tab once for each ID, so asking the same run again is safe. */
  public connected(laptop: Laptop): void {
    if (this.pending?.laptop === laptop) {
      if (this.pending.startId === laptop.startId) laptop.link.send(this.pending.request);
      else this.finish("tabmux was restarted meanwhile. Check whether the tab is there before you try again.");
    }
    if (this.isOpen && this.laptop === laptop && this.workspaceId === null) this.browse(this.folder?.path ?? null);
  }

  /** Whether the answer was meant for this sheet. */
  public answered(laptop: Laptop, answer: NewTabAnswer | { type: "failed"; id: string; reason: string }): boolean {
    switch (answer.type) {
      case "folder":
        if (laptop !== this.laptop) return true;
        this.folder = answer;
        this.folderProblem = "";
        this.draw();
        this.folders.scrollTop = 0;
        return true;
      case "no_folder":
        if (laptop !== this.laptop) return true;
        this.folderProblem = answer.reason;
        this.draw();
        return true;
    }
    if (answer.id !== this.pending?.request.id) return false;
    if (answer.type === "failed") {
      this.finish(answer.reason);
      return true;
    }
    localStorage.removeItem(TEXT_KEY);
    this.finish("");
    // Somebody who closed it meanwhile wants to stay where they are.
    if (this.isOpen) this.hooks.created(answer.tab_id);
    return true;
  }

  /** The phone's keyboard came or went. */
  public settle(): void {
    if (document.activeElement === this.box) this.box.scrollIntoView({ block: "nearest" });
  }

  private finish(problem: string): void {
    this.pending = null;
    this.problem.textContent = problem;
    this.draw();
  }

  private start(): void {
    const { laptop } = this;
    if (this.pending || !laptop?.startId) return;
    const text = this.box.value.trim();
    const request: Create = {
      type: "create",
      id: newId(),
      workspace_id: this.workspaceId,
      folder: this.workspaceId === null ? (this.folder?.path ?? null) : null,
      name: nameFrom(text),
      agent: this.agent,
      text,
    };
    if (!laptop.link.send(request)) return;
    this.pending = { request, laptop, startId: laptop.startId };
    this.problem.textContent = "";
    this.box.blur();
    this.draw();
  }

  private browse(path: string | null): void {
    this.laptop?.link.send({ type: "folder", path });
  }

  private get workspaces(): PhoneWorkspace[] {
    return this.laptop?.workspaces ?? [];
  }

  private choose(laptop: Laptop | null, workspaceId: string | null): void {
    if (laptop !== this.laptop) {
      this.folder = null;
      this.folderProblem = "";
    }
    this.laptop = laptop;
    this.workspaceId = workspaceId ?? this.workspaces[0]?.id ?? null;
    if (this.workspaceId === null) this.browse(this.folder?.path ?? null);
  }

  private state(): string {
    return JSON.stringify([this.laptops.map((l) => [l.id, l.name, l.isOpen]), this.workspaces.map((ws) => [ws.id, ws.name])]);
  }

  // ---- Drawing --------------------------------------------------------------

  private draw(): void {
    this.drawn = this.state();
    const isNew = this.workspaceId === null;
    const chip = (content: (Node | string)[], chosen: boolean, choose: () => void) => {
      const button = h("button", { type: "button", class: "chip", "aria-pressed": String(chosen) }, ...content);
      button.addEventListener("click", () => {
        choose();
        this.draw();
      });
      return button;
    };
    const laptops = this.laptops.filter((l) => l.isOpen || l === this.laptop);
    this.laptopPart.hidden = laptops.length < 2;
    this.laptopChips.replaceChildren(
      ...laptops.map((l) => chip([h("i", { class: l.isOpen ? "dot up" : "dot" }), h("span", {}, l.name)], l === this.laptop, () => this.choose(l, null))),
    );
    this.chips.replaceChildren(
      ...this.workspaces.map((ws) => chip([h("span", {}, ws.name)], ws.id === this.workspaceId, () => { this.workspaceId = ws.id; })),
      chip([icon("plus"), h("span", {}, "New workspace")], isNew, () => {
        this.workspaceId = null;
        if (!this.folder) this.browse(null);
      }),
    );
    this.browser.hidden = !isNew;
    if (isNew) this.drawFolder();
    this.tools.replaceChildren(...TOOLS.map(([id, name]) => {
      const agent = id ? AGENTS[id] : undefined;
      const picture = agent ? h("img", { src: agent.logo, alt: "" }) : icon("shell", 2);
      const button = h("button", { type: "button", "aria-pressed": String(id === this.agent) }, picture, name);
      button.addEventListener("click", () => {
        this.agent = id;
        localStorage.setItem(TOOL_KEY, id ?? "");
        this.draw();
      });
      return button;
    }));
    this.asks.textContent = this.agent ? "First message, if you like" : "First command, if you like";
    this.box.placeholder = this.agent ? "What should it do?" : "npm test";
    this.drawGo();
  }

  private drawFolder(): void {
    const { folder } = this;
    this.path.replaceChildren(...(folder ? [folder.parent ? icon("send") : "", h("span", {}, folder.label)] : ["…"]));
    this.path.disabled = !folder?.parent;
    this.path.setAttribute("aria-label", folder ? `${folder.label}, go up` : "Loading");
    const rows = (folder?.folders ?? []).map((name) => {
      const row = h("button", { type: "button" }, icon("folder", 1.9), h("span", {}, name));
      row.addEventListener("click", () => this.browse(`${folder!.path === "/" ? "" : folder!.path}/${name}`));
      return row;
    });
    const notes = this.folderProblem
      ? [h("p", { class: "problem" }, this.folderProblem)]
      : folder && rows.length === 0 ? [h("p", {}, "No folders in here")] : [];
    this.folders.replaceChildren(...notes, ...rows);
  }

  private drawGo(): void {
    const place = this.workspaceId === null
      ? this.folder && (this.folder.path.split("/").pop() || "/")
      : this.workspaces.find((ws) => ws.id === this.workspaceId)?.name;
    const what = this.agent ? `Start ${AGENTS[this.agent]!.name}` : "Open a terminal";
    this.go.textContent = this.pending ? "Starting…" : `${what}${place ? ` in ${place}` : ""}`;
    this.go.disabled = !place || this.pending !== null || !this.laptop?.isOpen;
  }

  private fitBox(): void {
    this.box.style.height = "auto";
    this.box.style.height = `${this.box.scrollHeight + 2}px`;
  }
}
