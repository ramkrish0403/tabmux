import { h } from "./dom";
import { keyPress } from "./shortcuts";

interface Opening {
  /** Opening the same thing again closes it. */
  name: string;
  /** What it belongs to. Without it, the popup opens in the middle. */
  at?: HTMLElement | MouseEvent;
  side?: "below" | "above" | "beside";
  content: Node[];
  className?: string;
  closed?: () => void;
}

interface Choice {
  text: string;
  /** A second, quieter line. */
  sub?: string;
  icon?: Node | null;
  /** The key that does the same. */
  key?: string;
  sign?: Node | null;
  /** Cannot be used at the moment. `sub` should say why. */
  off?: boolean;
  bad?: boolean;
  /** The popup stays, usually to show something else. */
  stays?: boolean;
  action?: () => void;
}

interface Question {
  title: string;
  text: string;
}

interface Answer<T> {
  text: string;
  className?: "bad" | "go";
  is: T;
}

interface PopupHooks {
  /** Where it is now, or null once it closed. Web pages make room for it. */
  placed: (popup: DOMRect | null) => void;
  opened: () => void;
  closed: () => void;
}

const EDGE = 8;

/** Menus, lists and questions that open above the content, one at a time. */
export class Popup {
  public readonly element = h("div", { class: "pop", hidden: true });
  private opening: Opening | null = null;
  private anchor: DOMRect | null = null;
  private answer: ((index: number | null) => void) | null = null;
  private isPressed = false;
  /** What to do once the mouse button is up again. */
  private later: (() => void) | null = null;

  constructor(root: HTMLElement, private readonly hooks: PopupHooks) {
    root.appendChild(this.element);
    this.element.addEventListener("mousedown", (ev) => {
      // Leaves the keyboard where it is.
      if (!(ev.target as Element).closest("input")) ev.preventDefault();
      this.isPressed = ev.button === 0;
    });
    const released = () => {
      // The click itself comes right after this event.
      window.setTimeout(() => {
        this.isPressed = false;
        const { later } = this;
        this.later = null;
        later?.();
      });
    };
    window.addEventListener("mouseup", released);
    window.addEventListener("blur", released);
    this.element.addEventListener("mousemove", (ev) => {
      const choice = (ev.target as Element).closest<HTMLElement>(".choice:not(:disabled)");
      if (choice) this.mark(choice);
    });
    document.addEventListener("mousedown", (ev) => {
      const { at } = this.opening ?? {};
      const target = ev.target as Node;
      if (!this.opening || this.element.contains(target)) return;
      if (at instanceof HTMLElement && at.contains(target)) return;
      this.close();
    });
    // A click into a web page only shows this way.
    window.addEventListener("blur", () => {
      if (!this.answer) this.close();
    });
    window.addEventListener("resize", () => {
      if (this.anchor) this.close();
      else this.place();
    });
    window.addEventListener("keydown", (ev) => this.pressed(ev), true);
  }

  public get isOpen(): boolean {
    return this.opening !== null;
  }

  public shows(name: string): boolean {
    return this.opening?.name === name;
  }

  public toggle(opening: Opening): void {
    if (this.shows(opening.name)) this.close();
    else this.open(opening);
  }

  public open(opening: Opening): void {
    this.end();
    this.hooks.opened();
    this.opening = opening;
    const { at } = opening;
    this.anchor = null;
    if (at instanceof HTMLElement) {
      this.anchor = at.getBoundingClientRect();
      at.classList.add("open");
    } else if (at) this.anchor = new DOMRect(at.clientX, at.clientY);
    this.element.className = `pop ${opening.className ?? ""}`;
    this.element.hidden = false;
    this.draw(opening.content);
  }

  /** Draws news into it. Replacing a choice while it is pressed would lose the click,
   * so that waits. It may be closed by then. */
  public update(draw: () => void): void {
    if (this.isPressed) this.later = draw;
    else draw();
  }

  /** Shows something else in the same place. */
  public draw(content: Node[]): void {
    if (!this.opening) return;
    this.element.replaceChildren(...content);
    this.place();
  }

  public close(): void {
    if (!this.opening) return;
    this.end();
    this.hooks.placed(null);
    this.hooks.closed();
  }

  /** Asks before something that cannot be undone. */
  public async ask({ confirm, ...question }: Question & { confirm: string }): Promise<boolean> {
    return (await this.choose(question, [{ text: confirm, className: "bad", is: true }])) === true;
  }

  /** Asks for one of these answers. The last one has the keyboard. Null means none of them. */
  public async choose<T>({ title, text }: Question, answers: Answer<T>[]): Promise<T | null> {
    const cancel = h("button", { class: "button" }, "Cancel");
    const buttons = answers.map((answer) => h("button", { class: `button ${answer.className ?? ""}` }, answer.text));
    this.open({
      name: "question",
      className: "question",
      content: [h("h2", {}, title), h("p", {}, text), h("footer", {}, cancel, ...buttons)],
    });
    const answered = new Promise<number | null>((resolve) => { this.answer = resolve; });
    cancel.addEventListener("click", () => this.close());
    buttons.forEach((button, index) => button.addEventListener("click", () => {
      this.settle(index);
      this.close();
    }));
    buttons[buttons.length - 1]?.focus();
    const index = await answered;
    return index === null ? null : answers[index].is;
  }

  private settle(index: number | null): void {
    this.answer?.(index);
    this.answer = null;
  }

  private end(): void {
    const { opening } = this;
    if (!opening) return;
    this.opening = null;
    if (opening.at instanceof HTMLElement) opening.at.classList.remove("open");
    this.element.hidden = true;
    this.settle(null);
    opening.closed?.();
  }

  /** Call after its content changed. */
  public place(): void {
    const { element, anchor, opening } = this;
    if (!opening) return;
    const { offsetWidth: width, offsetHeight: height } = element;
    let [x, y] = [(window.innerWidth - width) / 2, Math.max(84, (window.innerHeight - height) * 0.3)];
    if (opening.className?.includes("go-to")) y = 84;
    if (anchor) {
      [x, y] = {
        below: [anchor.left, anchor.bottom + 4],
        above: [anchor.left, anchor.top - height - 6],
        beside: [anchor.right + 4, anchor.top],
      }[opening.side ?? "below"];
    }
    const within = (at: number, room: number, size: number) => Math.round(Math.max(EDGE, Math.min(at, room - size - EDGE)));
    element.style.left = `${within(x, window.innerWidth, width)}px`;
    element.style.top = `${within(y, window.innerHeight, height)}px`;
    this.hooks.placed(element.getBoundingClientRect());
  }

  private choices(): HTMLElement[] {
    return [...this.element.querySelectorAll<HTMLElement>(".choice:not(:disabled)")];
  }

  /** Marks the choice that Enter takes. */
  public mark(choice: HTMLElement | undefined): void {
    for (const other of this.element.querySelectorAll(".choice.marked")) other.classList.remove("marked");
    choice?.classList.add("marked");
  }

  private pressed(ev: KeyboardEvent): void {
    if (!this.opening) return;
    const handled = () => {
      ev.preventDefault();
      ev.stopPropagation();
    };
    if (ev.key === "Escape") {
      handled();
      this.close();
      return;
    }
    if (this.answer) {
      // Only its buttons can be used, and Enter takes the one with the keyboard.
      if (["Tab", "ArrowLeft", "ArrowRight"].includes(keyPress(ev).key)) {
        handled();
        const buttons = [...this.element.querySelectorAll("button")];
        const isBack = ev.key === "ArrowLeft" || ev.shiftKey;
        const now = buttons.findIndex((button) => button === document.activeElement);
        buttons[(now + (isBack ? buttons.length - 1 : 1)) % buttons.length].focus();
      } else if (["Enter", " "].includes(ev.key)) ev.stopPropagation();
      else handled();
      return;
    }
    if (ev.isComposing) return;
    const choices = this.choices();
    const marked = choices.findIndex((choice) => choice.classList.contains("marked"));
    if (choices.length > 0 && (ev.key === "ArrowDown" || ev.key === "ArrowUp")) {
      handled();
      const from = marked < 0 && ev.key === "ArrowUp" ? 0 : marked;
      const next = choices[(from + (ev.key === "ArrowDown" ? 1 : -1) + choices.length) % choices.length];
      this.mark(next);
      next.scrollIntoView({ block: "nearest" });
    } else if (ev.key === "Enter" && marked >= 0) {
      handled();
      choices[marked].click();
    } else if (!["Control", "Shift", "Alt", "Meta"].includes(ev.key) && !(ev.target instanceof HTMLInputElement && this.element.contains(ev.target))) {
      // Typed for what is below.
      this.close();
    }
  }

  /** A button in a popup that does one thing. */
  public choice(choice: Choice): HTMLButtonElement {
    const { text, sub, icon, key, sign, off, bad, stays, action } = choice;
    const button = h("button", { class: `choice${bad ? " bad" : ""}`, disabled: off === true },
      icon ?? h("i", { class: "no-icon" }),
      h("span", {}, h("b", {}, text), sub ? h("small", {}, sub) : null),
      key ? h("kbd", {}, key) : null,
      sign,
    );
    button.addEventListener("click", () => {
      if (!stays) this.close();
      action?.();
    });
    return button;
  }
}

export function title(text: string, note?: string | null): HTMLElement {
  return h("header", {}, h("b", {}, text), note ? h("small", {}, note) : null);
}

export function separator(): HTMLElement {
  return h("hr", {});
}
