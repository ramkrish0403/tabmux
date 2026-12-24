import { backend, run } from "./backend";
import { h, icon } from "./dom";
import type { FolderDto, LaptopDto } from "./types";

interface PanelHooks {
  /** The place of a laptop in the sidebar. */
  row: (laptopId: string) => DOMRect | null;
  /** Where the panel is now, or null once it closed. Web pages make room for it. */
  placed: (panel: DOMRect | null) => void;
  opened: () => void;
  closed: () => void;
}

type Shown =
  | { what: "connect"; laptop: LaptopDto; asked: boolean }
  | { what: "folder"; laptop: LaptopDto; folder: FolderDto | null; problem: string };

interface Connecting {
  text: string;
  code?: string;
  /** Shows the number there, if nothing does yet. */
  command?: string;
  over?: boolean;
}

/** What to say while a laptop is being connected, or null once that is over. */
export function connecting(laptop: LaptopDto | null, name: string, asked: boolean): Connecting | null {
  switch (laptop?.status) {
    case undefined:
      return { text: `${name} does not answer. Is tabmux still running there?`, over: true };
    case "found":
      return asked ? { text: `${name} did not allow it.`, over: true } : { text: `Asking ${name}…` };
    case "asking":
      if (!laptop.code) return { text: `Asking ${name}…` };
      return {
        text: `${laptop.server
          ? `Check that the terminal of ${name} shows the same number, then type y there.`
          : `Check that ${name} shows the same number, then choose Allow there.`} You only do this once, and it works in both directions.`,
        code: laptop.code,
        ...(laptop.server ? { command: "tabmux server allow" } : {}),
      };
    default:
      return null;
  }
}

/** Opens beside the sidebar, to connect another laptop or to choose a folder there. */
export class LaptopPanel {
  public readonly element = h("div", { class: "pop laptop-panel", role: "dialog", hidden: true });
  private shown: Shown | null = null;

  constructor(root: HTMLElement, private readonly hooks: PanelHooks) {
    root.appendChild(this.element);
    // Leaves the keyboard where it is.
    this.element.addEventListener("mousedown", (ev) => ev.preventDefault());
    document.addEventListener("mousedown", (ev) => {
      if (this.isOpen && !this.element.contains(ev.target as Node)) this.close();
    });
    window.addEventListener("keydown", (ev) => {
      if (ev.key !== "Escape" || !this.isOpen) return;
      ev.preventDefault();
      ev.stopPropagation();
      this.close();
    }, true);
    window.addEventListener("resize", () => this.place());
  }

  public get isOpen(): boolean {
    return this.shown !== null;
  }

  public connect(laptop: LaptopDto): void {
    if (laptop.status === "found") run(backend.connectLaptop(laptop.id));
    this.open({ what: "connect", laptop, asked: laptop.status === "asking" });
  }

  public chooseFolder(laptop: LaptopDto): void {
    this.open({ what: "folder", laptop, folder: null, problem: "" });
    void this.goTo(null);
  }

  /** Call with every new state, after the sidebar was drawn. */
  public update(laptops: LaptopDto[]): void {
    const { shown } = this;
    if (!shown) return;
    const now = laptops.find((l) => l.id === shown.laptop.id) ?? null;
    if (shown.what === "folder") {
      if (now?.status !== "open") this.close();
      return;
    }
    if (now?.status === "asking") shown.asked = true;
    if (connecting(now, shown.laptop.name, shown.asked)) this.draw(now);
    else this.close();
  }

  public close(): void {
    if (!this.shown) return;
    this.shown = null;
    this.element.hidden = true;
    this.hooks.placed(null);
    this.hooks.closed();
  }

  private open(shown: Shown): void {
    this.hooks.opened();
    this.shown = shown;
    this.element.hidden = false;
    this.draw(shown.laptop);
  }

  private async goTo(path: string | null): Promise<void> {
    const { shown } = this;
    if (shown?.what !== "folder") return;
    try {
      const folder = await backend.listFolder(shown.laptop.id, path);
      Object.assign(shown, { folder, problem: "" });
    } catch (err) {
      shown.problem = String(err);
    }
    if (this.shown === shown) this.draw(shown.laptop);
  }

  private draw(laptop: LaptopDto | null): void {
    const { shown } = this;
    if (!shown) return;
    const nodes = shown.what === "connect"
      ? this.connection(laptop, shown.laptop, shown.asked)
      : this.folders(shown.laptop, shown.folder, shown.problem);
    this.element.replaceChildren(...nodes);
    this.place();
  }

  private connection(now: LaptopDto | null, laptop: LaptopDto, asked: boolean): Node[] {
    const state = connecting(now, laptop.name, asked);
    if (!state) return [];
    const stop = () => {
      if (!state.over) run(backend.stopConnecting(laptop.id));
      this.close();
    };
    return [
      h("h2", {}, `Connect ${laptop.name}`),
      h("p", {}, state.text),
      ...(state.code ? [h("strong", {}, state.code)] : []),
      ...(state.command ? [h("p", {}, "No number there? Run ", h("code", {}, state.command), " on it.")] : []),
      h("footer", {}, button(state.over ? "Close" : "Not now", "button", stop)),
    ];
  }

  private folders(laptop: LaptopDto, folder: FolderDto | null, problem: string): Node[] {
    const cancel = button("Cancel", "button", () => this.close());
    const nodes: Node[] = [h("h2", {}, `New workspace on ${laptop.name}`)];
    if (!folder) return [...nodes, h("p", {}, problem || "Looking for your folders…"), h("footer", {}, cancel)];

    const { path, label, parent } = folder;
    const up = button("", "up", () => void this.goTo(parent ?? null), "One folder up");
    up.append(icon("back", 2));
    const list = h("div", { class: "laptop-folders" },
      ...folder.folders.map((name) => {
        const into = button(name, "", () => void this.goTo(`${path === "/" ? "" : path}/${name}`));
        into.append(icon("chevron", 2));
        return into;
      }),
      folder.folders.length === 0 && h("p", {}, "No folders in here."),
    );
    const start = button(`Open ${path.split("/").pop() || "/"}`, "button go", async () => {
      start.disabled = true;
      try {
        await backend.createWorkspace(undefined, path, laptop.id);
        this.close();
      } catch (err) {
        start.disabled = false;
        void backend.showMessage(String(err));
      }
    });
    return [
      ...nodes,
      h("p", {}, problem || "Choose a folder there."),
      h("section", {}, h("header", {}, parent && up, h("span", { title: path }, label)), list),
      h("footer", {}, cancel, start),
    ];
  }

  /** Level with the laptop in the sidebar, or higher if it would not fit in the window.
   * Call after the sidebar changed. */
  public place(): void {
    if (!this.shown) return;
    const row = this.hooks.row(this.shown.laptop.id);
    if (!row) return;
    const lowest = window.innerHeight - 8 - this.element.offsetHeight;
    this.element.style.left = `${Math.round(row.right + 4)}px`;
    this.element.style.top = `${Math.round(Math.max(8, Math.min(row.top, lowest)))}px`;
    this.hooks.placed(this.element.getBoundingClientRect());
  }
}

function button(text: string, className: string, action: () => void, label?: string): HTMLButtonElement {
  const element = h("button", { class: className, title: label ?? false, "aria-label": label ?? false }, text);
  element.addEventListener("click", action);
  return element;
}
