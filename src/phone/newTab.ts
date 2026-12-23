import { h, icon } from "../dom";
import { AGENTS } from "../tabIcons";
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
  send: (request: Create | { type: "folder"; path: string | null }) => boolean;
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
  private workspaces: PhoneWorkspace[] = [];
  /** Null while a folder for a new workspace is chosen. */
  private workspaceId: string | null = null;
  private folder: Extract<FolderAnswer, { type: "folder" }> | null = null;
  private folderProblem = "";
  private agent: string | null;
  /** Sent and not answered yet, with the run of `tabmuxd` that got it. */
  private pending: { request: Create; startId: string } | null = null;
  private startId: string | null = null;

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

  public open(workspaceId: string | null): void {
    this.element.hidden = false;
    this.problem.textContent = "";
    this.workspaceId = workspaceId ?? this.workspaces[0]?.id ?? null;
    if (this.workspaceId === null) this.browse(this.folder?.path ?? null);
    this.box.value = localStorage.getItem(TEXT_KEY) ?? "";
    this.draw();
    this.body.scrollTop = 0;
    this.fitBox();
  }

  public hide(): void {
    this.element.hidden = true;
    this.box.blur();
  }

  public update(workspaces: PhoneWorkspace[]): void {
    const names = (list: PhoneWorkspace[]) => JSON.stringify(list.map((ws) => [ws.id, ws.name]));
    const changed = names(workspaces) !== names(this.workspaces);
    this.workspaces = workspaces;
    if (!changed) return;
    // The chosen one was closed on the laptop.
    if (this.workspaceId && !workspaces.some((ws) => ws.id === this.workspaceId)) {
      this.workspaceId = workspaces[0]?.id ?? null;
    }
    if (this.isOpen) this.draw();
  }

  /** `tabmuxd` opens a tab once for each ID, so asking the same run again is safe. */
  public connected(startId: string): void {
    this.startId = startId;
    if (this.pending && this.pending.startId !== startId) {
      this.finish("tabmux was restarted meanwhile. Check whether the tab is there before you try again.");
    } else if (this.pending) {
      this.hooks.send(this.pending.request);
    }
    if (this.isOpen && this.workspaceId === null) this.browse(this.folder?.path ?? null);
    this.draw();
  }

  public disconnected(): void {
    this.startId = null;
    this.draw();
  }

  /** Whether the answer was meant for this sheet. */
  public answered(answer: NewTabAnswer | { type: "failed"; id: string; reason: string }): boolean {
    switch (answer.type) {
      case "folder":
        this.folder = answer;
        this.folderProblem = "";
        this.draw();
        this.folders.scrollTop = 0;
        return true;
      case "no_folder":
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
    if (this.pending || this.startId === null) return;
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
    if (!this.hooks.send(request)) return;
    this.pending = { request, startId: this.startId };
    this.problem.textContent = "";
    this.box.blur();
    this.draw();
  }

  private browse(path: string | null): void {
    this.hooks.send({ type: "folder", path });
  }

  // ---- Drawing --------------------------------------------------------------

  private draw(): void {
    const isNew = this.workspaceId === null;
    const chip = (content: (Node | string)[], chosen: boolean, choose: () => void) => {
      const button = h("button", { type: "button", class: "chip", "aria-pressed": String(chosen) }, ...content);
      button.addEventListener("click", () => {
        choose();
        this.draw();
      });
      return button;
    };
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
    this.go.disabled = !place || this.pending !== null || this.startId === null;
  }

  private fitBox(): void {
    this.box.style.height = "auto";
    this.box.style.height = `${this.box.scrollHeight + 2}px`;
  }
}
