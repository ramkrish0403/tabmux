/** The part of an address that only tells one version of a file from another. */
const version = (n: number) => `?v=${n}`;
/** A text that has changed waits this long for its images before it is shown. */
const PATIENCE_MS = 3_000;

/** Where an image is that a text names. `folder` is the address of the text's folder, and
 * nothing outside of it can be loaded. */
export function imageAddress(name: string, folder: string, of: number): string | null {
  if (!name) return null;
  let url: URL;
  try {
    url = new URL(name, folder);
  } catch {
    return null;
  }
  url.hash = "";
  url.search = version(of);
  return url.href.startsWith(folder) ? url.href : null;
}

/** Puts images into a text that `renderMarkdown` made. Each one takes the place of its
 * name once it has arrived. Returns when that is done, or takes too long. */
export function showImages(text: ParentNode, folder: string, of: number): Promise<unknown> {
  const names = [...text.querySelectorAll<HTMLElement>(".md-img-fallback[data-href]")];
  const images = names.map((name) => {
    const address = imageAddress(name.dataset.href!, folder, of);
    if (!address) return null;
    const image = new Image();
    image.alt = name.textContent!.replace(/^\[image: |\]$/g, "");
    return new Promise<void>((done) => {
      image.addEventListener("load", () => {
        name.replaceWith(image);
        done();
      });
      image.addEventListener("error", () => done());
      image.src = address;
    });
  });
  const isLate = new Promise((done) => window.setTimeout(done, PATIENCE_MS));
  return Promise.race([Promise.all(images), isLate]);
}

/** Shows an image file. A new version takes the place of the one on the screen once it has
 * arrived, and is as large and at the same place as that one. */
export class ImageFrame {
  public readonly element = document.createElement("div");
  private shown: HTMLImageElement | null = null;
  private next: HTMLImageElement | null = null;
  private readonly observer: ResizeObserver;

  /** An image fits if all of it can be seen, or just its width. `onChanged` runs when
   * what this tells about it may have changed. */
  constructor(private readonly fits: "all" | "width", private readonly onChanged: () => void) {
    this.element.className = `image-frame fits-${fits}`;
    this.observer = new ResizeObserver(() => onChanged());
    this.observer.observe(this.element);
    this.element.addEventListener("click", (ev) => {
      if (ev.target === this.shown && (this.isFull || this.isLarge)) this.setFull(!this.isFull, ev);
    });
  }

  public get isEmpty(): boolean {
    return this.shown === null;
  }

  /** In pixels, once it is there. */
  public get size(): { width: number; height: number } | null {
    return this.shown && { width: this.shown.naturalWidth, height: this.shown.naturalHeight };
  }

  /** It has to be made smaller to fit. */
  public get isLarge(): boolean {
    const { size, element } = this;
    if (!size) return false;
    return size.width > element.clientWidth || (this.fits === "all" && size.height > element.clientHeight);
  }

  /** It is shown in its actual size. */
  public get isFull(): boolean {
    return this.element.classList.contains("full");
  }

  /** What was pressed stays where it is, or else the middle. */
  public setFull(on: boolean, at?: { clientX: number; clientY: number }): void {
    const before = this.shown?.getBoundingClientRect();
    this.element.classList.toggle("full", on);
    if (on && this.shown && before) {
      const room = this.element.getBoundingClientRect();
      const x = at?.clientX ?? room.x + room.width / 2;
      const y = at?.clientY ?? room.y + room.height / 2;
      const now = this.shown.getBoundingClientRect();
      this.element.scrollLeft += now.x + ((x - before.x) / before.width) * now.width - x;
      this.element.scrollTop += now.y + ((y - before.y) / before.height) * now.height - y;
    }
    this.onChanged();
  }

  /** `shown` runs once it is on the screen, `failed` if it did not arrive or is no image.
   * Then the one before stays. */
  public load(url: string, of: number, shown: () => void, failed: () => void): void {
    const image = new Image();
    image.draggable = false;
    this.next = image;
    image.addEventListener("load", () => {
      if (this.next !== image) return;
      this.next = null;
      if (this.shown) this.shown.replaceWith(image);
      else this.element.append(image);
      this.shown = image;
      this.onChanged();
      shown();
    });
    image.addEventListener("error", () => {
      if (this.next !== image) return;
      this.next = null;
      failed();
    });
    image.src = url + version(of);
  }

  /** Forgets the image. */
  public close(): void {
    this.next = null;
    this.observer.disconnect();
    this.element.remove();
  }
}
