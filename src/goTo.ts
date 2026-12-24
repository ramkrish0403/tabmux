import { h, icon } from "./dom";
import type { Popup } from "./popup";

/** Something that can be opened by its name. */
export interface Place {
  /** Stays the same while its name and place in the list change. */
  id: string;
  kind: "tab" | "file" | "command";
  text: string;
  /** What else it can be found by: its workspace, computer or agent. */
  words: string;
  /** Higher ones come first. */
  rank: number;
  open: () => void;
  sub?: string;
  icon?: () => Node | null;
  sign?: () => Node | null;
  key?: string;
}

const TITLES: [Place["kind"], string][] = [["tab", "Tabs"], ["file", "Files"], ["command", "Commands"]];
const AT_FIRST = { tab: 6, file: 0, command: 4 };
const AT_MOST = { tab: 8, file: 6, command: 5 };

/** The places with all these words, the best of each kind first. */
export function find(query: string, places: readonly Place[]): Place[] {
  const typed = query.toLowerCase().split(/\s+/).filter(Boolean);
  const limits = typed.length > 0 ? AT_MOST : AT_FIRST;
  const fit = (place: Place) => {
    const text = place.text.toLowerCase();
    if (typed.length > 0 && text.startsWith(typed[0])) return 2;
    return typed.length > 0 && typed.every((word) => text.includes(word)) ? 1 : 0;
  };
  const found = places
    .filter((place) => {
      const all = `${place.text} ${place.words}`.toLowerCase();
      return typed.every((word) => all.includes(word));
    })
    .map((place) => ({ place, fit: fit(place) }))
    .sort((a, b) => b.fit - a.fit || b.place.rank - a.place.rank)
    .map(({ place }) => place);
  return TITLES.flatMap(([kind]) => found.filter((place) => place.kind === kind).slice(0, limits[kind]));
}

/** Finds tabs, files and commands by name, on all computers. */
export class GoTo {
  private readonly input = h("input", {
    placeholder: "A tab, a file, a workspace or a command",
    "aria-label": "Go to", autocomplete: "off", spellcheck: "false",
  });
  private readonly results = h("div", { class: "results" });
  private shown: Place[] = [];

  constructor(private readonly popup: Popup, private readonly places: () => Place[]) {
    this.input.addEventListener("input", () => this.draw(true));
  }

  public toggle(): void {
    this.input.value = "";
    this.popup.toggle({ name: "go-to", className: "go-to", content: [h("label", {}, icon("find", 2), this.input), this.results] });
    if (!this.popup.shows("go-to")) return;
    this.draw(true);
    this.input.focus();
  }

  /** Call when there may be more places. */
  public refresh(): void {
    this.popup.update(() => {
      if (this.popup.shows("go-to")) this.draw(false);
    });
  }

  private draw(startsOver: boolean): void {
    const marked = [...this.results.querySelectorAll(".choice")].findIndex((choice) => choice.classList.contains("marked"));
    const markedId = this.shown[marked]?.id;
    const found = find(this.input.value, this.places());
    this.shown = found;
    const choices = found.map((place) => this.popup.choice({
      text: place.text, sub: place.sub, key: place.key, icon: place.icon?.(), sign: place.sign?.(), action: place.open,
    }));
    this.results.replaceChildren(...TITLES.flatMap(([kind, title]) => {
      const part = choices.filter((_, i) => found[i].kind === kind);
      return part.length > 0 ? [h("h6", {}, title), ...part] : [];
    }));
    if (found.length === 0) this.results.append(h("p", {}, "Nothing with that name"));
    this.popup.mark(choices[startsOver ? 0 : Math.max(0, found.findIndex((place) => place.id === markedId))]);
    this.popup.place();
  }
}
