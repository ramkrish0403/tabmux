import { h } from "../dom";
import { wordAt } from "./copyText";

/** The text of a terminal, and the place in it that the user looks at. */
export interface Picked {
  text: string;
  at: number;
  /** How far from the top of the page that place is now. */
  top: number;
  /** Whether the user pointed at it. */
  isPointed: boolean;
  lineHeight: number;
}

/** A still picture of the terminal, in front of it and just as large, whose text the phone
 * itself can select. In the terminal, what an agent writes would undo the selection. */
export class CopyView {
  public readonly element: HTMLElement;
  private readonly text = h("div", { class: "copy-text scroll" });
  private readonly hint = h("p", { class: "pill" });
  private readonly copyButton = h("button", { type: "button", class: "copy-it" }, "Copy");
  private readonly allButton = h("button", { type: "button" }, "Select all");
  private readonly doneButton = h("button", { type: "button" }, "Done");
  private content = new Text();
  /** What is selected, or was when a button was touched: some phones drop it then. */
  private range: Range | null = null;
  private isTouched = false;

  constructor(private readonly onCopied: () => void) {
    const buttons = h("div", { class: "copy-buttons" }, this.doneButton, this.allButton, this.copyButton);
    this.element = h("div", { class: "copying", hidden: true }, this.text, this.hint, buttons);
    buttons.addEventListener("mousedown", (ev) => ev.preventDefault());
    buttons.addEventListener("pointerdown", () => { this.isTouched = true; });
    for (const end of ["pointerup", "pointercancel"]) {
      window.addEventListener(end, () => window.setTimeout(() => { this.isTouched = false; }, 50));
    }
    this.doneButton.addEventListener("click", () => this.close());
    this.allButton.addEventListener("click", () => this.select(0, this.content.length));
    this.copyButton.addEventListener("click", () => this.copy());
    document.addEventListener("selectionchange", () => {
      if (!this.isTouched) this.selected();
    });
  }

  public get isOpen(): boolean {
    return !this.element.hidden;
  }

  public open({ text, at, top, isPointed, lineHeight }: Picked): void {
    this.content = new Text(text);
    this.text.style.lineHeight = `${lineHeight}px`;
    this.text.replaceChildren(this.content);
    this.element.hidden = false;
    this.hint.textContent = "Hold a word to select it";
    this.range = null;
    const place = document.createRange();
    place.setStart(this.content, at);
    place.setEnd(this.content, Math.min(at + 1, text.length));
    this.text.scrollTop = 0;
    this.text.scrollTop = place.getBoundingClientRect().top - top;
    const word = isPointed ? wordAt(text, at) : null;
    if (word) this.select(...word);
    else this.selected();
  }

  public close(): void {
    if (!this.isOpen) return;
    this.element.hidden = true;
    this.range = null;
    this.text.replaceChildren();
    getSelection()?.removeAllRanges();
  }

  private select(start: number, end: number): void {
    getSelection()?.setBaseAndExtent(this.content, start, this.content, end);
    this.selected();
  }

  private selected(): void {
    if (!this.isOpen) return;
    const selection = getSelection();
    const range = selection?.rangeCount ? selection.getRangeAt(0) : null;
    const isHere = range !== null && !range.collapsed && range.intersectsNode(this.content);
    this.range = isHere ? range.cloneRange() : null;
    this.copyButton.disabled = !isHere;
    this.hint.hidden = isHere;
  }

  private copy(): void {
    if (!this.range) return;
    const { range } = this;
    const selection = getSelection();
    if (selection?.isCollapsed) {
      selection.removeAllRanges();
      selection.addRange(range);
    }
    const text = range.toString();
    // The newer way needs an encrypted connection.
    const put = (ev: ClipboardEvent) => {
      ev.clipboardData?.setData("text/plain", text);
      ev.preventDefault();
    };
    document.addEventListener("copy", put, { once: true });
    const isCopied = document.execCommand("copy");
    document.removeEventListener("copy", put);
    if (!isCopied) {
      this.hint.textContent = "This browser refused. Try its own Copy above the text.";
      this.hint.hidden = false;
      return;
    }
    this.close();
    this.onCopied();
  }
}
