import { h, icon } from "../dom";
import { ImageFrame, showImages } from "../images";
import { renderMarkdown } from "../markdown";
import { PageFrame } from "../pageFrame";
import type { Laptop } from "./laptops";
import type { FileAnswer, SharedFile } from "./link";
import { newId } from "./outbox";

const LOOK_AGAIN_MS = 2_000;
/** After that, an answer got lost. */
const PATIENCE_MS = 8_000;
const MENTION_UPDATE_MS = 2_500;
/** How wide a page is drawn that should look as on a laptop. */
const LAPTOP_WIDTH = 1180;

interface Hooks {
  /** Something about the file has changed that the bar at the top shows. */
  onChanged: () => void;
  /** A link to another file, seen from this one. */
  onLink: (name: string) => void;
}

/** Shows a file of a laptop, over the terminal. It stays up to date while the agent works
 * on it. */
export class FileView {
  public readonly element: HTMLElement;
  /** Below the file. */
  public readonly said = h("button", { type: "button", class: "said" });
  /** Where notes appear. */
  public readonly body: HTMLElement;
  private readonly text = h("div", { class: "text", tabindex: "0" });
  private readonly about = h("div", { class: "over" });
  private readonly fit = h("button", { type: "button", class: "fit" });
  private page: PageFrame | null = null;
  private image: ImageFrame | null = null;
  private laptop: Laptop | null = null;
  /** The workspace it was opened in, until the laptop knows that. */
  private openedIn: string | null = null;
  private asked: { id: string; at: number } | null = null;
  private updatedAt = -MENTION_UPDATE_MS;
  /** What is on the screen, and what is on its way there or there already. */
  private shows = "";
  private wanted = "";
  /** The same for the page, which may be hidden behind its source. */
  private pageWanted = "";
  private isWide = false;
  /** The file that is open, even if nothing is known about it yet. */
  public path: string | null = null;
  public file: SharedFile | null = null;
  public isSource = false;

  constructor(private readonly hooks: Hooks) {
    this.body = h("div", { class: "file-body" }, this.text, this.about, this.fit);
    this.element = h("div", { class: "file", hidden: true }, this.body, this.said);
    this.fit.addEventListener("click", () => {
      if (this.image) {
        this.image.setFull(!this.image.isFull);
        return;
      }
      this.isWide = !this.isWide;
      this.drawFit();
    });
    this.text.addEventListener("click", (ev) => this.clicked(ev));
    window.setInterval(() => this.look(), LOOK_AGAIN_MS);
    new ResizeObserver(() => this.drawFit()).observe(this.body);
  }

  public get isOpen(): boolean {
    return this.path !== null;
  }

  /** The file has just changed. */
  public get isUpdated(): boolean {
    return performance.now() - this.updatedAt < MENTION_UPDATE_MS;
  }

  /** `file` is what the laptop said about it, if it was asked already. */
  public open(laptop: Laptop | null, path: string, file: SharedFile | null, workspaceId: string | null): void {
    this.close();
    this.element.hidden = false;
    this.laptop = laptop;
    this.path = path;
    this.about.replaceChildren(h("i", { class: "busy" }));
    if (file) this.show(file);
    else {
      this.openedIn = workspaceId;
      this.look();
    }
  }

  public close(): void {
    this.element.hidden = true;
    this.path = this.file = this.asked = this.openedIn = null;
    this.page?.close();
    this.image?.close();
    this.page = this.image = null;
    this.shows = this.wanted = this.pageWanted = "";
    this.isSource = this.isWide = false;
    this.updatedAt = -MENTION_UPDATE_MS;
    this.text.replaceChildren();
    this.text.hidden = this.fit.hidden = true;
  }

  /** Asks whether the file has changed. */
  public look(): void {
    if (this.path === null || document.hidden) return;
    if (this.asked && performance.now() - this.asked.at < PATIENCE_MS) return;
    const id = newId();
    const news = this.openedIn && { opened_in: this.openedIn };
    const isSent = this.laptop?.link.send({ type: "file", id, names: [this.path], ...news });
    this.asked = isSent ? { id, at: performance.now() } : null;
    if (isSent) this.openedIn = null;
  }

  /** There is a new connection, so nothing from before will be answered. */
  public connected(laptop: Laptop): void {
    if (laptop !== this.laptop) return;
    this.asked = null;
    if (this.page?.isDoubtful) this.wanted = this.pageWanted = "";
    this.look();
  }

  public answered(laptop: Laptop, answer: FileAnswer): void {
    if (laptop !== this.laptop || answer.id !== this.asked?.id) return;
    this.asked = null;
    if (answer.type === "file") this.show(answer);
    // Programs often replace a file by removing it first.
    else if (!this.file) this.about.replaceChildren(h("p", {}, answer.reason));
  }

  public toggleSource(): void {
    this.isSource = !this.isSource;
    this.draw();
    this.hooks.onChanged();
  }

  private show(file: SharedFile): void {
    const isFirst = !this.file;
    this.file = file;
    this.draw();
    if (isFirst) this.hooks.onChanged();
  }

  private draw(): void {
    const { file } = this;
    if (!file || !this.laptop) return;
    const isImage = file.kind === "image";
    const isPage = file.kind === "html" && !this.isSource;
    const url = `http://${this.laptop.link.host}${file.address}`;
    const wanted = `${file.version} ${this.isSource}`;
    const isUpdate = this.shows !== "" && this.shows !== wanted && this.shows.endsWith(` ${this.isSource}`);
    if (this.wanted === wanted) return;
    this.wanted = wanted;
    // The next look tries again.
    const failed = () => {
      if (this.wanted === wanted) this.wanted = "";
      if (isImage && !this.shows) this.about.replaceChildren(h("p", {}, `${file.name} cannot be shown.`));
    };
    const shown = () => {
      if (this.wanted !== wanted) return;
      this.shows = wanted;
      this.about.replaceChildren();
      this.text.hidden = isPage || isImage;
      if (this.page) this.page.element.hidden = !isPage;
      this.drawFit();
      if (!isUpdate) return;
      this.updatedAt = performance.now();
      this.hooks.onChanged();
      window.setTimeout(() => this.hooks.onChanged(), MENTION_UPDATE_MS + 50);
    };
    if (isImage) {
      if (!this.image) {
        this.image = new ImageFrame("width", () => this.drawFit());
        this.body.prepend(this.image.element);
      }
      this.image.load(url, file.version, shown, failed);
      return;
    }
    if (!isPage) {
      void this.read(url, file.version, wanted, isUpdate).then((isRead) => {
        if (isRead) shown();
        else failed();
      });
      return;
    }
    if (!this.page) {
      this.page = new PageFrame();
      this.body.prepend(this.page.element);
    }
    const pageWanted = url + file.version;
    if (this.pageWanted === pageWanted) return shown();
    this.pageWanted = pageWanted;
    this.page.load(`${url}?v=${file.version}`, shown, () => {
      if (this.pageWanted === pageWanted) this.pageWanted = "";
      failed();
    });
  }

  private async read(url: string, version: number, wanted: string, isUpdate: boolean): Promise<boolean> {
    let content: string;
    try {
      const answer = await fetch(`${url}?raw`, { cache: "no-store" });
      if (!answer.ok) return false;
      content = await answer.text();
    } catch {
      return false;
    }
    if (this.wanted !== wanted) return false;
    let text: HTMLElement;
    if (this.isSource) text = h("pre", { class: "source" }, content);
    else {
      text = prose(content);
      const images = showImages(text, url.slice(0, url.lastIndexOf("/") + 1), version);
      // The text before stays until they are there. Otherwise everything would move.
      if (isUpdate) await images;
      if (this.wanted !== wanted) return false;
    }
    const scrollTop = isUpdate ? this.text.scrollTop : 0;
    this.text.replaceChildren(text);
    this.text.scrollTop = scrollTop;
    return true;
  }

  /** The button that changes how large a page or an image is. */
  private drawFit(): void {
    if (this.image) {
      const { isFull, isLarge } = this.image;
      this.fit.hidden = !isFull && !isLarge;
      this.fit.replaceChildren(icon(isFull ? "shrink" : "grow", 1.8), isFull ? "Fit to screen" : "Actual size");
      return;
    }
    this.fit.hidden = !this.page || this.page.element.hidden;
    this.fit.replaceChildren(icon(this.isWide ? "phone" : "laptop", 1.8), this.isWide ? "Phone width" : "Laptop width");
    if (!this.page) return;
    this.page.element.classList.toggle("wide", this.isWide);
    this.page.element.style.setProperty("--wide", `${LAPTOP_WIDTH}px`);
    this.page.element.style.setProperty("--scale", String(this.body.clientWidth / LAPTOP_WIDTH));
  }

  private clicked(ev: MouseEvent): void {
    const link = (ev.target as Element).closest<HTMLElement>("[data-href]");
    if (!link) return;
    ev.preventDefault();
    const address = link.dataset.href!;
    if (address.startsWith("#")) {
      this.text.querySelector(`[id="${CSS.escape(address.slice(1))}"]`)?.scrollIntoView({ block: "start" });
    } else if (/^https?:\/\//i.test(address)) {
      window.open(address, "_blank", "noopener,noreferrer");
    } else {
      this.hooks.onLink(address);
    }
  }
}

function prose(content: string): HTMLElement {
  const article = h("article", { class: "preview-markdown" });
  // Nothing in a template loads or runs.
  const template = document.createElement("template");
  template.innerHTML = renderMarkdown(content);
  // This page may only load what is on the laptops, so a link has to do for the rest.
  for (const image of template.content.querySelectorAll("img")) {
    const address = image.getAttribute("src") ?? "";
    if (address.startsWith("data:")) continue;
    const text = `[image: ${image.getAttribute("alt") || address}]`;
    image.replaceWith(h("a", { href: address, "data-href": address }, text));
  }
  article.append(template.content);
  return article;
}
