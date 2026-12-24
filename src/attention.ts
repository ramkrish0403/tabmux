import { MARKS, ageText, detail, sign, sortByState, stateOf, words, type State } from "./agentState";
import { h } from "./dom";
import { title } from "./popup";
import { allWorkspaces, getActiveTab, getActiveWorkspace } from "./state";
import type { StateSnapshot, TabDto, WorkspaceDto } from "./types";

/** The tabs of a workspace that want the user or are at work, the most urgent first.
 * The tab on screen speaks for itself. */
export function telling(state: StateSnapshot, ws: WorkspaceDto): TabDto[] {
  const onScreen = getActiveTab(getActiveWorkspace(state))?.id;
  return sortByState(ws.tabs.filter((tab) => {
    const is = stateOf(tab);
    return is !== null && (is === "work" || tab.id !== onScreen);
  }));
}

export interface Waiting {
  ws: WorkspaceDto;
  tab: TabDto;
}

/** Every tab on every computer that wants the user, the most urgent first. */
export function waiting(state: StateSnapshot): Waiting[] {
  const all = allWorkspaces(state).flatMap((ws) => telling(state, ws).map((tab) => ({ ws, tab })));
  return MARKS.flatMap((mark) => all.filter(({ tab }) => stateOf(tab) === mark));
}

/** What the list says under the name of a workspace, and the tab it is about. */
export function rowText(state: StateSnapshot, ws: WorkspaceDto): { tab: TabDto | null; state: State | null; text: string } {
  const [first] = telling(state, ws);
  if (first) return { tab: first, state: stateOf(first), text: words(first) };
  const tab = getActiveTab(ws);
  return { tab, state: null, text: tab?.name ?? "No tabs" };
}

/** What the card shows for a workspace, or for the line at the top. */
export interface CardContent {
  title: string;
  note?: string;
  rows: (Waiting & { where?: string })[];
}

interface CardHooks {
  /** `key` is the `data-peek` of what the mouse is on. */
  content: (key: string) => CardContent | null;
  /** Whether there is something the user should see soon. */
  isUrgent: (key: string) => boolean;
  icon: (tab: TabDto) => Element | null;
  open: (workspaceId: string, tabId: string) => void;
  /** False while something else is open in its place. */
  mayOpen: () => boolean;
  /** Where the card is now, or null once it closed. Web pages make room for it. */
  placed: (card: DOMRect | null) => void;
}

interface Point {
  x: number;
  y: number;
}

/** Whether the way from one point to another goes on to a card on the right. */
export function headsFor(from: Point, to: Point, card: Pick<DOMRect, "left" | "top" | "bottom">): boolean {
  const right = to.x - from.x;
  if (right <= 0 || to.x >= card.left) return false;
  const y = to.y + ((to.y - from.y) / right) * (card.left - to.x);
  return y >= card.top && y <= card.bottom;
}

/** Long enough to pass over a workspace on the way to something else. */
const OPEN_AFTER = 140;
/** Cards that only list the tabs are for those who stay. */
const OPEN_QUIET_AFTER = 450;
const CLOSE_AFTER = 180;
/** How long the mouse may rest on its way to the card. */
const REACH_WITHIN = 250;

/** The card that opens beside a workspace when the mouse is on it. The list stays free,
 * so the mouse can move along it. */
export class PeekCard {
  public readonly element = h("div", { class: "pop peek", hidden: true });
  private key: string | null = null;
  /** What is about to be shown, or closed if there is no key. */
  private next: { key: string | null; due: number; timer: number } | null = null;
  /** Follows the mouse a little late, which shows where it is going. */
  private trail: Point = { x: 0, y: 0 };
  /** Stays closed after a click until the mouse was somewhere else. */
  private clicked: string | null = null;

  constructor(
    root: HTMLElement,
    private readonly sidebar: HTMLElement,
    private readonly hooks: CardHooks,
  ) {
    root.appendChild(this.element);
    // The lists are redrawn at any time, and what is replaced under the mouse never
    // hears that the mouse left. So this follows the mouse itself.
    for (const type of ["mousemove", "mouseover"] as const) {
      document.addEventListener(type, (ev) => this.follow(ev));
    }
    document.documentElement.addEventListener("mouseleave", () => this.follow(null));
    window.addEventListener("blur", () => this.close());
    window.addEventListener("resize", () => this.refresh());
    sidebar.addEventListener("scroll", () => this.refresh(), true);
    sidebar.addEventListener("mousedown", (ev) => {
      this.close();
      this.clicked = keyAt(ev);
    });
  }

  /** Call after the workspaces were drawn again or moved. */
  public refresh(): void {
    if (this.key) this.show(this.key);
  }

  private follow(ev: MouseEvent | null): void {
    const onCard = ev !== null && this.element.contains(ev.target as Node);
    let over = onCard ? this.key : keyAt(ev);
    if (over !== this.clicked) this.clicked = null;
    else over = null;

    const reaching =
      ev !== null &&
      this.key !== null &&
      headsFor(this.trail, { x: ev.clientX, y: ev.clientY }, this.element.getBoundingClientRect());
    if (ev) {
      this.trail.x += (ev.clientX - this.trail.x) * 0.4;
      this.trail.y += (ev.clientY - this.trail.y) * 0.4;
    }

    if (over === this.key) this.forgetNext();
    else if (this.key === null) this.go(over, over && this.hooks.isUrgent(over) ? OPEN_AFTER : OPEN_QUIET_AFTER);
    else if (reaching) this.go(over, REACH_WITHIN, true);
    else this.go(over, over ? 0 : CLOSE_AFTER);
  }

  /** Shows a card, or closes it, unless the mouse changes its mind. */
  private go(key: string | null, ms: number, again = false): void {
    const due = performance.now() + ms;
    if (this.next?.key === key && this.next.due <= due && !again) return;
    this.forgetNext();
    const timer = window.setTimeout(() => (key ? this.show(key) : this.close()), ms);
    this.next = { key, due, timer };
  }

  private forgetNext(): void {
    window.clearTimeout(this.next?.timer);
    this.next = null;
  }

  public close(): void {
    this.forgetNext();
    if (this.key === null) return;
    this.key = null;
    this.element.hidden = true;
    this.highlight(null);
    this.hooks.placed(null);
  }

  private show(key: string): void {
    const content = this.hooks.content(key);
    const row = [...this.sidebar.querySelectorAll<HTMLElement>("[data-peek]")].find((row) => row.dataset.peek === key);
    if (!content?.rows.length || !row || !this.hooks.mayOpen()) {
      this.close();
      return;
    }
    if (this.next?.key === key) this.forgetNext();
    this.key = key;
    this.element.replaceChildren(title(content.title, content.note), ...content.rows.map((row) => this.row(row)));
    this.element.hidden = false;
    this.highlight(row);
    this.place(row.getBoundingClientRect());
  }

  private highlight(row: HTMLElement | null): void {
    for (const other of this.sidebar.querySelectorAll("[data-peek]")) {
      other.classList.toggle("has-card", other === row);
    }
  }

  private row({ ws, tab, where }: CardContent["rows"][number]): HTMLElement {
    const state = stateOf(tab);
    const age = tab.attention && ageText(tab.attention.since_ms, Date.now());
    const says = [detail(tab), age].filter(Boolean).join(" · ");
    const row = h("button", { class: "choice" },
      this.hooks.icon(tab),
      h("span", {}, h("b", {}, tab.name, where && h("i", {}, where)), says ? h("small", { class: `says-${state}` }, says) : null),
      sign(state),
    );
    row.addEventListener("click", () => {
      this.close();
      this.hooks.open(ws.id, tab.id);
    });
    return row;
  }

  /** Level with its workspace, or higher if it would not fit in the window. */
  private place(row: DOMRect): void {
    const [gap, edge] = [4, 8];
    const { style, offsetHeight } = this.element;
    const right = this.sidebar.getBoundingClientRect().right;
    const lowest = window.innerHeight - edge - offsetHeight;
    style.left = `${Math.round(Math.max(right - gap, row.right + gap))}px`;
    style.top = `${Math.round(Math.max(edge, Math.min(row.top, lowest)))}px`;
    this.hooks.placed(this.element.getBoundingClientRect());
  }
}

/** What the mouse is on that has a card. Buttons on it have something else to do. */
function keyAt(ev: MouseEvent | null): string | null {
  if (!(ev?.target instanceof Element) || ev.target.closest(".more")) return null;
  return ev.target.closest<HTMLElement>("[data-peek]")?.dataset.peek ?? null;
}
