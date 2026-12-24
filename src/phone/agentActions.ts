/** Something that is done with an agent. */
export interface AgentAction {
  name: string;
  about: string;
  /** What is typed for it: a message, or a key by its name. */
  does: string;
  isKey?: boolean;
}

const COMMANDS: AgentAction = { name: "Commands", about: "The list of everything it can do", does: "/", isKey: true };
const MODEL: AgentAction = { name: "Model", about: "Pick another one", does: "/model" };
const SHORTEN: AgentAction = { name: "Shorten the chat", about: "Frees space for a long one", does: "/compact" };

const ACTIONS: Record<string, AgentAction[]> = {
  claude: [
    // It never tells whether this is on, so the menu cannot show that.
    { name: "Focus view", about: "Only your last message and the answer, on or off", does: "/focus" },
    { name: "Show every step", about: "What it read, ran and changed", does: "Ctrl O", isKey: true },
    COMMANDS,
    MODEL,
    SHORTEN,
    { name: "Go back", about: "To an earlier message", does: "/rewind" },
    { name: "Move to the background", about: "It keeps running, and you get the list of chats", does: "←", isKey: true },
  ],
  codex: [COMMANDS, MODEL, SHORTEN],
};

export function agentActions(agent: string | null): AgentAction[] {
  return (agent && ACTIONS[agent]) || [];
}

/** The keys that are not in the row above the message box. */
export function moreKeys(agent: string | null, isAsking: boolean): string[] {
  // Claude Code moves the chat to the background with ←, which has an entry of its own.
  // Between questions it leads to the one before.
  const sideways = agent === "claude" && !isAsking ? [] : ["←", "→"];
  return [...sideways, "⌫", "/", "Ctrl C"];
}
