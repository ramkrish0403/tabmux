import type { AwakeWhen, StateSnapshot, StaysAwake } from "./types";

export const AWAKE_CHOICES: [AwakeWhen, string][] = [["off", "Off"], ["working", "While agents work"], ["always", "Always"]];

/** The same in a word, for a button. */
export const AWAKE_NOW: Record<AwakeWhen, string> = { off: "May sleep", working: "Awake for agents", always: "Always awake" };

/** What the choice means on that computer. Servers have no lid. */
export function awakeText({ when, ignores_lid }: StaysAwake, isServer = false): string {
  const isMac = !ignores_lid;
  switch (when) {
    case "off":
      return "Sleeps when nobody uses it.";
    case "working":
      if (isServer) return "Until 30 minutes after they finish.";
      return isMac
        ? "Until 30 minutes after they finish. Leave the lid open, a Mac always sleeps when it is closed."
        : "Until 30 minutes after they finish, even with the lid closed. Switch it off before you pack the laptop.";
    case "always":
      if (isServer) return "Never sleeps by itself.";
      return isMac
        ? "Never sleeps while the lid is open. A Mac always sleeps when it is closed."
        : "Never sleeps while the lid is open. With the lid closed, it stays awake only while agents work.";
  }
}

/** A computer that can be told when to stay awake. Its ID is null for this one. */
export interface ComputerAwake {
  id: string | null;
  name: string;
  isServer: boolean;
  awake: StaysAwake;
}

export function computersAwake({ computer, phone, laptops }: StateSnapshot): ComputerAwake[] {
  const own = phone?.stays_awake ? [{ id: null, name: computer ?? "This laptop", isServer: false, awake: phone.stays_awake }] : [];
  const others = (laptops ?? []).flatMap(({ id, name, server, stays_awake: awake, ...laptop }) =>
    awake && laptop.status === "open" ? [{ id, name, isServer: server === true, awake }] : []);
  return [...own, ...others];
}
