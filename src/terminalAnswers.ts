import type { IFunctionIdentifier, Terminal } from "@xterm/xterm";

const QUESTIONS: IFunctionIdentifier[] = [
  // What kind of terminal it is.
  { final: "c" }, { prefix: ">", final: "c" }, { prefix: "=", final: "c" }, { prefix: ">", final: "q" },
  // Where the cursor is.
  { final: "n" }, { prefix: "?", final: "n" },
  // Which modes are on.
  { intermediates: "$", final: "p" }, { prefix: "?", intermediates: "$", final: "p" },
];
/** Asks for a colour with a question mark, and sets it otherwise. */
const COLOURS = [4, 10, 11, 12];

/** Programs ask their terminal questions, and what it answers arrives as if it was typed.
 * When several laptops show the same terminal, only one of them may answer. */
export function answerOnlyWhile({ parser }: Terminal, mayAnswer: () => boolean): void {
  // Returning true tells xterm.js that nothing else has to be done.
  const isIgnored = () => !mayAnswer();
  for (const question of QUESTIONS) parser.registerCsiHandler(question, isIgnored);
  parser.registerDcsHandler({ intermediates: "$", final: "q" }, isIgnored);
  for (const colour of COLOURS) parser.registerOscHandler(colour, (data) => data.includes("?") && isIgnored());
}
