import { SearchAddon } from "@xterm/addon-search";
import type { Terminal } from "@xterm/xterm";
import { h, icon } from "./dom";
import type { BottomKeeper } from "./terminalScroll";
import { FOUND } from "./terminalTheme";

const MOST = 1000;

export interface Searched {
  term: Terminal;
  keeper: BottomKeeper;
}

export function foundText(text: string, index: number, count: number): string {
  if (!text) return "";
  if (count === 0) return "Nothing found";
  return index < 0 ? `${count} or more` : `${index + 1} of ${count}`;
}

/** Runs a search, which moves the view. An agent that goes on writing must not move it
 * back to the end. */
export function search(keeper: BottomKeeper, find: () => void): void {
  keeper.userActed(performance.now());
  find();
  keeper.scrolled(performance.now());
}

/** Finds text in the terminal on the screen. The newest is found first, because that is
 * where one usually is, and `Enter` goes up from there. */
export class FindBar {
  private readonly input = h("input", {
    "aria-label": "Find in this terminal", placeholder: "Find in this terminal",
    spellcheck: "false", autocomplete: "off", autocapitalize: "off",
  });
  private readonly count = h("span", { role: "status" });
  private readonly hint = h("p", { hidden: true }, "This program keeps its own history, so only the screen is searched.");
  private readonly element = h("div", { class: "find-bar", role: "search", hidden: true },
    h("div", {},
      icon("find", 2), this.input, this.count,
      this.button("up", "Further up (Enter)", () => this.go("up")),
      this.button("down", "Further down (Shift+Enter)", () => this.go("down")),
      this.button("close", "Close (Esc)", () => this.leave()),
    ),
    this.hint,
  );
  private searched: (Searched & { addon: SearchAddon }) | null = null;

  constructor(host: HTMLElement) {
    host.append(this.element);
    this.input.addEventListener("input", () => this.go("up", true));
    this.input.addEventListener("keydown", (ev) => {
      if (ev.isComposing) return;
      if (ev.key === "Enter") this.go(ev.shiftKey ? "down" : "up");
      else if (ev.key === "Escape") this.leave();
      else return;
      ev.preventDefault();
      ev.stopPropagation();
    });
  }

  public get isOpen(): boolean {
    return this.searched !== null;
  }

  public open(target: Searched): void {
    if (this.searched?.term !== target.term) {
      this.close();
      const addon = new SearchAddon({ highlightLimit: MOST });
      target.term.loadAddon(addon);
      addon.onDidChangeResults(({ resultIndex, resultCount }) => {
        this.count.textContent = foundText(this.input.value, resultIndex, resultCount);
      });
      this.searched = { ...target, addon };
      this.element.hidden = false;
      if (this.input.value) this.go("up", true);
    }
    this.focus();
    this.input.select();
  }

  public focus(): void {
    this.input.focus();
  }

  /** What was looked for stays, for the next time. */
  public close(): void {
    if (!this.searched) return;
    const { term, addon } = this.searched;
    this.searched = null;
    addon.dispose();
    term.clearSelection();
    this.element.hidden = true;
    this.count.textContent = "";
  }

  private leave(): void {
    const term = this.searched?.term;
    this.close();
    term?.focus();
  }

  /** While typing, what is found already may stay if it still fits. */
  private go(where: "up" | "down", incremental = false): void {
    if (!this.searched) return;
    const { term, keeper, addon } = this.searched;
    const text = this.input.value;
    this.hint.hidden = term.buffer.active.type !== "alternate";
    if (!text) {
      addon.clearDecorations();
      term.clearSelection();
      this.count.textContent = "";
      return;
    }
    const options = { incremental, decorations: FOUND };
    search(keeper, () => {
      if (where === "up") addon.findPrevious(text, options);
      else addon.findNext(text, options);
    });
  }

  private button(picture: Parameters<typeof icon>[0], name: string, action: () => void): HTMLButtonElement {
    const button = h("button", { type: "button", title: name, "aria-label": name }, icon(picture, 2));
    // Leaves the keyboard in the field.
    button.addEventListener("mousedown", (ev) => ev.preventDefault());
    button.addEventListener("click", action);
    return button;
  }
}
