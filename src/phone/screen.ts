import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Terminal } from "@xterm/xterm";
import { BottomKeeper, jumpKeys, type JumpTarget } from "../terminalScroll";
import { THEME } from "../terminalTheme";
import { isSideways } from "./swipe";
import { Follower } from "./movement";

export interface Size {
  cols: number;
  rows: number;
}

interface ScreenHooks {
  /** The user scrolled inside a full-screen program, which has to hear about it. */
  onKeys: (keys: string) => void;
  /** Tapped, but not on a link. */
  onTap: () => void;
  /** A finger moves to the side, by this many pixels so far and this fast. */
  onSwipe: (moved: number, speed: number, done: boolean) => void;
  /** Something about the view changed: its size, or how far it is scrolled. */
  onChanged: () => void;
}

const FONT_SIZE = 12;
/** How much speed is left after each millisecond without the finger, as on iPhones. */
const GLIDE = 0.998;
const TAP_DISTANCE = 10;
const TAP_MS = 500;

interface Shown {
  term: Terminal;
  box: HTMLElement;
  keeper: BottomKeeper;
  follower: Follower;
}

/** The terminal on the phone. It always has the size the program draws for, and shrinks
 * the picture if that is wider than the phone. */
export class Screen {
  private shown: Shown | null = null;
  /** Being filled, while the old picture stays visible. */
  private next: Shown | null = null;
  /** The room for the terminal while the keyboard is closed. */
  private fullHeight = 0;
  private fullWidth = 0;
  private turning = false;
  /** What the program gets to hear about the turns of the wheel. */
  private turned = "";
  private rest = 0;
  /** Scrolled up in a program that keeps its own history. */
  private scrolledInside = false;
  private momentum = 0;

  constructor(
    private readonly host: HTMLElement,
    touchLayer: HTMLElement,
    private readonly hooks: ScreenHooks,
  ) {
    this.bindTouches(touchLayer);
  }

  /** Starts over, for another tab or after a lost connection. */
  public picture(): void {
    this.discard(this.next);
    this.next = this.create();
  }

  public resize(size: Size): void {
    const target = this.next ?? this.shown;
    // After everything that was drawn for the old size.
    target?.term.write("", () => {
      target.term.resize(size.cols, size.rows);
      if (target === this.shown) this.layOut();
    });
  }

  public write(bytes: Uint8Array): void {
    (this.next ?? this.shown)?.term.write(bytes);
  }

  /** The picture is complete. `done` runs once it is visible. */
  public ready(done: () => void): void {
    const next = this.next;
    next?.term.write("", () => {
      if (this.next !== next) return;
      this.discard(this.shown);
      this.shown = next;
      this.next = null;
      this.scrolledInside = false;
      next.box.classList.add("visible");
      this.layOut();
      next.term.scrollToBottom();
      done();
    });
  }

  public clear(): void {
    this.discard(this.shown);
    this.discard(this.next);
    this.shown = this.next = null;
  }

  /** The size that fills the phone, or null if nothing is shown yet. */
  public fits(): Size | null {
    const cell = this.cell();
    if (!cell || this.fullWidth === 0) return null;
    return {
      cols: Math.max(20, Math.floor(this.fullWidth / cell.width)),
      rows: Math.max(8, Math.floor(this.fullHeight / cell.height)),
    };
  }

  public get isLoading(): boolean {
    return this.next !== null;
  }

  /** Whether the text is smaller than it could be. */
  public get isSmall(): boolean {
    const fits = this.fits();
    return fits !== null && this.shown !== null && this.shown.term.cols > fits.cols;
  }

  public get isAtBottom(): boolean {
    if (!this.shown) return true;
    const { type, baseY, viewportY } = this.shown.term.buffer.active;
    return type === "alternate" ? !this.scrolledInside : viewportY >= baseY;
  }

  public jump(to: JumpTarget): void {
    if (!this.shown) return;
    const { term, keeper } = this.shown;
    this.momentum = 0;
    keeper.userActed(performance.now());
    if (term.buffer.active.type === "alternate") this.hooks.onKeys(jumpKeys(to, term.modes));
    else if (to === "top") term.scrollToTop();
    else term.scrollToBottom();
    this.scrolledInside = to === "top";
    this.hooks.onChanged();
  }

  /** The key codes for arrows depend on what the program asked for. */
  public arrow(letter: "A" | "B" | "C" | "D"): string {
    return (this.shown?.term.modes.applicationCursorKeysMode ? "\x1bO" : "\x1b[") + letter;
  }

  /** The text on the screen, without the history. */
  public lines(): string[] {
    if (!this.shown) return [];
    const { term } = this.shown;
    const { active } = term.buffer;
    return Array.from(
      { length: term.rows },
      (_, row) => active.getLine(active.baseY + row)?.translateToString(true) ?? "",
    );
  }

  /** The phone was turned, or its keyboard opened. Programs keep their size while the
   * user types, and the end of the screen stays visible. */
  public layOut(typing = false): void {
    const { clientWidth: width, clientHeight: height } = this.host;
    if (width === 0) return;
    if (!typing || width !== this.fullWidth) {
      this.fullWidth = width;
      this.fullHeight = height;
    }
    const cell = this.cell();
    if (!this.shown || !cell) return;
    const { term, box } = this.shown;
    const scale = Math.min(1, width / (term.cols * cell.width));
    const drawn = term.rows * cell.height * scale;
    box.style.width = `${term.cols * cell.width}px`;
    box.style.transform = `translateY(${this.isSmall ? Math.min(0, height - drawn) : height - drawn}px) scale(${scale})`;
    this.hooks.onChanged();
  }

  private cell(): { width: number; height: number } | null {
    // xterm.js has no public way to ask. Its own fit addon does the same.
    const core = (this.shown?.term as unknown as Internals | undefined)?._core;
    const cell = core?._renderService.dimensions.css.cell;
    return cell && cell.width > 0 ? cell : null;
  }

  private create(): Shown {
    const box = document.createElement("div");
    box.className = "picture";
    this.host.append(box);
    const term = new Terminal({
      fontFamily: 'ui-monospace, "SF Mono", Menlo, "Roboto Mono", "DejaVu Sans Mono", monospace',
      fontSize: FONT_SIZE,
      lineHeight: 1.2,
      scrollback: 3000,
      allowProposedApi: true,
      cursorStyle: "bar",
      cursorInactiveStyle: "bar",
      theme: THEME,
      linkHandler: { activate: (_ev, address) => openLink(address) },
    });
    term.loadAddon(new Unicode11Addon());
    term.unicode.activeVersion = "11";
    term.loadAddon(new WebLinksAddon((_ev, address) => openLink(address)));
    term.open(box);
    // The message box is for typing. The laptop answers what programs ask.
    if (term.textarea) term.textarea.disabled = true;
    term.onData((keys) => {
      if (this.turning) this.turned += keys;
    });
    const keeper = new BottomKeeper(term);
    const scrolled = () => {
      keeper.scrolled(performance.now());
      this.hooks.onChanged();
    };
    box.querySelector(".xterm-viewport")?.addEventListener("scroll", scrolled);
    const follower = new Follower({ lines: () => this.lines(), turn: (turns) => this.turnWheel(turns) });
    const shown: Shown = { term, box, keeper, follower };
    term.buffer.onBufferChange(() => follower.reset());
    term.onWriteParsed(() => {
      keeper.keep();
      if (this.shown === shown) follower.drawn();
      if (this.shown?.term === term) this.hooks.onChanged();
    });
    return shown;
  }

  private discard(shown: Shown | null): void {
    shown?.follower.reset();
    shown?.term.dispose();
    shown?.box.remove();
  }

  private bindTouches(layer: HTMLElement): void {
    let start: { x: number; y: number; at: number } | null = null;
    let last = { along: 0, at: 0 };
    let speed = 0;
    let dragging: "up or down" | "sideways" | null = null;
    const along = (ev: PointerEvent) => (dragging === "sideways" ? ev.clientX : ev.clientY);
    layer.addEventListener("pointerdown", (ev) => {
      if (!ev.isPrimary) return;
      this.momentum = 0;
      start = { x: ev.clientX, y: ev.clientY, at: ev.timeStamp };
      speed = 0;
      dragging = null;
      layer.setPointerCapture(ev.pointerId);
    });
    layer.addEventListener("pointermove", (ev) => {
      if (!start || !ev.isPrimary) return;
      if (!dragging) {
        const x = ev.clientX - start.x;
        const y = ev.clientY - start.y;
        if (Math.hypot(x, y) <= TAP_DISTANCE) return;
        dragging = isSideways(x, y) ? "sideways" : "up or down";
        last = { along: dragging === "sideways" ? start.x : start.y, at: start.at };
      }
      const moved = along(ev) - last.along;
      const took = Math.max(1, ev.timeStamp - last.at);
      speed = speed * 0.6 + (moved / took) * 0.4;
      last = { along: along(ev), at: ev.timeStamp };
      if (dragging === "sideways") this.hooks.onSwipe(ev.clientX - start.x, speed, false);
      else this.drag(moved);
    });
    layer.addEventListener("pointerup", (ev) => {
      if (!start || !ev.isPrimary) return;
      const quick = ev.timeStamp - start.at < TAP_MS;
      const moved = ev.clientX - start.x;
      const paused = ev.timeStamp - last.at >= 60;
      start = null;
      if (!dragging) {
        if (quick) this.tap(ev.clientX, ev.clientY);
      } else if (dragging === "sideways") {
        this.hooks.onSwipe(moved, paused ? 0 : speed, true);
      } else if (!paused && Math.abs(speed) > 0.2) {
        this.glide(speed);
      }
    });
    layer.addEventListener("pointercancel", () => {
      if (start && dragging === "sideways") this.hooks.onSwipe(0, 0, true);
      start = null;
    });
    // After a quick swipe the browser would go on scrolling nothing, and take the next
    // tap, on whatever button, for the end of that.
    layer.addEventListener("touchstart", (ev) => ev.preventDefault(), { passive: false });
    // For phones with a mouse, and for computers.
    layer.addEventListener("wheel", (ev) => this.drag(-ev.deltaY), { passive: true });
  }

  /** Goes on for a while after the finger has left. */
  private glide(speed: number): void {
    const run = performance.now();
    this.momentum = run;
    let before = run;
    const step = (now: number) => {
      if (this.momentum !== run || Math.abs(speed) < 0.03) return;
      const took = Math.min(50, now - before);
      before = now;
      this.drag(speed * took);
      speed *= GLIDE ** took;
      requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  }

  private drag(pixels: number): void {
    const cell = this.cell();
    if (!this.shown || !cell) return;
    const { term, keeper, follower } = this.shown;
    if (term.buffer.active.type === "alternate") {
      follower.follow(pixels / cell.height);
      return;
    }
    this.rest += pixels;
    const steps = Math.trunc(this.rest / cell.height);
    if (steps === 0) return;
    this.rest -= steps * cell.height;
    keeper.userActed(performance.now());
    term.scrollLines(-steps);
    this.hooks.onChanged();
  }

  /** xterm.js knows how the program wants to hear about scrolling. */
  private turnWheel(turns: number): void {
    const element = this.shown?.term.element;
    if (!element) return;
    if (turns > 0) this.scrolledInside = true;
    const place = element.getBoundingClientRect();
    this.turning = true;
    for (let i = 0; i < Math.abs(turns); i++) {
      element.dispatchEvent(
        new WheelEvent("wheel", {
          deltaY: -Math.sign(turns),
          deltaMode: WheelEvent.DOM_DELTA_LINE,
          clientX: place.left + place.width / 2,
          clientY: place.top + place.height / 2,
          bubbles: true,
          cancelable: true,
        }),
      );
    }
    this.turning = false;
    if (this.turned) this.hooks.onKeys(this.turned);
    this.turned = "";
    this.hooks.onChanged();
  }

  private tap(clientX: number, clientY: number): void {
    const surface = this.shown?.term.element?.querySelector(".xterm-screen");
    if (!surface) return;
    linkOpened = false;
    // The addons only know the mouse, and only at full size.
    if (!this.isSmall) {
      for (const type of ["mousemove", "mousedown", "mouseup"]) {
        surface.dispatchEvent(new MouseEvent(type, { clientX, clientY, bubbles: true, cancelable: true }));
      }
      surface.dispatchEvent(new MouseEvent("mouseleave"));
    }
    if (!linkOpened) this.hooks.onTap();
  }
}

interface Internals {
  _core?: {
    _renderService: { dimensions: { css: { cell: { width: number; height: number } } } };
  };
}

let linkOpened = false;

/** Programs choose these addresses. */
function openLink(address: string): void {
  if (!/^https?:\/\//i.test(address)) return;
  linkOpened = true;
  window.open(address, "_blank", "noopener,noreferrer");
}
