import { getActiveTab, getActiveWorkspace } from "./state";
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
  const marks = state.workspaces.flatMap((ws) => attentionItems(state, ws)).map((i) => i.mark);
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
}

/** The numbers on workspaces, and the card with details that opens when the mouse is on
 * them. Web pages cover everything outside the sidebar, so the card stays inside it. */
export class AttentionCard {
  public readonly element = document.createElement("div");
  private workspaceId: string | null = null;
  private closing: number | undefined;

  constructor(
    private readonly sidebar: HTMLElement,
    private readonly hooks: CardHooks,
  ) {
    this.element.className = "attention-card";
    this.element.hidden = true;
    sidebar.appendChild(this.element);
    // The lists are redrawn at any time, and what is replaced under the mouse never
    // hears that the mouse left. So this follows the mouse itself.
    document.addEventListener("mousemove", (ev) => this.follow(ev.target as Element | null));
    document.documentElement.addEventListener("mouseleave", () => this.follow(null));
    window.addEventListener("blur", () => this.close());
  }

  /** The numbers for a workspace, or null when nothing wants the user. */
  public marks(ws: WorkspaceDto): HTMLElement | null {
    const items = this.hooks.items(ws.id);
    if (items.length === 0) return null;
    const needs = items.filter((i) => i.mark === "needs").length;
    const done = items.length - needs;
    const marks = document.createElement("span");
    marks.className = "ws-marks";
    marks.dataset.workspace = ws.id;
    marks.setAttribute("role", "img");
    marks.setAttribute("aria-label", summary(needs, done));
    for (const [mark, count] of [["needs", needs], ["done", done]] as const) {
      if (count > 0) marks.appendChild(textElement("span", `ws-mark ${mark}`, String(count)));
    }
    return marks;
  }

  /** Call after the workspaces were drawn again. */
  public refresh(): void {
    if (this.workspaceId) this.show(this.workspaceId);
  }

  private follow(target: Element | null): void {
    const marks = target?.closest<HTMLElement>(".ws-marks");
    if (marks || target?.closest(".attention-card")) {
      window.clearTimeout(this.closing);
      this.closing = undefined;
      const id = marks?.dataset.workspace;
      if (id && id !== this.workspaceId) this.show(id);
    } else if (this.workspaceId && this.closing === undefined) {
      // Long enough to move from the numbers to the card.
      this.closing = window.setTimeout(() => this.close(), 180);
    }
  }

  private close(): void {
    window.clearTimeout(this.closing);
    this.closing = undefined;
    this.workspaceId = null;
    this.element.hidden = true;
  }

  private show(workspaceId: string): void {
    const items = this.hooks.items(workspaceId);
    const row = [...this.sidebar.querySelectorAll<HTMLElement>(".ws-marks")]
      .find((marks) => marks.dataset.workspace === workspaceId)
      ?.closest(".ws-item");
    if (items.length === 0 || !row) {
      this.close();
      return;
    }
    this.workspaceId = workspaceId;
    this.element.replaceChildren(...items.map((item) => this.row(workspaceId, item)));
    this.element.hidden = false;
    this.place(row.getBoundingClientRect());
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

  /** Below its workspace, or above it where there is more room. */
  private place(row: DOMRect): void {
    const sidebar = this.sidebar.getBoundingClientRect();
    const [gap, edge] = [3, 8];
    const below = sidebar.bottom - row.bottom - gap - edge;
    const above = row.top - sidebar.top - gap - edge;
    const style = this.element.style;
    style.maxHeight = "";
    const onTop = this.element.offsetHeight > below && above > below;
    style.maxHeight = `${Math.max(onTop ? above : below, 60)}px`;
    style.top = onTop ? "" : `${row.bottom - sidebar.top + gap}px`;
    style.bottom = onTop ? `${sidebar.bottom - row.top + gap}px` : "";
  }
}

function textElement(tag: string, className: string, text: string): HTMLElement {
  const element = document.createElement(tag);
  element.className = className;
  element.textContent = text;
  return element;
}
