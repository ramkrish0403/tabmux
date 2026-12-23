/** The numbers of the choices at the end of a terminal's screen, as agents draw them:
 *
 *     ❯ 1. Yes
 *       2. No
 *
 * Empty if there are none, or if they do not count up from 1. */
export function choices(lines: string[]): number[] {
  const found: number[] = [];
  // From below, because older questions stay on the screen.
  for (const line of [...lines].reverse()) {
    const number = /^[\s│┃|]*[❯›>●○*]?\s*(\d)[.)]\s+\S/.exec(line)?.[1];
    if (number === undefined) continue;
    const next = found[0];
    if (next !== undefined && Number(number) !== next - 1) break;
    found.unshift(Number(number));
    if (found[0] === 1) return found.length > 1 ? found : [];
  }
  return [];
}
