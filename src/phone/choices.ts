export interface Choice {
  number: number;
  text: string;
}

const NUMBERED = /^(\s*[❯›>●○*]?\s*)(\d)[.)]\s+(\S.*)$/;
/** Keys that do the same on a laptop. */
const KEY_HINT = /\s*\((?:esc|enter|tab|shift\+tab)\)$/i;

/** The choices at the end of a terminal's screen, as agents draw them:
 *
 *     ❯ 1. Yes
 *       2. No
 *
 * `cols` is how wide the screen is. Empty if there are none, or if they do not count up
 * from 1. */
export function choices(lines: string[], cols: number): Choice[] {
  const inside = lines.map((line) => line.replace(/^\s*[│┃|]/, "").replace(/\s*[│┃|]?\s*$/, ""));
  const found: Choice[] = [];
  // From below, because older questions stay on the screen.
  for (let i = inside.length - 1; i >= 0; i--) {
    const [, before, digit, first] = NUMBERED.exec(inside[i]!) ?? [];
    if (first === undefined) continue;
    const number = Number(digit);
    const next = found[0]?.number;
    if (next !== undefined && number !== next - 1) break;
    found.unshift({ number, text: whole(inside, i, before!.length, cols).replace(KEY_HINT, "") });
    if (number === 1) return found.length > 1 ? found : [];
  }
  return [];
}

/** A choice with the lines it goes on in. What explains it starts in a new line although
 * there was room for it. */
function whole(lines: string[], start: number, indent: number, cols: number): string {
  let text = NUMBERED.exec(lines[start]!)![3]!;
  for (let i = start + 1; i < lines.length; i++) {
    const line = lines[i]!;
    const more = line.trim();
    const isInside = line.search(/\S/) > indent && !NUMBERED.test(line);
    const hadRoom = lines[i - 1]!.length + 1 + more.split(" ")[0]!.length < cols - 2;
    if (!more || !isInside || hadRoom) break;
    text += ` ${more}`;
  }
  return text;
}
