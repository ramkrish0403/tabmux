/** How far everything on a page is scrolled: `[left, top]` by its place in the page. */
type Places = Record<string, [number, number]>;

/** A page that waits for something slow is shown without it. */
const PATIENCE_MS = 4_000;
/** The same for a page that takes the place of another one, as nothing is missing yet. */
const PATIENCE_WITH_NEXT_MS = 30_000;
/** After that many failures in a row it is the page that is different, not the way to it. */
const MAX_FAILURES = 2;

/** Shows an HTML page sealed off: its scripts run, but reach nothing outside. A new
 * version loads behind the one on the screen, and starts where that one was scrolled to.
 * The script that tells is in `crates/tabmux-protocol/src/place.js`. */
export class PageFrame {
  public readonly element = document.createElement("div");
  private shown: HTMLIFrameElement | null = null;
  private next: HTMLIFrameElement | null = null;
  /** The script in the page has reported. Error pages have none, and pages can forbid it. */
  private isNextReady = false;
  private isShownReady = false;
  private failures = 0;
  private at: Places = {};
  private readonly listen = (ev: MessageEvent) => this.hear(ev);

  constructor() {
    this.element.className = "page-frame";
    window.addEventListener("message", this.listen);
  }

  /** Whether the page on the screen, if there is one, may be an error page. */
  public get isDoubtful(): boolean {
    return this.shown !== null && !this.isShownReady;
  }

  /** `shown` runs once the page is on the screen, `failed` if it did not arrive. Then the
   * one before stays. */
  public load(url: string, shown: () => void, failed: () => void): void {
    this.next?.remove();
    const frame = document.createElement("iframe");
    // Never add "allow-same-origin": the page would get access to the app.
    frame.setAttribute("sandbox", "allow-scripts");
    frame.setAttribute("referrerpolicy", "no-referrer");
    frame.className = "loading";
    const show = () => {
      if (this.next !== frame) return;
      frame.classList.remove("loading");
      this.shown?.remove();
      this.shown = frame;
      this.isShownReady = this.isNextReady;
      this.failures = 0;
      this.next = null;
      shown();
    };
    // Browsers do not tell whether what they have loaded is an error page.
    const loaded = () => {
      if (this.next !== frame) return;
      const hasFailed = this.isShownReady && !this.isNextReady;
      if (!hasFailed || this.failures >= MAX_FAILURES) return show();
      this.failures++;
      this.next = null;
      frame.remove();
      failed();
    };
    // Give it the time to draw, so that nothing flashes.
    frame.addEventListener("load", () => window.setTimeout(loaded, 60));
    window.setTimeout(show, this.isShownReady ? PATIENCE_WITH_NEXT_MS : PATIENCE_MS);
    frame.src = url;
    this.next = frame;
    this.isNextReady = false;
    this.element.append(frame);
  }

  /** Forgets the page. */
  public close(): void {
    window.removeEventListener("message", this.listen);
    this.element.remove();
  }

  /** Pages can send anything, so this only ever hands their own words back to them. */
  private hear({ source, data }: MessageEvent): void {
    if (source === null || typeof data !== "object" || data === null) return;
    if (source === this.shown?.contentWindow && data.tabmux === "at") {
      this.at = data.at;
    } else if (source === this.next?.contentWindow && data.tabmux === "ready") {
      this.isNextReady = true;
      (source as Window).postMessage({ tabmux: "go", at: this.at }, "*");
    }
  }
}
