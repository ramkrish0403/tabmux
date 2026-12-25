import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { backend } from "./backend";
import { h, icon } from "./dom";
import { FindBar } from "./findBar";
import { registerPreviewLinkProvider, type TerminalTabContext } from "./pathLinks";
import { keyPress, matchShortcut } from "./shortcuts";
import { computePreservedScrollLine, isFar, isMacPlatform } from "./state";
import { answerOnlyWhile } from "./terminalAnswers";
import { letProgramsCopy } from "./terminalClipboard";
import { BottomKeeper, jumpKeys, type JumpTarget } from "./terminalScroll";
import { THEME } from "./terminalTheme";
import type { ResolvedPreview, TabDto, TabSnapshot, TermSize } from "./types";

export interface TerminalManagerHooks {
  getTabContext: (tabId: string) => TerminalTabContext | null;
  onOpenPreview: (ctx: TerminalTabContext, tabId: string, resolved: ResolvedPreview) => void;
  onOpenUrl: (tabId: string, url: string) => void;
  /** False while a name is being typed elsewhere in the interface. */
  mayTakeFocus: () => boolean;
}

const DEFAULT_FONT_SIZE = 13.5;
const MIN_FONT_SIZE = 9;
const MAX_FONT_SIZE = 24;
const JUMPS_NEAR_EDGE = 60;
const JUMPS_AFTER_WHEEL_MS = 2500;
const MODIFIERS = new Set(["Shift", "Control", "Alt", "AltGraph", "Meta", "CapsLock"]);

interface ManagedTerminal {
  term: Terminal;
  fit: FitAddon;
  container: HTMLDivElement;
  keeper: BottomKeeper;
  /** Says why it does not fill the window. */
  hint: HTMLElement;
  attached: boolean;
  attaching: boolean;
  /** How often its history is still being drawn, in the sizes it was printed for. */
  replaying: number;
  exited: boolean;
  lastCols: number;
  lastRows: number;
}

export class TerminalManager {
  private readonly host: HTMLElement;
  private readonly hooks: TerminalManagerHooks;
  private readonly terminals = new Map<string, ManagedTerminal>();
  /** The size terminals have in the daemon, by tab. A phone or another laptop may
   * decide it. */
  private sizes = new Map<string, { size: TermSize; onPhone: boolean; onLaptop: boolean }>();
  private readonly encoder = new TextEncoder();
  private readonly isMac = isMacPlatform();
  private activeTabId: string | null = null;
  private fontSize = DEFAULT_FONT_SIZE;
  private resizeObserver: ResizeObserver;
  private readonly findBar: FindBar;
  private resizeTimer: number | null = null;

  constructor(host: HTMLElement, hooks: TerminalManagerHooks) {
    this.host = host;
    this.hooks = hooks;
    this.findBar = new FindBar(host);
    this.resizeObserver = new ResizeObserver(() => {
      this.scheduleFitActive();
    });
    this.resizeObserver.observe(this.host);
    // The mouse button may be let go anywhere.
    for (const end of ["pointerup", "pointercancel", "blur"]) {
      window.addEventListener(end, () => {
        for (const { keeper } of this.terminals.values()) keeper.release(performance.now());
      });
    }
  }

  /** The tab whose terminal is on the screen. */
  public get isShowing(): string | null {
    return this.activeTabId;
  }

  public hideAll(): void {
    this.findBar.close();
    this.activeTabId = null;
    for (const item of this.terminals.values()) {
      item.container.classList.remove("active");
    }
  }

  public async showTab(tabId: string): Promise<void> {
    if (this.activeTabId !== tabId) this.findBar.close();
    this.activeTabId = tabId;
    let entry = this.terminals.get(tabId);
    if (!entry) {
      entry = this.createTerminal(tabId);
      this.terminals.set(tabId, entry);
    }

    const isBack = entry.attached && !entry.container.classList.contains("active");
    for (const [id, item] of this.terminals) {
      item.container.classList.toggle("active", id === tabId);
    }
    // xterm.js measures letters while it draws. What it drew just as the tab was hidden
    // got widths of 0, and would stay stretched.
    if (isBack) entry.term.refresh(0, entry.term.rows - 1);

    // Repeated state updates can arrive while resize/attach is still in flight.
    if (entry.attaching) return;
    if (!entry.attached) {
      entry.attaching = true;
      // Fit xterm.js and sync the PTY size BEFORE requesting the attach snapshot
      // so full-screen TUIs (htop, claude, vim) never render a wide frame into 80x24.
      await this.fitTabAndSync(tabId, true);

      try {
        const snapshot = await backend.attachTab(tabId);
        if (this.terminals.get(tabId) !== entry) return;
        // Those of other laptops come as an event.
        if (!isFar(tabId)) {
          entry.term.reset();
          this.replay(tabId, entry, snapshot);
        }
      } catch (err) {
        if (this.terminals.get(tabId) !== entry) return;
        entry.term.writeln(`\r\n\x1b[31m[tabmux] attach error: ${String(err)}\x1b[0m`);
      } finally {
        entry.attaching = false;
        entry.attached = true;
      }
    }

    requestAnimationFrame(() => {
      if (this.activeTabId !== tabId || this.terminals.get(tabId) !== entry) return;
      void this.fitTabAndSync(tabId, false);
      if (this.hooks.mayTakeFocus() && !this.findBar.isOpen) entry.term.focus();
    });
  }

  /** Draws the history. Programs move the cursor for the width they know, so each
   * part needs the size it was printed for. xterm.js parses asynchronously, and an
   * empty write marks a place in its queue. */
  private replay(tabId: string, entry: ManagedTerminal, { data, sizes }: TabSnapshot): void {
    const bytes = new Uint8Array(data);
    const { term } = entry;
    entry.replaying++;
    // Daemons from before the phone page do not know the sizes.
    if (sizes.length === 0 && bytes.length > 0) term.write(bytes);
    sizes.forEach(({ at, size }, i) => {
      term.write("", () => term.resize(size.cols, size.rows));
      const part = bytes.subarray(at, sizes[i + 1]?.at);
      if (part.length > 0) term.write(part);
    });
    term.write("", () => {
      entry.replaying--;
      if (this.terminals.get(tabId) !== entry) return;
      this.takeSize(tabId, entry);
      term.scrollToBottom();
    });
  }

  /** A terminal of another laptop starts over, for example after it was asleep. */
  public drawPicture(tabId: string, picture: TabSnapshot): void {
    const entry = this.terminals.get(tabId);
    if (!entry) return;
    entry.exited = false;
    // After what is still to be drawn.
    entry.term.write("", () => entry.term.reset());
    this.replay(tabId, entry, picture);
  }

  /** Call with every new state, before showing a tab. */
  public setSizes(tabs: TabDto[]): void {
    const before = this.sizes;
    this.sizes = new Map(
      tabs.flatMap(({ id, size, on_phone, on_laptop }) =>
        size ? [[id, { size, onPhone: on_phone === true, onLaptop: on_laptop === true }]] : []),
    );
    for (const [id, entry] of this.terminals) {
      const [was, is] = [before.get(id), this.sizes.get(id)];
      // The size of the window is followed right here.
      if (!was?.onPhone && !is?.onPhone) continue;
      if (JSON.stringify(was) === JSON.stringify(is)) continue;
      // After the output for the size before, and ahead of what is drawn for this one.
      entry.term.write("", () => {
        if (this.terminals.get(id) === entry && !entry.replaying) this.takeSize(id, entry);
      });
    }
  }

  private takeSize(tabId: string, entry: ManagedTerminal): void {
    const now = this.sizes.get(tabId);
    const wasOnPhone = entry.container.classList.contains("on-phone");
    entry.container.classList.toggle("on-phone", now?.onPhone === true);
    entry.hint.textContent = now?.onLaptop
      ? "Sized for another screen. Click or type to use it here"
      : "Phone size. Click or type to use it here";
    const { cols, rows } = entry.term;
    // Also when the phone leaves a tab in the back. Its program draws for the size
    // of the window at once, long before the tab is shown and fitted again.
    const phoneDecides = now?.onPhone || wasOnPhone;
    if (now && phoneDecides && (now.size.cols !== cols || now.size.rows !== rows)) {
      this.keepingPlace(entry, () => entry.term.resize(now.size.cols, now.size.rows));
    }
    void this.fitTabAndSync(tabId, false);
  }

  /** The user works in this terminal here, so nobody else decides its size any longer. */
  private usedHere(tabId: string): void {
    if (this.sizes.get(tabId)?.onPhone) void backend.useTabHere(tabId).catch(() => {});
  }

  public writeOutput(tabId: string, bytes: Uint8Array): void {
    const entry = this.terminals.get(tabId);
    if (!entry || !entry.attached) return;
    entry.term.write(bytes);
  }

  public hasExited(tabId: string): boolean {
    return this.terminals.get(tabId)?.exited ?? false;
  }

  public markExited(tabId: string, code: number): void {
    const entry = this.terminals.get(tabId);
    if (!entry) return;
    entry.exited = true;
    entry.term.writeln(
      `\r\n\x1b[2m[tabmux] process exited (${code}) — press Enter to restart shell\x1b[0m`,
    );
  }

  public markRestarted(tabId: string): void {
    const entry = this.terminals.get(tabId);
    if (!entry) return;
    entry.exited = false;
    entry.term.clear();
    if (this.activeTabId === tabId) entry.term.focus();
  }

  public pruneRemovedTabs(liveIds: Set<string>): void {
    for (const [id, entry] of this.terminals) {
      if (!liveIds.has(id)) {
        if (id === this.activeTabId) this.findBar.close();
        entry.term.dispose();
        entry.container.remove();
        this.terminals.delete(id);
      }
    }
  }

  public adjustFontSize(delta: number | "reset"): void {
    this.fontSize =
      delta === "reset"
        ? DEFAULT_FONT_SIZE
        : Math.max(MIN_FONT_SIZE, Math.min(MAX_FONT_SIZE, this.fontSize + delta));

    for (const entry of this.terminals.values()) {
      entry.term.options.fontSize = this.fontSize;
    }
    this.scheduleFitActive();
  }

  public focusActive(): void {
    if (this.findBar.isOpen) this.findBar.focus();
    else if (this.activeTabId) this.terminals.get(this.activeTabId)?.term.focus();
  }

  /** Lets the user look for text in the terminal on the screen. False if there is none. */
  public find(): boolean {
    const entry = this.activeTabId && this.terminals.get(this.activeTabId);
    if (!entry) return false;
    this.findBar.open(entry);
    return true;
  }

  /** Jumps to the first or last line of a tab's history. */
  public jump(tabId: string, to: JumpTarget): void {
    const entry = this.terminals.get(tabId);
    if (!entry) return;
    const { term, keeper } = entry;
    if (term.buffer.active.type === "alternate") {
      if (!entry.exited) void backend.writeInput(tabId, this.encoder.encode(jumpKeys(to, term.modes)));
    } else if (to === "top") {
      keeper.stopFollowing();
      term.scrollToTop();
    } else {
      term.scrollToBottom();
    }
    term.focus();
  }

  public scheduleFitActive(): void {
    if (this.resizeTimer !== null) {
      window.clearTimeout(this.resizeTimer);
    }
    this.resizeTimer = window.setTimeout(() => {
      this.resizeTimer = null;
      if (this.activeTabId) {
        void this.fitTabAndSync(this.activeTabId, false);
      }
    }, 30);
  }

  private async fitTabAndSync(tabId: string, forceResize: boolean): Promise<void> {
    const entry = this.terminals.get(tabId);
    if (!entry || !entry.container.classList.contains("active")) return;
    if (entry.container.clientWidth === 0 || entry.container.clientHeight === 0) return;
    if (entry.replaying) return;

    try {
      const onPhone = this.sizes.get(tabId)?.onPhone;
      if (!onPhone) this.keepingPlace(entry, () => entry.fit.fit());
      // The daemon keeps the size of this window for when the other device is done.
      const { cols, rows } = (onPhone && entry.fit.proposeDimensions()) || entry.term;
      shrink(entry.term, { cols, rows });
      entry.container.classList.toggle("same-size", cols === entry.term.cols && rows === entry.term.rows);
      if (
        cols >= 10 &&
        rows >= 4 &&
        (forceResize || cols !== entry.lastCols || rows !== entry.lastRows)
      ) {
        entry.lastCols = cols;
        entry.lastRows = rows;
        await backend.resizeTab(tabId, cols, rows);
      }
    } catch {
      // Ignore transient layout measurements while hidden
    }
  }

  /** Resizing breaks lines anew, so the same lines are elsewhere afterwards. */
  private keepingPlace(entry: ManagedTerminal, resize: () => void): void {
    const { type, viewportY, baseY } = entry.term.buffer.active;
    resize();
    if (type !== "normal") return;
    const line = computePreservedScrollLine(viewportY, baseY, entry.term.buffer.active.baseY);
    if (line === null || entry.keeper.follows) {
      entry.term.scrollToBottom();
    } else {
      entry.term.scrollToLine(line);
    }
  }

  private createTerminal(tabId: string): ManagedTerminal {
    const container = document.createElement("div");
    container.className = "term-surface";
    this.host.appendChild(container);

    const term = new Terminal({
      cursorBlink: true,
      cursorStyle: "bar",
      fontFamily:
        '"Fira Mono", "SF Mono", "JetBrains Mono", Menlo, Monaco, "DejaVu Sans Mono", monospace',
      fontSize: this.fontSize,
      lineHeight: 1.24,
      scrollback: 5000,
      allowProposedApi: true,
      theme: THEME,
      // Marks text where a program uses the mouse itself, as Shift does on Linux.
      macOptionClickForcesSelection: true,
      // Links that programs mark themselves, as Claude Code does. xterm.js would
      // ask with `confirm()` and open a window, and neither works here.
      linkHandler: {
        activate: (_ev, uri) => {
          if (/^file:/i.test(uri)) void this.openFile(tabId, uri);
          else if (/^https?:/i.test(uri)) this.hooks.onOpenUrl(tabId, uri);
        },
        // Files too.
        allowNonHttpProtocols: true,
        // Their text can differ from their address.
        hover: (_ev, uri) => {
          container.title = uri;
        },
        leave: () => container.removeAttribute("title"),
      },
    });

    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(
      new WebLinksAddon((_ev, uri) => {
        this.hooks.onOpenUrl(tabId, uri);
      }),
    );
    const unicode = new Unicode11Addon();
    term.loadAddon(unicode);
    term.unicode.activeVersion = "11";

    term.open(container);
    const keeper = new BottomKeeper(term);
    this.watchScrolling(container, term, keeper);
    const hint = document.createElement("div");
    hint.className = "term-on-phone";
    const jumps = h("div", { class: "term-jumps" }, this.jumpButton(tabId, "top"), this.jumpButton(tabId, "bottom"));
    container.append(jumps, hint);
    this.watchForJumps(container, jumps, term);
    container.addEventListener("pointerdown", () => this.usedHere(tabId), true);

    const isElsewhere = () => this.sizes.get(tabId)?.onLaptop;
    answerOnlyWhile(term, () =>
      !isElsewhere() &&
      // Its laptop sent what was answered long ago.
      !(isFar(tabId) && entry.replaying > 0));
    // Only where the user is, and nothing that was copied long ago.
    letProgramsCopy(
      term,
      () => this.activeTabId === tabId && document.hasFocus() && !isElsewhere() && entry.replaying === 0,
      (text) => void backend.writeClipboard(text).catch(() => {}),
    );

    registerPreviewLinkProvider(
      term,
      () => this.hooks.getTabContext(tabId),
      (ctx, resolved) => this.hooks.onOpenPreview(ctx, tabId, resolved),
    );

    const entry: ManagedTerminal = {
      term,
      fit,
      container,
      keeper,
      hint,
      attached: false,
      attaching: false,
      replaying: 0,
      exited: false,
      lastCols: 0,
      lastRows: 0,
    };

    // Intercept copy/paste & app-level shortcuts before xterm swallows them.
    term.attachCustomKeyEventHandler((ev: KeyboardEvent) => {
      if (ev.type !== "keydown") return true;
      const mod = this.isMac ? ev.metaKey : ev.ctrlKey && ev.shiftKey;
      const key = ev.key.toLowerCase();

      // Copy selection via native OS clipboard
      // Option marks text where a program uses the mouse. While it is still held, C types "ç".
      const copies = key === "c" || (this.isMac && ev.altKey && ev.code === "KeyC");
      if (mod && copies && term.hasSelection()) {
        ev.preventDefault();
        const selected = term.getSelection();
        term.clearSelection();
        void backend.writeClipboard(selected).catch(() => {
          void navigator.clipboard.writeText(selected).catch(() => {});
        });
        return false;
      }

      // Paste via native OS clipboard (preventDefault stops WebKitGTK/WKWebView's
      // duplicate native paste, and term.paste() preserves bracketed paste).
      if (mod && key === "v") {
        ev.preventDefault();
        this.usedHere(tabId);
        void backend
          .readClipboard()
          .then((text) => {
            if (text) {
              term.paste(text);
            }
          })
          .catch(() => {
            void navigator.clipboard
              .readText()
              .then((text) => {
                if (text) term.paste(text);
              })
              .catch(() => {});
          });
        return false;
      }

      // xterm.js sends the same code for Enter with and without Shift. Coding agents
      // read a line feed as a new line, and shells read it as Enter.
      if (ev.key === "Enter" && ev.shiftKey && !ev.ctrlKey && !ev.altKey && !ev.metaKey) {
        ev.preventDefault();
        this.usedHere(tabId);
        term.input("\n");
        return false;
      }

      // Let global app shortcuts bubble to window keydown listener
      if (matchShortcut(keyPress(ev), this.isMac) !== null) return false;
      if (!MODIFIERS.has(ev.key)) this.usedHere(tabId);
      return true;
    });

    term.onData((data) => {
      if (entry.exited) {
        if (data === "\r" || data === "\n") {
          entry.exited = false;
          void backend.restartTab(tabId).then(() => this.markRestarted(tabId));
        }
        return;
      }
      void backend.writeInput(tabId, this.encoder.encode(data));
    });

    term.onBinary((data) => {
      if (entry.exited) return;
      const bytes = new Uint8Array(data.length);
      for (let i = 0; i < data.length; i++) {
        bytes[i] = data.charCodeAt(i) & 0xff;
      }
      void backend.writeInput(tabId, bytes);
    });

    return entry;
  }

  /** Programs may mark names of files themselves. Only previews can be opened. */
  private async openFile(tabId: string, address: string): Promise<void> {
    const ctx = this.hooks.getTabContext(tabId);
    if (!ctx) return;
    const path = address.replace(/^file:\/\/[^/]*/i, "");
    const [file] = await backend.resolvePreviewPaths(ctx.cwd, [path], ctx.laptopId).catch(() => []);
    if (file) this.hooks.onOpenPreview(ctx, tabId, file);
  }

  /** Tells the user's own scrolling from the view moving by itself. */
  private watchScrolling(container: HTMLElement, term: Terminal, keeper: BottomKeeper): void {
    const acted = () => keeper.userActed(performance.now());
    container.addEventListener("wheel", acted, { capture: true, passive: true });
    container.addEventListener("pointerdown", () => keeper.press(), true);
    container.addEventListener(
      "keydown",
      (ev) => {
        if (ev.shiftKey && (ev.key === "PageUp" || ev.key === "PageDown")) acted();
      },
      true,
    );
    // Added after xterm's own listener, so the terminal has moved by the time this runs.
    container
      .querySelector(".xterm-viewport")
      ?.addEventListener("scroll", () => keeper.scrolled(performance.now()));
    term.onWriteParsed(() => keeper.keep());
  }

  /** The buttons would cover what an agent writes at the bottom. So they only show to
   * somebody who has scrolled or whose mouse is where scroll bars are. */
  private watchForJumps(container: HTMLElement, jumps: HTMLElement, term: Terminal): void {
    let timer = 0;
    const look = () => {
      const { baseY, viewportY } = term.buffer.active;
      jumps.classList.toggle("away", viewportY < baseY);
    };
    container.querySelector(".xterm-viewport")?.addEventListener("scroll", look);
    term.onWriteParsed(look);
    container.addEventListener("mousemove", (ev) => {
      const { right } = container.getBoundingClientRect();
      jumps.classList.toggle("near", right - ev.clientX < JUMPS_NEAR_EDGE || jumps.contains(ev.target as Node));
    });
    container.addEventListener("mouseleave", () => jumps.classList.remove("near"));
    // Programs that keep their own history never tell where in it they are.
    container.addEventListener("wheel", () => {
      jumps.classList.add("used");
      window.clearTimeout(timer);
      timer = window.setTimeout(() => jumps.classList.remove("used"), JUMPS_AFTER_WHEEL_MS);
    }, { capture: true, passive: true });
  }

  private jumpButton(tabId: string, to: JumpTarget): HTMLButtonElement {
    const [name, arrow, title] = to === "top" ? ["Top", "up", "Jump to the top"] as const : ["Latest", "down", "Jump to the bottom"] as const;
    const button = h("button", { class: `term-jump ${to}`, title }, icon(arrow, 2), name);
    // Keeps the keyboard in the terminal.
    button.addEventListener("mousedown", (ev) => ev.preventDefault());
    button.addEventListener("click", () => this.jump(tabId, to));
    return button;
  }
}

/** Another laptop's window can have more room. Its terminal gets smaller letters then,
 * so that all of it is visible. */
function shrink({ element, cols, rows }: Terminal, room: TermSize): void {
  if (!element) return;
  const scale = Math.min(1, room.cols / cols, room.rows / rows);
  const isLarger = scale > 0 && scale < 1;
  element.style.transform = isLarger ? `scale(${scale})` : "";
  element.style.width = element.style.height = isLarger ? `${100 / scale}%` : "";
}
