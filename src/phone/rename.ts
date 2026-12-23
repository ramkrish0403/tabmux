import { h } from "../dom";

/** Asks for a new name for a tab or a workspace. */
export class Rename {
  private readonly title = h("b", {});
  private readonly input = h("input", {
    type: "text", maxlength: "200", autocomplete: "off", autocapitalize: "off", enterkeyhint: "done", "aria-label": "New name",
  });
  private readonly problem = h("p", { hidden: true }, "That needs a connection to the laptop. It comes back by itself.");
  private readonly save = h("button", { type: "submit", class: "save" }, "Save");
  public readonly element: HTMLFormElement;
  private before = "";
  private isConnected = true;
  private done: (name: string | null) => void = () => {};

  constructor() {
    const cancel = h("button", { type: "button" }, "Cancel");
    this.element = h("form", { class: "question" }, this.title, this.input, this.problem, h("div", {}, cancel, this.save));
    cancel.addEventListener("click", () => this.done(null));
    this.input.addEventListener("input", () => this.draw());
    this.element.addEventListener("submit", (ev) => {
      ev.preventDefault();
      const name = this.input.value.trim();
      if (!this.save.disabled) this.done(name === this.before ? null : name);
    });
  }

  /** `done` gets the new name, or nothing if everything stays as it is. */
  public open(what: "tab" | "workspace", name: string, done: (name: string | null) => void): void {
    this.title.textContent = `Rename this ${what}`;
    this.input.value = this.before = name;
    this.done = done;
    this.draw();
  }

  /** Has to follow a tap directly, or the keyboard stays away. */
  public focus(): void {
    this.input.focus();
    this.input.select();
  }

  public connected(isConnected: boolean): void {
    if (this.isConnected === isConnected) return;
    this.isConnected = isConnected;
    this.draw();
  }

  private draw(): void {
    this.problem.hidden = this.isConnected;
    this.save.disabled = !this.isConnected || this.input.value.trim() === "";
  }
}
