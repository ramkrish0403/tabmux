import agy from "./agents/agy.svg";
import claude from "./agents/claude.svg";
import codex from "./agents/codex.svg";
import pi from "./agents/pi.svg";

/** The agents `tabmuxd` recognises, with their names and logos. */
export const AGENTS: Record<string, { name: string; logo: string } | undefined> = {
  claude: { name: "Claude Code", logo: claude },
  codex: { name: "Codex", logo: codex },
  agy: { name: "Antigravity", logo: agy },
  pi: { name: "Pi", logo: pi },
};

/** The images on tabs. The lists are redrawn all the time and a new image is blank
 * for a moment, so each place keeps its image. */
export class TabIcons {
  private readonly images = new Map<string, Map<string, { img: HTMLImageElement; src: string }>>();
  private readonly broken = new Set<string>();

  constructor(private readonly onBroken: () => void) {}

  /** The image for one place that shows this tab, or null if it cannot be shown. */
  public image(tabId: string, place: string, src: string): HTMLImageElement | null {
    if (this.broken.has(src)) return null;
    const places = this.images.get(tabId) ?? new Map();
    this.images.set(tabId, places);
    let entry = places.get(place);
    if (!entry) {
      const img = document.createElement("img");
      img.className = "tab-icon";
      img.alt = "";
      img.draggable = false;
      entry = { img, src: "" };
      places.set(place, entry);
    }
    if (entry.src !== src) {
      entry.src = src;
      entry.img.src = src;
      entry.img.onerror = () => {
        this.broken.add(src);
        this.onBroken();
      };
    }
    return entry.img;
  }

  public prune(liveIds: Set<string>): void {
    for (const id of this.images.keys()) if (!liveIds.has(id)) this.images.delete(id);
  }
}
