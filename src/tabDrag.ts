import { h } from "./dom";
import { allWorkspaces, canArrange, laptopOf } from "./state";
import type { StateSnapshot, TabDto, WorkspaceDto } from "./types";

/** How far the mouse moves before a click becomes a drag. */
const THRESHOLD = 5;
/** How close to the edge of a list it scrolls, and how fast. */
const EDGE = 28;
const SCROLL_STEP = 7;

/** Where the tab would go if the mouse button were released now. */
type Goal =
  | { to: "bar" | "pins"; place: number }
  | { to: "workspace"; id: string }
  /** On another computer, where it cannot go. */
  | { to: "elsewhere" }
  | { to: "nowhere" };

interface Drag {
  ws: WorkspaceDto;
  tab: TabDto;
  /** Its item in the tab bar, if that shows it, and the bar as it was. */
  item: HTMLElement | undefined;
  items: HTMLElement[];
  /** Its row in the pinned ones, new if it is not pinned, and those as they were. */
  row: HTMLElement;
  rows: HTMLElement[];
  goal: Goal;
  /** Where the mouse is. */
  x: number;
  y: number;
}

interface TabDragHooks {
  state: () => StateSnapshot;
  icon: (tab: TabDto) => Element | null;
  /** How a tab looks among the pinned ones. */
  row: (ws: WorkspaceDto, tab: TabDto) => HTMLElement;
  started: () => void;
  move: (tab: TabDto, workspaceId: string, before: string | null) => Promise<void>;
  /** To this place among the other pinned ones. */
  pin: (tab: TabDto, place: number) => Promise<void>;
  /** The lists have to be drawn again. */
  ended: () => void;
}

/** Moves tabs with the mouse: along the bar, to a workspace, and into the pinned ones. It
 * changes the lists themselves, so nobody else may draw them until it ends. */
export class TabDrag {
  /** True until the daemon has done what was asked for, so nothing jumps back meanwhile. */
  public isBusy = false;
  private drag: Drag | null = null;
  private readonly ghost = h("div", { class: "drag-ghost", hidden: true });
  private readonly dropHere = h("div", { class: "drop-here" }, "Drop here to pin");
  /** The click after a drag means nothing. */
  private ignoresClick = false;

  public get isOn(): boolean {
    return this.drag !== null;
  }

  constructor(
    root: HTMLElement,
    private readonly bar: HTMLElement,
    private readonly list: HTMLElement,
    private readonly hooks: TabDragHooks,
  ) {
    root.append(this.ghost);
    for (const from of [bar, list]) from.addEventListener("pointerdown", (ev) => this.pressed(ev, from));
    window.addEventListener("click", (ev) => {
      if (!this.ignoresClick) return;
      ev.stopPropagation();
      ev.preventDefault();
    }, true);
  }

  private pressed(ev: PointerEvent, from: HTMLElement): void {
    const target = ev.target as Element;
    const id = target.closest<HTMLElement>("[data-tab]")?.dataset.tab;
    if (!id || ev.button !== 0 || ev.pointerType === "touch" || this.isBusy || target.closest("button, input")) return;
    const listeners = new AbortController();
    const on = <K extends keyof WindowEventMap>(type: K, action: (ev: WindowEventMap[K]) => void, capture = false) =>
      window.addEventListener(type, action, { signal: listeners.signal, capture });
    const end = (keep: boolean) => {
      listeners.abort();
      // The click itself comes right after this event.
      window.setTimeout(() => { this.ignoresClick = false; });
      this.end(keep);
    };
    on("pointermove", (move) => {
      if (!this.drag) {
        if (Math.hypot(move.clientX - ev.clientX, move.clientY - ev.clientY) < THRESHOLD || this.ignoresClick) return;
        if (!this.start(id)) return end(false);
        // Pages in a frame would keep the mouse to themselves.
        from.setPointerCapture(ev.pointerId);
      }
      Object.assign(this.drag!, { x: move.clientX, y: move.clientY });
      this.follow();
    });
    on("pointerup", () => end(true));
    on("pointercancel", () => end(false));
    on("blur", () => end(false));
    on("keydown", (key) => {
      if (key.key !== "Escape" || !this.drag) return;
      key.preventDefault();
      key.stopPropagation();
      // The mouse button is still down.
      this.end(false);
    }, true);
  }

  private start(id: string): boolean {
    const state = this.hooks.state();
    const ws = allWorkspaces(state).find((ws) => ws.tabs.some((tab) => tab.id === id));
    if (!ws || !canArrange(state, ws.id)) return false;
    const tab = ws.tabs.find((tab) => tab.id === id)!;
    this.hooks.started();
    const [items, rows] = [children(this.bar), children(this.pins)];
    const row = rows.find((row) => row.dataset.tab === id);
    this.drag = {
      ws, tab, items, item: items.find((item) => item.dataset.tab === id), rows, row: row ?? this.hooks.row(ws, tab),
      goal: { to: "nowhere" }, x: 0, y: 0,
    };
    this.ignoresClick = true;
    this.drag.item?.classList.add("held");
    this.drag.row.classList.add("held");
    const laptop = laptopOf(state, ws.id);
    for (const other of this.workspaceRows()) {
      other.classList.toggle("cannot", laptopOf(state, other.dataset.ws!)?.id !== laptop?.id);
    }
    this.ghost.replaceChildren(...[this.hooks.icon(tab), h("span", {}, tab.name), h("small", {})].filter((n) => n !== null));
    this.ghost.hidden = false;
    document.body.classList.add("dragging");
    this.slide(() => this.arrange(true));
    this.keepScrolling();
    return true;
  }

  /** Ends it, with the tab where it is now or where it was. */
  private end(keep: boolean): void {
    const { drag } = this;
    if (!drag) return;
    const change = keep ? this.change(drag) : null;
    if (!change) drag.goal = { to: "nowhere" };
    this.slide(() => this.arrange(false));
    this.drag = null;
    this.ghost.hidden = true;
    document.body.classList.remove("dragging");
    for (const element of [...this.workspaceRows(), ...drag.items, ...drag.rows, drag.row]) element.classList.remove("cannot", "drop", "held");
    this.isBusy = true;
    void (change ?? Promise.resolve()).finally(() => {
      this.isBusy = false;
      this.hooks.ended();
    });
  }

  /** What the drop asks for, or null if it changes nothing. */
  private change({ ws, tab, goal, items, rows, item, row }: Drag): Promise<void> | null {
    if (goal.to === "workspace") return this.hooks.move(tab, goal.id, null);
    if (goal.to === "bar") {
      if (items.indexOf(item!) === goal.place) return null;
      const next = item!.nextElementSibling as HTMLElement | null;
      return this.hooks.move(tab, ws.id, next?.dataset.tab ?? null);
    }
    if (goal.to !== "pins" || rows.indexOf(row) === goal.place) return null;
    return this.hooks.pin(tab, goal.place);
  }

  private follow(): void {
    const { x, y } = this.drag!;
    this.show(this.goalAt(x, y));
    // Beside the list, a web page would cover it.
    const { right } = this.list.getBoundingClientRect();
    const left = x < right ? Math.max(4, Math.min(x + 12, right - this.ghost.offsetWidth)) : x + 12;
    this.ghost.style.transform = `translate(${left}px, ${y + 16}px)`;
  }

  private goalAt(x: number, y: number): Goal {
    const { ws, item, row } = this.drag!;
    const bar = this.bar.getBoundingClientRect();
    if (x >= bar.left && y <= bar.bottom) {
      return item ? { to: "bar", place: passed(this.bar, item, "Left", x - bar.left) } : { to: "nowhere" };
    }
    const list = this.list.getBoundingClientRect();
    if (x > list.right || y < list.top || y > list.bottom) return { to: "nowhere" };
    const pins = this.pins.getBoundingClientRect();
    // The heading above them counts too.
    if (y > pins.top - 30 && y < pins.bottom + 4) return { to: "pins", place: passed(this.pins, row, "Top", y - pins.top) };
    const over = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-ws]");
    if (!over || over.dataset.ws === ws.id) return { to: "nowhere" };
    return over.classList.contains("cannot") ? { to: "elsewhere" } : { to: "workspace", id: over.dataset.ws! };
  }

  private show(goal: Goal): void {
    const drag = this.drag!;
    if (JSON.stringify(goal) === JSON.stringify(drag.goal)) return;
    drag.goal = goal;
    this.slide(() => this.arrange(true));
    const state = this.hooks.state();
    for (const row of this.workspaceRows()) row.classList.toggle("drop", goal.to === "workspace" && row.dataset.ws === goal.id);
    this.ghost.lastElementChild!.textContent = goal.to === "workspace"
      ? `to ${allWorkspaces(state).find((ws) => ws.id === goal.id)?.name}`
      : goal.to === "elsewhere"
        ? `stays on ${laptopOf(state, drag.ws.id)?.name ?? state.computer ?? "this laptop"}`
        : "";
  }

  /** Puts everything where it would be after the drop. A tab that is not pinned can be
   * offered a place among the pinned ones. */
  private arrange(offersPin: boolean): void {
    const { item, items, row, rows, goal } = this.drag!;
    const at = (list: HTMLElement[], moved: HTMLElement | undefined, to: Goal["to"]) => {
      if (goal.to !== to || !("place" in goal) || !moved) return list;
      const others = list.filter((other) => other !== moved);
      return [...others.slice(0, goal.place), moved, ...others.slice(goal.place)];
    };
    put(this.bar, at(items, item, "bar"));
    const pins = at(rows, row, "pins");
    put(this.pins, offersPin && !pins.includes(row) ? [...pins, this.dropHere] : pins);
    // Without anything in it, the section does not show.
    this.list.querySelector<HTMLElement>(".pinned-title")!.hidden = this.pins.children.length === 0;
  }

  /** Lets everything in the lists slide to where a change puts it. */
  private slide(change: () => void): void {
    const all = () => [this.bar, this.list, this.pins].flatMap(children);
    const before = new Map(all().map((element) => [element, [element.offsetLeft, element.offsetTop]]));
    change();
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    for (const element of all()) {
      const [x, y] = before.get(element) ?? [element.offsetLeft, element.offsetTop];
      const [byX, byY] = [x - element.offsetLeft, y - element.offsetTop];
      if (byX === 0 && byY === 0) continue;
      element.animate([{ transform: `translate(${byX}px, ${byY}px)` }, { transform: "none" }], { duration: 140, easing: "ease-out" });
    }
  }

  /** Scrolls a list while the mouse is at its edge. */
  private keepScrolling(): void {
    requestAnimationFrame(() => {
      if (!this.drag) return;
      const { x, y } = this.drag;
      const [bar, list] = [this.bar.getBoundingClientRect(), this.list.getBoundingClientRect()];
      const [left, top] = [this.bar.scrollLeft, this.list.scrollTop];
      if (y > 0 && y <= bar.bottom && x > bar.left - EDGE) this.bar.scrollLeft += step(x, bar.left, bar.right);
      else if (y > 0 && x <= list.right) this.list.scrollTop += step(y, list.top, list.bottom);
      if (this.bar.scrollLeft !== left || this.list.scrollTop !== top) this.follow();
      this.keepScrolling();
    });
  }

  private get pins(): HTMLElement {
    return this.list.querySelector<HTMLElement>(".pins")!;
  }

  private workspaceRows(): HTMLElement[] {
    return [...this.list.querySelectorAll<HTMLElement>("[data-ws]")];
  }
}

function children(list: HTMLElement): HTMLElement[] {
  return [...list.children] as HTMLElement[];
}

/** Fills a list without touching what is in the right place. */
function put(list: HTMLElement, items: HTMLElement[]): void {
  items.forEach((item, i) => {
    if (list.children[i] !== item) list.insertBefore(item, list.children[i] ?? null);
  });
  while (list.children.length > items.length) list.lastElementChild!.remove();
}

/** How many of the others the mouse has passed. Uses their places without any sliding. */
function passed(list: HTMLElement, moved: HTMLElement, side: "Left" | "Top", at: number): number {
  const size = side === "Left" ? "offsetWidth" : "offsetHeight";
  const others = children(list).filter((other) => other !== moved && other.dataset.tab);
  const mouse = at + list[`scroll${side}`] + list[`offset${side}`];
  return others.filter((other) => other[`offset${side}`] + other[size] / 2 < mouse).length;
}

function step(at: number, start: number, end: number): number {
  return at < start + EDGE ? -SCROLL_STEP : at > end - EDGE ? SCROLL_STEP : 0;
}
