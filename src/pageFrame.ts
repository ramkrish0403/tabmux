/** How far everything on a page is scrolled: `[left, top]` by its place in the page. */
type Places = Record<string, [number, number]>;

/** A page that waits for something slow is shown without it. */
const PATIENCE_MS = 4_000;

/** Shows an HTML page sealed off: its scripts run, but reach nothing outside. A new
 * version loads behind the one on the screen, and starts where that one was scrolled to.
 * The script that tells is in `crates/tabmux-protocol/src/place.js`. */
export class PageFrame {
  public readonly element = document.createElement("div");
  private shown: HTMLIFrameElement | null = null;
  private next: HTMLIFrameElement | null = null;
  private at: Places = {};
  private readonly listen = (ev: MessageEvent) => this.hear(ev);

  constructor() {
    this.element.className = "page-frame";
    window.addEventListener("message", this.listen);
  }

  /** `shown` runs once the page is on the screen. */
  public load(url: string, shown?: () => void): void {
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
      this.next = null;
      shown?.();
    };
    // Give it the time to draw, so that nothing flashes.
    frame.addEventListener("load", () => window.setTimeout(show, 60));
    window.setTimeout(show, PATIENCE_MS);
    frame.src = url;
    this.next = frame;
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
      (source as Window).postMessage({ tabmux: "go", at: this.at }, "*");
    }
  }
}
