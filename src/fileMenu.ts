import { ageText } from "./agentState";
import { h, icon } from "./dom";
import { fileGroups } from "./files";
import { title, type Popup } from "./popup";
import type { ListedFile, WorkspaceDto } from "./types";

interface FileMenuHooks {
  list: (workspaceId: string) => Promise<ListedFile[]>;
  open: (ws: WorkspaceDto, file: ListedFile) => void;
  /** The files of a workspace changed. */
  changed: () => void;
}

/** How old a list may be when something else changes. */
const FRESH_MS = 4000;
const LOOK_AGAIN_MS = 15_000;

/** The button at the end of the tabs, and the list of files that it opens. */
export class FileMenu {
  private ws: WorkspaceDto | null = null;
  private readonly lists = new Map<string, ListedFile[]>();
  private readonly asked = new Map<string, number>();
  private drawn = "";

  constructor(
    private readonly button: HTMLElement,
    private readonly popup: Popup,
    private readonly hooks: FileMenuHooks,
  ) {
    button.addEventListener("click", () => this.toggle());
    window.setInterval(() => {
      if (this.ws && document.visibilityState === "visible") void this.load(this.ws.id, LOOK_AGAIN_MS / 2);
    }, LOOK_AGAIN_MS);
  }

  /** The workspace on screen, or null if its files cannot be listed. */
  public show(ws: WorkspaceDto | null): void {
    this.ws = ws;
    this.draw();
    if (ws) void this.load(ws.id);
  }

  public of(workspaceId: string): readonly ListedFile[] {
    return this.lists.get(workspaceId) ?? [];
  }

  /** Asks again unless that was a moment ago. */
  public async load(workspaceId: string, freshMs = FRESH_MS): Promise<void> {
    const now = performance.now();
    if (now - (this.asked.get(workspaceId) ?? -Infinity) < freshMs) return;
    this.asked.set(workspaceId, now);
    try {
      const files = await this.hooks.list(workspaceId);
      const isNew = JSON.stringify(files) !== JSON.stringify(this.of(workspaceId));
      this.lists.set(workspaceId, files);
      if (!isNew) return;
      if (this.ws?.id === workspaceId) this.draw();
      this.hooks.changed();
    } catch {
      // Another laptop may be away. The next time may work.
    }
  }

  /** Call after a file was opened, because that changes the order. */
  public opened(workspaceId: string): void {
    void this.load(workspaceId, 0);
  }

  public prune(workspaceIds: ReadonlySet<string>): void {
    for (const map of [this.lists, this.asked]) {
      for (const id of map.keys()) if (!workspaceIds.has(id)) map.delete(id);
    }
  }

  private draw(): void {
    const files = this.ws ? this.of(this.ws.id) : [];
    // Most news is about something else, and the list may be scrolled or in use.
    const key = JSON.stringify([this.ws?.id, this.ws?.name, files]);
    if (key === this.drawn) return;
    this.drawn = key;
    this.button.hidden = files.length === 0;
    this.button.replaceChildren(icon("file", 2), "Files", h("small", {}, String(files.length)));
    this.popup.update(() => {
      if (!this.popup.shows("files")) return;
      const scrolled = () => this.popup.element.querySelector(".scrolls");
      const top = scrolled()?.scrollTop ?? 0;
      this.popup.draw(this.content());
      scrolled()?.scrollTo({ top });
    });
  }

  private toggle(): void {
    if (!this.ws) return;
    this.popup.toggle({ name: "files", at: this.button, className: "file-list", content: this.content() });
    void this.load(this.ws.id, 1000);
  }

  private content(): Node[] {
    const { ws } = this;
    if (!ws) return [];
    const groups = fileGroups(this.of(ws.id)).map(([name, files]) => [
      h("h6", {}, name),
      ...files.map((file) => this.popup.choice({
        text: file.name, sub: file.folder, icon: icon(file.kind === "image" ? "image" : "file", 2),
        key: ageText(file.modified_ms, Date.now()), action: () => this.hooks.open(ws, file),
      })),
    ]);
    return [title("Files", ws.name), h("div", { class: "scrolls" }, ...groups.flat())];
  }
}
