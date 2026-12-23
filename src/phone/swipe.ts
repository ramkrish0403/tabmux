/** How many pixels a finger has to go before it changes the workspace. */
const FAR = 80;
const FAR_IF_FAST = 35;
/** In pixels for each millisecond. */
const FAST = 0.4;

/** Anything less clear is meant to scroll. */
export function isSideways(x: number, y: number): boolean {
  return Math.abs(x) > 2 * Math.abs(y);
}

/** Where a swipe leads: 1 is the next workspace, -1 the one before, 0 neither. */
export function swipedTo(moved: number, speed: number): -1 | 0 | 1 {
  const onward = speed * Math.sign(moved);
  if (onward < -FAST) return 0;
  if (Math.abs(moved) < (onward > FAST ? FAR_IF_FAST : FAR)) return 0;
  return moved < 0 ? 1 : -1;
}
