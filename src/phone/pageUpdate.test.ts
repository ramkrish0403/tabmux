import { beforeEach, describe, expect, it, vi } from "vitest";
import { PageUpdate, isOutdated } from "./pageUpdate";

const page = (script: string, style = "a") =>
  `<link rel="icon" href="/app-icon.png" /><script type="module" crossorigin src="/assets/index-${script}.js"></script>` +
  `<link rel="stylesheet" crossorigin href="/assets/index-${style}.css">`;
const LOADED = ["/assets/index-1.js", "/assets/index-a.css"];

describe("isOutdated", () => {
  it("notices another script or other styles", () => {
    expect(isOutdated(page("1"), LOADED)).toBe(false);
    expect(isOutdated(page("2"), LOADED)).toBe(true);
    expect(isOutdated(page("1", "b"), LOADED)).toBe(true);
  });

  it("does not take something else for a new page", () => {
    // A build without the page, and one for development.
    for (const other of ["", "The page is missing.", '<script type="module" src="/main.ts"></script>']) {
      expect(isOutdated(other, LOADED)).toBe(false);
    }
  });
});

describe("PageUpdate", () => {
  let isBusy: boolean;
  let saved: Map<string, string>;
  let answer: () => Promise<string | null>;
  const reload = vi.fn();
  const create = (loaded = LOADED) => new PageUpdate({
    loaded,
    fetchPage: () => answer(),
    isBusy: () => isBusy,
    reload,
    storage: { getItem: (key) => saved.get(key) ?? null, setItem: (key, value) => void saved.set(key, value) },
  });

  beforeEach(() => {
    isBusy = false;
    saved = new Map();
    answer = async () => page("2");
    reload.mockClear();
  });

  it("loads a new page", async () => {
    await create().look();
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("leaves the newest one alone, and asks no further", async () => {
    const fetchPage = vi.fn(async () => page("1"));
    answer = fetchPage;
    const update = create();
    await update.look();
    await update.tick();
    expect(reload).not.toHaveBeenCalled();
    expect(fetchPage).toHaveBeenCalledTimes(1);
  });

  it("waits until the user is done", async () => {
    isBusy = true;
    const update = create();
    await update.look();
    await update.tick();
    expect(reload).not.toHaveBeenCalled();
    isBusy = false;
    await update.tick();
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("does not leave the page while the laptop is away", async () => {
    isBusy = true;
    const update = create();
    await update.look();
    isBusy = false;
    answer = async () => null;
    await update.tick();
    expect(reload).not.toHaveBeenCalled();
    answer = async () => page("2");
    await update.tick();
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("notices when the user starts something while it asks", async () => {
    answer = async () => {
      isBusy = true;
      return page("2");
    };
    await create().look();
    expect(reload).not.toHaveBeenCalled();
  });

  it("does not load again and again if the browser keeps the old one", async () => {
    await create().look();
    const again = create();
    await again.look();
    await again.tick();
    expect(reload).toHaveBeenCalledTimes(1);
    // The next version is worth another try.
    answer = async () => page("3");
    await again.look();
    expect(reload).toHaveBeenCalledTimes(2);
  });

  it("asks once at a time", async () => {
    isBusy = true;
    const update = create();
    await update.look();
    isBusy = false;
    await Promise.all([update.tick(), update.tick(), update.look()]);
    expect(reload).toHaveBeenCalledTimes(1);
  });
});
