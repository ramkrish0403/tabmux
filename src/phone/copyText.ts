export interface TerminalLine {
  text: string;
  /** It goes on from the line before, which was too long for the terminal. */
  isWrapped: boolean;
}

/** The text of a terminal without the breaks that only its width made, and where each of
 * its lines starts in it. */
export function joined(lines: TerminalLine[]): { text: string; starts: number[] } {
  let text = "";
  const starts = lines.map((line, i) => {
    if (i > 0 && !line.isWrapped) text += "\n";
    const at = text.length;
    text += lines[i + 1]?.isWrapped ? line.text : line.text.trimEnd();
    return at;
  });
  text = text.trimEnd();
  return { text, starts: starts.map((at) => Math.min(at, text.length)) };
}

/** Quotes, and what programs draw frames and lists with. */
const DRAWN = "\\s\"'`“”‘’«»\\u2500-\\u259f•●⏺⎿";
const BEFORE = new RegExp(`[${DRAWN}([{<]`);
const AFTER = new RegExp(`[${DRAWN},;:!?.…]`);
const CLOSES: Record<string, string> = { ")": "(", "]": "[", "}": "{", ">": "<" };

/** The word at this place, such as a path or a link, without what is only around it. */
export function wordAt(text: string, at: number): [start: number, end: number] | null {
  if (!/\S/.test(text.charAt(at))) return null;
  let start = at;
  let end = at + 1;
  while (start > 0 && /\S/.test(text[start - 1]!)) start--;
  while (end < text.length && /\S/.test(text[end]!)) end++;
  while (start < end && BEFORE.test(text[start]!)) start++;
  const isAround = (last: string) => {
    const opening = CLOSES[last];
    if (!opening) return AFTER.test(last);
    const word = text.slice(start, end);
    return word.split(last).length > word.split(opening).length;
  };
  while (start < end && isAround(text[end - 1]!)) end--;
  return start < end ? [start, end] : null;
}
