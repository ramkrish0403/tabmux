import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { backend } from "./backend";
import { registerPreviewLinkProvider, type TerminalTabContext } from "./pathLinks";
import { keyPress, matchShortcut } from "./shortcuts";
import { computePreservedScrollLine, isMacPlatform } from "./state";
import { BottomKeeper, jumpKeys, type JumpTarget } from "./terminalScroll";
import type { ResolvedPreview } from "./types";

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

interface ManagedTerminal {
  term: Terminal;
  fit: FitAddon;
  container: HTMLDivElement;
  keeper: BottomKeeper;
  attached: boolean;
  attaching: boolean;
  exited: boolean;
  lastCols: number;
  lastRows: number;
}

const THEME = {
  background: "#14151c",
  foreground: "#d7dce8",
  cursor: "#56d4dd",
  cursorAccent: "#14151c",
  selectionBackground: "rgba(86, 212, 221, 0.24)",
  black: "#1b1d26",
  red: "#f38ba8",
  green: "#a6e3a1",
  yellow: "#f9e2af",
  blue: "#89b4fa",
  magenta: "#cba6f7",
  cyan: "#56d4dd",
  white: "#bac2de",
  brightBlack: "#585b70",
  brightRed: "#f38ba8",
  brightGreen: "#a6e3a1",
  brightYellow: "#f9e2af",
  brightBlue: "#89b4fa",
  brightMagenta: "#cba6f7",
  brightCyan: "#89dceb",
  brightWhite: "#f5f7ff",
};

export class TerminalManager {
  private readonly host: HTMLElement;
  private readonly hooks: TerminalManagerHooks;
  private readonly terminals = new Map<string, ManagedTerminal>();
  private readonly encoder = new TextEncoder();
  private readonly isMac = isMacPlatform();
  private activeTabId: string | null = null;
  private fontSize = DEFAULT_FONT_SIZE;
  private resizeObserver: ResizeObserver;
  private resizeTimer: number | null = null;

  constructor(host: HTMLElement, hooks: TerminalManagerHooks) {
    this.host = host;
    this.hooks = hooks;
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

  public hideAll(): void {
    this.activeTabId = null;
    for (const item of this.terminals.values()) {
      item.container.classList.remove("active");
    }
  }

  public async showTab(tabId: string): Promise<void> {
    this.activeTabId = tabId;
    let entry = this.terminals.get(tabId);
    if (!entry) {
      entry = this.createTerminal(tabId);
      this.terminals.set(tabId, entry);
    }

    for (const [id, item] of this.terminals) {
      item.container.classList.toggle("active", id === tabId);
    }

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
        entry.term.reset();
        if (snapshot.length > 0) {
          // xterm parses writes asynchronously. Anchor only the initial replay.
          entry.term.write(new Uint8Array(snapshot), () => {
            if (this.terminals.get(tabId) === entry) entry.term.scrollToBottom();
          });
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
      if (this.hooks.mayTakeFocus()) entry.term.focus();
    });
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
    if (!this.activeTabId) return;
    this.terminals.get(this.activeTabId)?.term.focus();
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

    try {
      const buf = entry.term.buffer.active;
      const isNormalBuffer = buf.type === "normal";
      const prevViewportY = buf.viewportY;
      const prevBaseY = buf.baseY;

      entry.fit.fit();

      if (isNormalBuffer) {
        const nextBaseY = entry.term.buffer.active.baseY;
        const preservedLine = computePreservedScrollLine(
          prevViewportY,
          prevBaseY,
          nextBaseY,
        );
        if (preservedLine === null || entry.keeper.follows) {
          entry.term.scrollToBottom();
        } else {
          entry.term.scrollToLine(preservedLine);
        }
      }

      const { cols, rows } = entry.term;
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
      // Links that programs mark themselves, as Claude Code does. xterm.js would
      // ask with `confirm()` and open a window, and neither works here.
      linkHandler: {
        activate: (_ev, uri) => this.hooks.onOpenUrl(tabId, uri),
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
    container.append(this.jumpButton(tabId, "top"), this.jumpButton(tabId, "bottom"));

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
      attached: false,
      attaching: false,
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
      if (mod && key === "c" && term.hasSelection()) {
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
        term.input("\n");
        return false;
      }

      // Let global app shortcuts bubble to window keydown listener
      return matchShortcut(keyPress(ev), this.isMac) === null;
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

  private jumpButton(tabId: string, to: JumpTarget): HTMLButtonElement {
    const button = document.createElement("button");
    button.className = `term-jump ${to}`;
    button.title = to === "top" ? "Jump to the top" : "Jump to the bottom";
    button.setAttribute("aria-label", button.title);
    const path = to === "top" ? "M4 3.5h8M8 13V6.5M4.8 9.5L8 6.3l3.2 3.2" : "M4 12.5h8M8 3v6.5M4.8 6.5L8 9.7l3.2-3.2";
    button.innerHTML = `<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${path}"/></svg>`;
    // Keeps the keyboard in the terminal.
    button.addEventListener("mousedown", (ev) => ev.preventDefault());
    button.addEventListener("click", () => this.jump(tabId, to));
    return button;
  }
}
