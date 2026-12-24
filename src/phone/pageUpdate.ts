interface Hooks {
  /** The scripts and styles that this page runs with. */
  loaded: string[];
  /** The page as the laptop has it now. Null without an answer. */
  fetchPage: () => Promise<string | null>;
  /** Loading the page again would disturb the user. */
  isBusy: () => boolean;
  reload: () => void;
  storage: Pick<Storage, "getItem" | "setItem">;
}

const TRIED_KEY = "page-tried";

/** Scripts and styles have another name in each version. */
function assetsOf(html: string): string[] {
  return [...html.matchAll(/\b(?:src|href)="(\/assets\/[^"]+)"/g)].map((match) => match[1]!);
}

export function isOutdated(html: string, loaded: string[]): boolean {
  return assetsOf(html).some((asset) => !loaded.includes(asset));
}

/** Loads the page again when the laptop has another version of it. On the home screen it
 * stays open for days, and has no button for that. */
export class PageUpdate {
  /** There may be another version. */
  private isDue = false;
  private isAsking = false;

  constructor(private readonly hooks: Hooks) {}

  /** The laptop may have been updated: it did not answer for a while. */
  public async look(): Promise<void> {
    this.isDue = true;
    await this.ask();
  }

  /** Runs every second, because the user may be done now. */
  public async tick(): Promise<void> {
    if (!this.hooks.isBusy()) await this.ask();
  }

  private async ask(): Promise<void> {
    if (!this.isDue || this.isAsking) return;
    this.isAsking = true;
    // Always asked right before, or the browser could end up with an error instead of a page.
    const html = await this.hooks.fetchPage();
    this.isAsking = false;
    if (html === null) return;
    const { loaded, storage } = this.hooks;
    const wanted = assetsOf(html).join(" ");
    if (!isOutdated(html, loaded) || storage.getItem(TRIED_KEY) === wanted) {
      this.isDue = false;
      return;
    }
    if (this.hooks.isBusy()) return;
    this.isDue = false;
    storage.setItem(TRIED_KEY, wanted);
    this.hooks.reload();
  }
}
