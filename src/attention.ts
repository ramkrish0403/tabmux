import { allWorkspaces, getActiveTab, getActiveWorkspace } from "./state";
import type { Attention, StateSnapshot, TabDto, WorkspaceDto } from "./types";

/** Orange for tabs that wait for the user, green for finished ones. */
export type Mark = "needs" | "done";

export interface AttentionItem {
  tab: TabDto;
  attention: Attention;
  mark: Mark;
}

/** The tabs of a workspace that want the user, those that wait for an answer first.
 * The tab on screen speaks for itself. */
export function attentionItems(state: StateSnapshot, ws: WorkspaceDto): AttentionItem[] {
  const onScreen = getActiveTab(getActiveWorkspace(state))?.id;
  const items = ws.tabs.flatMap((tab): AttentionItem[] => {
    if (!tab.attention || tab.id === onScreen) return [];
    const mark = tab.attention.reason === "finished" ? "done" : "needs";
    return [{ tab, attention: tab.attention, mark }];
  });
  return [...items.filter((i) => i.mark === "needs"), ...items.filter((i) => i.mark === "done")];
}

export function strongestMark(state: StateSnapshot): Mark | null {
  const marks = allWorkspaces(state).flatMap((ws) => attentionItems(state, ws)).map((i) => i.mark);
  return marks.includes("needs") ? "needs" : (marks[0] ?? null);
}

const REASONS: Record<Attention["reason"], string> = {
  permission: "Needs permission",
  question: "Has a question",
  sign_in: "Needs you to sign in",
  waiting: "Needs you",
  error: "Stopped with an error",
  finished: "Finished",
};

export function reasonText(reason: Attention["reason"]): string {
  return REASONS[reason] ?? REASONS.waiting;
}

export function summary(needs: number, done: number): string {
  const parts = [];
  if (needs > 0) parts.push(needs === 1 ? "1 needs you" : `${needs} need you`);
  if (done > 0) parts.push(`${done} finished`);
  return parts.join(", ");
}

export function ageText(sinceMs: number, nowMs: number): string {
  const minutes = Math.floor((nowMs - sinceMs) / 60_000);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  return hours < 48 ? `${hours}h` : `${Math.floor(hours / 24)}d`;
}

interface CardHooks {
  items: (workspaceId: string) => AttentionItem[];
  icon: (tab: TabDto) => HTMLElement | null;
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
const OPEN_AFTER = 120;
const CLOSE_AFTER = 180;
/** How long the mouse may rest on its way to the card. */
const REACH_WITHIN = 250;

/** The numbers on workspaces, and the card with details that opens beside a workspace
 * when the mouse is on it. The list stays free, so the mouse can move along it. */
export class AttentionCard {
  public readonly element = document.createElement("div");
  private workspaceId: string | null = null;
  /** What is about to be shown, or closed if there is no ID. */
  private next: { id: string | null; due: number; timer: number } | null = null;
  /** Follows the mouse a little late, which shows where it is going. */
  private trail: Point = { x: 0, y: 0 };
  /** Stays closed after a click until the mouse was somewhere else. */
  private clicked: string | null = null;

  constructor(
    root: HTMLElement,
    private readonly list: HTMLElement,
    private readonly hooks: CardHooks,
  ) {
    this.element.className = "attention-card";
    this.element.hidden = true;
    root.appendChild(this.element);
    // The lists are redrawn at any time, and what is replaced under the mouse never
    // hears that the mouse left. So this follows the mouse itself.
    for (const type of ["mousemove", "mouseover"] as const) {
      document.addEventListener(type, (ev) => this.follow(ev));
    }
    document.documentElement.addEventListener("mouseleave", () => this.follow(null));
    window.addEventListener("blur", () => this.close());
    window.addEventListener("resize", () => this.refresh());
    list.addEventListener("scroll", () => this.refresh());
    list.addEventListener("mousedown", (ev) => {
      this.close();
      this.clicked = workspaceAt(ev);
    });
  }

  /** The numbers for a workspace, or null when nothing wants the user. */
  public marks(ws: WorkspaceDto): HTMLElement | null {
    const marks = countMarks(this.hooks.items(ws.id));
    if (marks) marks.dataset.workspace = ws.id;
    return marks;
  }

  /** Call after the workspaces were drawn again or moved. */
  public refresh(): void {
    if (this.workspaceId) this.show(this.workspaceId);
  }

  private follow(ev: MouseEvent | null): void {
    const onCard = ev !== null && this.element.contains(ev.target as Node);
    let over = onCard ? this.workspaceId : workspaceAt(ev);
    if (over !== this.clicked) this.clicked = null;
    else over = null;

    const reaching =
      ev !== null &&
      this.workspaceId !== null &&
      headsFor(this.trail, { x: ev.clientX, y: ev.clientY }, this.element.getBoundingClientRect());
    if (ev) {
      this.trail.x += (ev.clientX - this.trail.x) * 0.4;
      this.trail.y += (ev.clientY - this.trail.y) * 0.4;
    }

    if (over === this.workspaceId) this.forgetNext();
    else if (this.workspaceId === null) this.go(over, OPEN_AFTER);
    else if (reaching) this.go(over, REACH_WITHIN, true);
    else this.go(over, over ? 0 : CLOSE_AFTER);
  }

  /** Shows a workspace's card, or closes it, unless the mouse changes its mind. */
  private go(id: string | null, ms: number, again = false): void {
    const due = performance.now() + ms;
    if (this.next?.id === id && this.next.due <= due && !again) return;
    this.forgetNext();
    const timer = window.setTimeout(() => (id ? this.show(id) : this.close()), ms);
    this.next = { id, due, timer };
  }

  private forgetNext(): void {
    window.clearTimeout(this.next?.timer);
    this.next = null;
  }

  public close(): void {
    this.forgetNext();
    if (this.workspaceId === null) return;
    this.workspaceId = null;
    this.element.hidden = true;
    this.highlight(null);
    this.hooks.placed(null);
  }

  private show(workspaceId: string): void {
    const items = this.hooks.items(workspaceId);
    const row = [...this.list.querySelectorAll<HTMLElement>(".ws-marks")]
      .find((marks) => marks.dataset.workspace === workspaceId)
      ?.closest<HTMLElement>(".ws-item");
    if (items.length === 0 || !row || !this.hooks.mayOpen()) {
      this.close();
      return;
    }
    if (this.next?.id === workspaceId) this.forgetNext();
    this.workspaceId = workspaceId;
    this.element.replaceChildren(...items.map((item) => this.row(workspaceId, item)));
    this.element.hidden = false;
    this.highlight(row);
    this.place(row.getBoundingClientRect());
  }

  private highlight(row: HTMLElement | null): void {
    for (const other of this.list.querySelectorAll(".ws-item")) {
      other.classList.toggle("has-card", other === row);
    }
  }

  private row(workspaceId: string, { tab, attention, mark }: AttentionItem): HTMLElement {
    const row = document.createElement("div");
    row.className = "attention-row";
    const icon = this.hooks.icon(tab);
    row.append(
      icon ?? document.createElement("span"),
      textElement("b", "", tab.name),
      textElement("time", "", ageText(attention.since_ms, Date.now())),
    );
    const text = document.createElement("p");
    text.appendChild(textElement("em", mark, reasonText(attention.reason)));
    if (attention.message) text.append(` · ${attention.message}`);
    row.appendChild(text);
    row.addEventListener("click", () => {
      this.close();
      this.hooks.open(workspaceId, tab.id);
    });
    return row;
  }

  /** Level with its workspace, or higher if it would not fit in the window. */
  private place(row: DOMRect): void {
    const [gap, edge] = [4, 8];
    const { style, offsetHeight } = this.element;
    const lowest = window.innerHeight - edge - offsetHeight;
    style.left = `${Math.round(row.right + gap)}px`;
    style.top = `${Math.round(Math.max(edge, Math.min(row.top, lowest)))}px`;
    this.hooks.placed(this.element.getBoundingClientRect());
  }
}

/** The two numbers, or null when nothing wants the user. */
export function countMarks(items: AttentionItem[]): HTMLElement | null {
  if (items.length === 0) return null;
  const needs = items.filter((i) => i.mark === "needs").length;
  const done = items.length - needs;
  const marks = document.createElement("span");
  marks.className = "ws-marks";
  marks.setAttribute("role", "img");
  marks.setAttribute("aria-label", summary(needs, done));
  for (const [mark, count] of [["needs", needs], ["done", done]] as const) {
    if (count > 0) marks.appendChild(textElement("span", `ws-mark ${mark}`, String(count)));
  }
  return marks;
}

/** The workspace under the mouse, if anything in it wants the user. */
function workspaceAt(ev: MouseEvent | null): string | null {
  const row = ev?.target instanceof Element ? ev.target.closest(".ws-item") : null;
  return row?.querySelector<HTMLElement>(".ws-marks")?.dataset.workspace ?? null;
}

function textElement(tag: string, className: string, text: string): HTMLElement {
  const element = document.createElement(tag);
  element.className = className;
  element.textContent = text;
  return element;
}
