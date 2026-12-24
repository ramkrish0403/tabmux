import { h } from "./dom";

/** A field in place of a name. `done` gets the new name, or null if it stays as it is. */
export function renameField(name: string, done: (name: string | null) => void): HTMLInputElement {
  const input = h("input", { class: "rename", "aria-label": "New name", spellcheck: "false" });
  input.value = name;
  let isOver = false;
  const finish = (keep: boolean) => {
    if (isOver) return;
    isOver = true;
    const typed = input.value.trim();
    done(keep && typed && typed !== name ? typed : null);
  };
  input.addEventListener("keydown", (ev) => {
    ev.stopPropagation();
    if (ev.key === "Enter") finish(true);
    if (ev.key === "Escape") finish(false);
  });
  input.addEventListener("blur", () => finish(true));
  requestAnimationFrame(() => {
    input.focus();
    input.select();
  });
  return input;
}
