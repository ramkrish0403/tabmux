/** How many rows of a screen hold something, the cursor included. */
export function usedRows(lines: readonly string[], cursor: number): number {
  let rows = lines.length;
  while (rows > cursor + 1 && lines[rows - 1]!.trim() === "") rows--;
  return rows;
}

/** Where the top of a terminal goes in the `room` for it. The room gets smaller while the
 * keyboard is open or answers are shown, but the terminal keeps its size. So it moves up
 * until the end of its text is visible, and no further: a short text would be gone. */
export function lift({ drawn, used, room }: { drawn: number; used: number; room: number }): number {
  return drawn <= room ? room - drawn : Math.min(0, room - used);
}
