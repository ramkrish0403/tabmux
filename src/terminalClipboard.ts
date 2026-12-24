import type { Terminal } from "@xterm/xterm";

/** Base64 of the longest text that a program may copy. */
const MAX_LEN = 1_500_000;

/** Programs that handle the mouse themselves, such as Claude Code, ask their terminal to
 * copy (OSC 52). Only then does the text get to the computer that the user sits at.
 * A program may also ask what is on the clipboard, and never gets an answer. */
export function letProgramsCopy({ parser }: Terminal, mayCopy: () => boolean, copy: (text: string) => void): void {
  parser.registerOscHandler(52, (data) => {
    const [, clipboards, content] = /^([a-z0-7]*);([A-Za-z0-9+/=]+)$/.exec(data) ?? [];
    // "p" is the marked text on Linux, which is something else.
    if (!content || content.length > MAX_LEN || (clipboards && !clipboards.includes("c")) || !mayCopy()) return true;
    try {
      const bytes = Uint8Array.from(atob(content), (char) => char.charCodeAt(0));
      copy(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
    } catch {
      // No text.
    }
    return true;
  });
}
