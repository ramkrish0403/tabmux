import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Terminal, type IBufferLine } from "@xterm/xterm";
import { BottomKeeper, jumpKeys, type JumpTarget } from "../terminalScroll";
import { findNames } from "../paths";
import { THEME } from "../terminalTheme";
import { joined } from "./copyText";
import type { Picked } from "./copyView";
import { isSideways } from "./swipe";
import { lift, usedRows } from "./lift";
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
  /** Held a finger still at this place. */
  onHold: (x: number, y: number) => void;
  /** Tapped on the name of a file. */
  onFile: (name: string) => void;
  /** These may be names of files. Returns the ones that are. */
  onNames: (names: string[]) => Set<string>;
  /** A finger moves to the side, by this many pixels so far and this fast. */
  onSwipe: (moved: number, speed: number, done: boolean) => void;
  /** Something about the view changed: its size, or how far it is scrolled. */
  onChanged: () => void;
}

const FONT_SIZE = 12;
/** How much speed is left after each millisecond without the finger, as on iPhones. */
const GLIDE = 0.998;
const TAP_DISTANCE = 10;
/** Longer than that is no tap. */
const HOLD_MS = 500;

interface Shown {
  term: Terminal;
  box: HTMLElement;
  keeper: BottomKeeper;
  follower: Follower;
  /** Underlines the names of files. */
  marks: HTMLElement;
}

/** A piece of a name, in cells of the screen. */
interface Mark {
  name: string;
  row: number;
  start: number;
  end: number;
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
  private below = 0;
  /** How high the part for the terminal is now. */
  private room = 0;
  private turning = false;
  /** What the program gets to hear about the turns of the wheel. */
  private turned = "";
  private rest = 0;
  /** Scrolled up in a program that keeps its own history. */
  private scrolledInside = false;
  private momentum = 0;
  /** The names of files on the screen that can be tapped. */
  private files: Mark[] = [];
  private linkOpened = false;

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
    this.files = [];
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

  public get cols(): number {
    return this.shown?.term.cols ?? 0;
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

  /** The whole text, and where the user looks at in it: the place of a finger, or else
   * the first line on the screen. */
  public pick(finger?: { x: number; y: number }): Picked | null {
    const cell = this.cell();
    const surface = this.shown?.term.element?.querySelector(".xterm-screen")?.getBoundingClientRect();
    if (!this.shown || !cell || !surface) return null;
    const { term } = this.shown;
    const { active } = term.buffer;
    const lines = Array.from({ length: active.length }, (_, row) => active.getLine(row)!);
    const { text, starts } = joined(lines.map((line) => ({ text: line.translateToString(), isWrapped: line.isWrapped })));
    if (!text) return null;
    // It may be drawn smaller, and partly above the top.
    const scale = surface.width / (term.cols * cell.width);
    const height = cell.height * scale;
    const above = Math.max(0, Math.ceil((this.host.getBoundingClientRect().top - surface.top) / height));
    const row = finger ? Math.min(term.rows - 1, Math.max(0, Math.floor((finger.y - surface.top) / height))) : above;
    const column = finger ? Math.max(0, Math.floor((finger.x - surface.left) / (cell.width * scale))) : 0;
    const line = active.viewportY + row;
    const before = lines[line]?.translateToString(false, 0, column).length ?? 0;
    return {
      text,
      at: Math.min((starts[line] ?? 0) + before, starts[line + 1] ?? text.length, text.length),
      top: surface.top + row * height,
      isPointed: finger !== undefined,
      lineHeight: cell.height,
    };
  }

  /** The phone was turned, or its keyboard opened. Programs keep their size while the
   * user types, and the end of the screen stays visible. The same goes for what opens
   * `below` it for a while. */
  public layOut(typing = false, below = this.below): void {
    this.below = below;
    const { clientWidth: width, clientHeight: height } = this.host;
    if (width === 0) return;
    if (!typing || width !== this.fullWidth) {
      this.fullWidth = width;
      this.fullHeight = height + below;
    }
    const cell = this.cell();
    if (!this.shown || !cell) return;
    this.room = height;
    this.shown.box.style.width = `${this.shown.term.cols * cell.width}px`;
    this.place();
    this.hooks.onChanged();
  }

  /** Moves the terminal to where the end of its text is visible. */
  private place(): void {
    const cell = this.cell();
    if (!this.shown || !cell || this.fullWidth === 0) return;
    const { term, box } = this.shown;
    const { active } = term.buffer;
    const scale = Math.min(1, this.fullWidth / (term.cols * cell.width));
    const row = cell.height * scale;
    const drawn = term.rows * row;
    const isScrolled = active.viewportY < active.baseY;
    // Whoever scrolls up has to get to the first line too.
    const used = isScrolled
      ? Math.min(drawn, this.room + active.viewportY * row)
      : usedRows(this.lines(), active.cursorY) * row;
    const top = lift({ drawn, used, room: this.room });
    const transform = `translateY(${this.isSmall ? Math.min(0, top) : top}px) scale(${scale})`;
    if (box.style.transform !== transform) box.style.transform = transform;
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
      // Files too.
      linkHandler: { activate: (_ev, address) => this.follow(address), allowNonHttpProtocols: true },
    });
    term.loadAddon(new Unicode11Addon());
    term.unicode.activeVersion = "11";
    term.loadAddon(new WebLinksAddon((_ev, address) => this.follow(address)));
    term.open(box);
    // The message box is for typing. The laptop answers what programs ask.
    if (term.textarea) term.textarea.disabled = true;
    term.onData((keys) => {
      if (this.turning) this.turned += keys;
    });
    const keeper = new BottomKeeper(term);
    const scrolled = () => {
      keeper.scrolled(performance.now());
      if (this.shown?.term === term) this.place();
      this.hooks.onChanged();
    };
    box.querySelector(".xterm-viewport")?.addEventListener("scroll", scrolled);
    const follower = new Follower({ lines: () => this.lines(), turn: (turns) => this.turnWheel(turns) });
    const marks = document.createElement("div");
    marks.className = "marks";
    term.element?.querySelector(".xterm-screen")?.append(marks);
    const shown: Shown = { term, box, keeper, follower, marks };
    term.onRender(() => {
      if (this.shown === shown) this.markFiles();
    });
    term.buffer.onBufferChange(() => follower.reset());
    term.onWriteParsed(() => {
      keeper.keep();
      if (this.shown === shown) follower.drawn();
      if (this.shown?.term !== term) return;
      this.place();
      this.hooks.onChanged();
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
    let holding: number | undefined;
    const along = (ev: PointerEvent) => (dragging === "sideways" ? ev.clientX : ev.clientY);
    layer.addEventListener("pointerdown", (ev) => {
      if (!ev.isPrimary) return;
      this.momentum = 0;
      start = { x: ev.clientX, y: ev.clientY, at: ev.timeStamp };
      speed = 0;
      dragging = null;
      layer.setPointerCapture(ev.pointerId);
      window.clearTimeout(holding);
      holding = window.setTimeout(() => {
        if (!start || dragging) return;
        const { x, y } = start;
        start = null;
        this.hooks.onHold(x, y);
      }, HOLD_MS);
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
      window.clearTimeout(holding);
      const moved = ev.clientX - start.x;
      const paused = ev.timeStamp - last.at >= 60;
      start = null;
      if (!dragging) {
        this.tap(ev.clientX, ev.clientY);
      } else if (dragging === "sideways") {
        this.hooks.onSwipe(moved, paused ? 0 : speed, true);
      } else if (!paused && Math.abs(speed) > 0.2) {
        this.glide(speed);
      }
    });
    layer.addEventListener("pointercancel", () => {
      window.clearTimeout(holding);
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
    this.linkOpened = false;
    // The addons only know the mouse, and only at full size.
    if (!this.isSmall) {
      for (const type of ["mousemove", "mousedown", "mouseup"]) {
        surface.dispatchEvent(new MouseEvent(type, { clientX, clientY, bubbles: true, cancelable: true }));
      }
      surface.dispatchEvent(new MouseEvent("mouseleave"));
    }
    if (this.linkOpened) return;
    const file = this.fileAt(clientX, clientY, surface.getBoundingClientRect());
    if (file) this.hooks.onFile(file);
    else this.hooks.onTap();
  }

  /** Programs choose these addresses. */
  private follow(address: string): void {
    if (/^file:/i.test(address)) this.hooks.onFile(address.replace(/^file:\/\/[^/]*/i, ""));
    else if (/^https?:\/\//i.test(address)) window.open(address, "_blank", "noopener,noreferrer");
    else return;
    this.linkOpened = true;
  }

  /** Underlines the names of files on the screen that can be shown. */
  public markFiles(): void {
    const cell = this.cell();
    if (!this.shown || !cell) return;
    const { term, marks } = this.shown;
    const { active } = term.buffer;
    const lines = Array.from({ length: term.rows }, (_, row) => active.getLine(active.viewportY + row));
    // Names are too small to be tapped in a terminal that is wider than the phone.
    const found = this.isSmall ? [] : findNames(lines.map((line) => line?.translateToString(true) ?? ""));
    const files = this.hooks.onNames(found.map(({ name }) => name));
    this.files = found.filter(({ name }) => files.has(name)).flatMap(({ name, parts }) =>
      parts.map(({ row, start, end }) => ({
        name, row, start: columnOf(lines[row]!, start), end: columnOf(lines[row]!, end),
      })));
    const key = JSON.stringify([this.files, cell]);
    if (marks.dataset.shows === key) return;
    marks.dataset.shows = key;
    marks.replaceChildren(...this.files.map(({ row, start, end }) => {
      const mark = document.createElement("i");
      mark.style.cssText = `left:${start * cell.width}px;top:${row * cell.height}px;width:${(end - start) * cell.width}px;height:${cell.height}px`;
      return mark;
    }));
  }

  /** The name at this place. Lines are thinner than a finger, so those beside it count too. */
  private fileAt(clientX: number, clientY: number, surface: DOMRect): string | null {
    const cell = this.cell();
    if (!cell || this.isSmall) return null;
    const column = Math.floor((clientX - surface.left) / cell.width);
    const row = Math.floor((clientY - surface.top) / cell.height);
    for (const near of [row, row - 1, row + 1]) {
      const names = this.files
        .filter((mark) => mark.row === near && mark.start <= column && column < mark.end)
        .map(({ name }) => name);
      // The longest one is the most complete one.
      if (names.length > 0) return names.reduce((a, b) => (b.length > a.length ? b : a));
    }
    return null;
  }
}

/** Some characters take two cells. */
function columnOf(line: IBufferLine, index: number): number {
  let passed = 0;
  for (let column = 0; column < line.length; column++) {
    const cell = line.getCell(column);
    if (!cell || passed >= index) return column;
    if (cell.getWidth() > 0) passed += cell.getChars().length || 1;
  }
  return line.length;
}

interface Internals {
  _core?: {
    _renderService: { dimensions: { css: { cell: { width: number; height: number } } } };
  };
}
