import type { Attention } from "./types";

/** What an agent is doing, by how much it needs the user. `tabmuxd` decides it. */
export type State = "needs" | "failed" | "done" | "work";

/** The states that want the user. */
export type Mark = Exclude<State, "work">;

export const MARKS: readonly Mark[] = ["needs", "failed", "done"];
const ORDER: readonly (State | null)[] = [...MARKS, "work", null];

/** The part of a tab that tells. The window and the phone have different ones. */
export interface Reporting {
  attention?: Pick<Attention, "reason" | "message"> | null;
  working?: boolean;
  /** What it said it is working on. */
  doing?: string | null;
}

export function stateOf({ attention, working }: Reporting): State | null {
  if (attention?.reason === "finished") return "done";
  if (attention?.reason === "error") return "failed";
  if (attention) return "needs";
  return working ? "work" : null;
}

/** The most urgent first. Tabs in the same state keep their order. */
export function sortByState<T extends Reporting>(tabs: readonly T[]): T[] {
  return [...tabs].sort((a, b) => ORDER.indexOf(stateOf(a)) - ORDER.indexOf(stateOf(b)));
}

const REASONS: Record<Attention["reason"], string> = {
  permission: "Needs permission",
  question: "Has a question",
  sign_in: "Needs you to sign in",
  waiting: "Needs you",
  error: "Stopped with an error",
  finished: "Finished",
};

/** For one short line. What an agent asks for would not fit, but that it asks does. */
export function words(tab: Reporting): string {
  const { attention, working, doing } = tab;
  if (!attention) return working ? doing || "Working" : "";
  const reason = REASONS[attention.reason] ?? REASONS.waiting;
  return stateOf(tab) === "needs" ? reason : attention.message || reason;
}

/** The same with what an agent asks for. */
export function detail(tab: Reporting): string {
  const message = stateOf(tab) === "needs" && tab.attention?.message;
  return message ? `${words(tab)}: ${message}` : words(tab);
}

/** How many tabs want the user, as the most important part and the rest. */
export function waitingText(count: Record<Mark, number>): [string, string] | null {
  const { needs, failed, done } = count;
  const parts = [
    needs > 0 && `${needs} ${needs === 1 ? "waits" : "wait"} for you`,
    failed > 0 && `${failed} failed`,
    done > 0 && `${done} done`,
  ].filter((part): part is string => part !== false);
  return parts.length > 0 ? [parts[0], parts.slice(1).join(", ")] : null;
}

export function countMarks(tabs: readonly Reporting[]): Record<Mark, number> {
  const count = { needs: 0, failed: 0, done: 0 };
  for (const tab of tabs) {
    const state = stateOf(tab);
    if (state && state !== "work") count[state]++;
  }
  return count;
}

export function ageText(sinceMs: number, nowMs: number): string {
  const minutes = Math.floor((nowMs - sinceMs) / 60_000);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  return hours < 48 ? `${hours}h` : `${Math.floor(hours / 24)}d`;
}

/** What to ask before tabs are closed, or null if no agent is in the middle of something. */
export function closeQuestion(tabs: readonly (Reporting & { name: string; agentName: string })[]): string | null {
  const busy = tabs.filter((tab) => ["needs", "work"].includes(stateOf(tab) ?? ""));
  if (busy.length > 1) return `${busy.length} agents are not finished and would stop.`;
  const [tab] = busy;
  if (!tab) return null;
  return stateOf(tab) === "work"
    ? `${tab.agentName} is still at work on “${tab.name}” and would stop.`
    : `${tab.agentName} waits for your answer in “${tab.name}” and would stop.`;
}

/** What to ask before the window closes: whether everything may go on without it. */
export function leaveQuestion(
  tabs: readonly Reporting[],
  { onPhone, isOutdated }: { onPhone: boolean; isOutdated: boolean },
): { title: string; text: string } {
  const states = tabs.map(stateOf);
  const works = states.filter((state) => state === "work").length;
  const waits = states.filter((state) => state === "needs").length;
  const count = works + waits;
  const [agents, one] = [`${count} agent${count === 1 ? "" : "s"}`, count === 1];
  const title = count === 0 ? "Close tabmux?"
    : waits === 0 ? `${agents} ${one ? "is" : "are"} still working`
      : works === 0 ? `${agents} ${one ? "waits" : "wait"} for you`
        : `${agents} are not finished`;
  return {
    title,
    text: [
      `Kept in the background, everything goes on${onPhone ? " and your phone can still reach it" : ""}.`,
      "Stopping saves your tabs and ends all programs on this laptop.",
      ...(isOutdated ? ["The new version of tabmux starts after that."] : []),
    ].join(" "),
  };
}

/** The round sign of a state: shape and colour, for those who do not see the colours. */
export function sign(state: State | null): HTMLElement | null {
  if (!state) return null;
  const element = document.createElement("i");
  element.className = `sign ${state}`;
  element.setAttribute("role", "img");
  element.setAttribute("aria-label", { needs: "needs you", failed: "failed", done: "finished", work: "working" }[state]);
  return element;
}

/** The numbers beside a name, and a turning ring if something is at work. */
export function numbers(tabs: readonly Reporting[]): HTMLElement | null {
  const count = countMarks(tabs);
  const box = document.createElement("span");
  box.className = "numbers";
  for (const mark of MARKS) {
    if (count[mark] === 0) continue;
    const number = document.createElement("span");
    number.className = `number ${mark}`;
    number.textContent = String(count[mark]);
    box.append(number);
  }
  const working = tabs.some((tab) => stateOf(tab) === "work");
  if (working) box.append(sign("work")!);
  const text = waitingText(count)?.filter(Boolean).join(", ");
  if (!text && !working) return null;
  if (text) {
    box.setAttribute("role", "img");
    box.setAttribute("aria-label", text);
  }
  return box;
}
