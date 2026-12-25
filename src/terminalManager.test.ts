import { afterEach, expect, it, vi } from "vitest";
import { TerminalManager } from "./terminalManager";
import { backend } from "./backend";
import type { TabDto, TabSnapshot, TermSize } from "./types";

const terminal = vi.hoisted(() => ({
  cols: 100, rows: 30, unicode: {},
  buffer: { active: { type: "normal", baseY: 0, viewportY: 0 } },
  loadAddon: vi.fn(), open: vi.fn(), registerLinkProvider: vi.fn(),
  attachCustomKeyEventHandler: vi.fn(), onData: vi.fn(), onBinary: vi.fn(),
  reset: vi.fn(), write: vi.fn(), scrollToBottom: vi.fn(), focus: vi.fn(),
  resize: vi.fn((cols: number, rows: number): void => void Object.assign(terminal, { cols, rows })),
  hasSelection: vi.fn(() => false), getSelection: vi.fn(() => "marked"), clearSelection: vi.fn(),
  input: vi.fn(), onWriteParsed: vi.fn(), scrollToTop: vi.fn(), refresh: vi.fn(),
  modes: { mouseTrackingMode: "any", applicationCursorKeysMode: false },
  parser: { registerCsiHandler: vi.fn(), registerDcsHandler: vi.fn(), registerOscHandler: vi.fn() },
  element: { style: {} as Record<string, string> },
}));

const created = vi.hoisted(() => vi.fn());
vi.mock("@xterm/xterm", () => ({
  Terminal: class { constructor(options: object) { created(options); return terminal; } },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit() { terminal.resize(100, 30); }
    proposeDimensions() { return { cols: 100, rows: 30 }; }
  },
}));
vi.mock("@xterm/addon-web-links", () => ({ WebLinksAddon: class {} }));
vi.mock("@xterm/addon-unicode11", () => ({ Unicode11Addon: class {} }));
const bar = vi.hoisted(() => ({ isOpen: false, open: vi.fn(), close: vi.fn(), focus: vi.fn() }));
vi.mock("./findBar", () => ({ FindBar: class { constructor() { return bar; } } }));
vi.mock("./backend", () => ({
  backend: {
    resolvePreviewPaths: vi.fn(async () => []),
    resizeTab: vi.fn(), writeInput: vi.fn(), useTabHere: vi.fn(async () => {}),
    writeClipboard: vi.fn(async () => {}),
    attachTab: vi.fn(async (): Promise<TabSnapshot> => ({ data: [65], sizes: [] })),
  },
}));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  Object.assign(terminal, { cols: 100, rows: 30 });
  bar.isOpen = false;
});

/** What xterm.js does with everything written so far, in order. */
function parse(): (string | [number, number])[] {
  const done: (string | [number, number])[] = [];
  terminal.resize.mockImplementation((cols, rows) => {
    Object.assign(terminal, { cols, rows });
    done.push([cols, rows]);
  });
  terminal.reset.mockImplementation(() => void done.push("(empty)"));
  for (let call; (call = terminal.write.mock.calls.shift()); ) {
    if (call[0].length > 0) done.push(typeof call[0] === "string" ? call[0] : new TextDecoder().decode(call[0]));
    call[1]?.();
  }
  return done;
}

function classList() {
  const names = new Set<string>();
  return {
    toggle: (name: string, on: boolean) => void (on ? names.add(name) : names.delete(name)),
    remove: (name: string) => names.delete(name),
    contains: (name: string) => names.has(name),
  };
}

function newManager(mayTakeFocus = () => true, onOpenUrl = vi.fn(), onOpenPreview = vi.fn()): TerminalManager {
  vi.stubGlobal("ResizeObserver", class { observe() {} });
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  const createElement = () => ({
    classList: classList(),
    clientWidth: 900, clientHeight: 600,
    append: vi.fn(), addEventListener: vi.fn(), setAttribute: vi.fn(),
    querySelector: () => null,
  });
  vi.stubGlobal("document", { createElement, createElementNS: createElement });
  return new TerminalManager({ appendChild: vi.fn() } as unknown as HTMLElement, {
    getTabContext: () => ({ cwd: "/site", workspaceId: "w", laptopId: null }) as never,
    onOpenPreview, onOpenUrl, mayTakeFocus,
  });
}

it("leaves the keyboard alone while a name is being typed", async () => {
  vi.stubGlobal("requestAnimationFrame", (draw: () => void) => draw());
  let typing = true;
  const manager = newManager(() => !typing);
  await manager.showTab("one");
  expect(terminal.focus).not.toHaveBeenCalled();
  typing = false;
  await manager.showTab("one");
  expect(terminal.focus).toHaveBeenCalledTimes(1);
});

// Agents change what is known about their tab all the time.
it("leaves the keyboard to the search", async () => {
  vi.stubGlobal("requestAnimationFrame", (draw: () => void) => draw());
  const manager = newManager();
  expect(manager.find()).toBe(false);
  await manager.showTab("one");
  terminal.focus.mockClear();
  expect(manager.find()).toBe(true);
  expect(bar.open).toHaveBeenCalledTimes(1);
  bar.isOpen = true;
  bar.close.mockClear();
  await manager.showTab("one");
  manager.focusActive();
  expect(terminal.focus).not.toHaveBeenCalled();
  expect(bar.focus).toHaveBeenCalled();
  expect(bar.close).not.toHaveBeenCalled();
});

it("ends the search with its tab", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const manager = newManager();
  await manager.showTab("one");
  bar.isOpen = true;
  bar.close.mockClear();
  await manager.showTab("two");
  expect(bar.close).toHaveBeenCalledTimes(1);
  manager.hideAll();
  expect(bar.close).toHaveBeenCalledTimes(2);
});

it("draws a terminal again when its tab comes back", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const manager = newManager();
  await manager.showTab("one");
  await manager.showTab("one");
  expect(terminal.refresh).not.toHaveBeenCalled();
  manager.hideAll();
  await manager.showTab("one");
  expect(terminal.refresh).toHaveBeenCalledWith(0, 29);
});

it("opens links that programs mark themselves", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const onOpenUrl = vi.fn();
  await newManager(() => true, onOpenUrl).showTab("one");
  const { linkHandler } = created.mock.calls[0][0];
  linkHandler.activate({}, "https://a.example/page");
  expect(onOpenUrl).toHaveBeenCalledWith("one", "https://a.example/page");
  // The terminal passes on every address, so the handler has to refuse the others.
  for (const address of ["javascript:alert(1)", "data:text/html,x", "tabmux://x", " file:///a.md"]) {
    linkHandler.activate({}, address);
  }
  expect(onOpenUrl).toHaveBeenCalledTimes(1);
  expect(backend.resolvePreviewPaths).not.toHaveBeenCalled();
});

it("opens files that programs mark themselves", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const [onOpenUrl, onOpenPreview] = [vi.fn(), vi.fn()];
  const manager = newManager(() => true, onOpenUrl, onOpenPreview);
  await manager.showTab("one");
  const { linkHandler } = created.mock.calls[0][0];
  const file = { path: "/site/my notes.md" };
  vi.mocked(backend.resolvePreviewPaths).mockResolvedValue([file as never]);
  linkHandler.activate({}, "file://laptop/site/my%20notes.md");
  await vi.waitFor(() => expect(onOpenPreview).toHaveBeenCalled());
  expect(vi.mocked(backend.resolvePreviewPaths).mock.calls[0]).toEqual(["/site", ["/site/my%20notes.md"], null]);
  expect(onOpenPreview.mock.calls[0].slice(1)).toEqual(["one", file]);
  expect(onOpenUrl).not.toHaveBeenCalled();
});

it("sends a line feed for Shift+Enter only", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  await newManager().showTab("one");
  const onKey = terminal.attachCustomKeyEventHandler.mock.calls[0][0];
  const press = (held: object) => {
    const ev = {
      type: "keydown", key: "Enter", code: "Enter", preventDefault: vi.fn(),
      ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...held,
    };
    return { passedOn: onKey(ev), prevented: ev.preventDefault.mock.calls.length > 0 };
  };
  expect(press({ shiftKey: true })).toEqual({ passedOn: false, prevented: true });
  expect(terminal.input).toHaveBeenCalledWith("\n");
  for (const held of [{}, { altKey: true }, { shiftKey: true, ctrlKey: true }]) {
    expect(press(held)).toEqual({ passedOn: true, prevented: false });
  }
  expect(terminal.input).toHaveBeenCalledTimes(1);
});

it.each([
  ["MacIntel", { key: "c", metaKey: true }, true],
  // Option is still held from marking the text.
  ["MacIntel", { key: "ç", metaKey: true, altKey: true }, true],
  ["MacIntel", { key: "ç", altKey: true }, false],
  ["Linux x86_64", { key: "C", ctrlKey: true, shiftKey: true }, true],
])("copies marked text (%s, %o)", async (platform, held, copies) => {
  vi.stubGlobal("navigator", { platform });
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  await newManager().showTab("one");
  const onKey = terminal.attachCustomKeyEventHandler.mock.calls[0][0];
  terminal.hasSelection.mockReturnValueOnce(true);
  onKey({ type: "keydown", code: "KeyC", preventDefault: vi.fn(), ...held });
  expect(vi.mocked(backend.writeClipboard).mock.calls).toEqual(copies ? [["marked"]] : []);
});

it("attaches once across overlapping state updates and scrolls after xterm parses the replay", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const manager = newManager();
  await Promise.all([manager.showTab("one"), manager.showTab("one")]);
  expect(backend.resizeTab).toHaveBeenCalledBefore(vi.mocked(backend.attachTab));
  expect(backend.attachTab).toHaveBeenCalledTimes(1);
  terminal.scrollToBottom.mockClear();
  expect(parse()).toEqual(["A", [100, 30]]);
  expect(terminal.scrollToBottom).toHaveBeenCalled();
  terminal.scrollToBottom.mockClear();
  await manager.showTab("one");
  expect(terminal.scrollToBottom).not.toHaveBeenCalled();
});

it("jumps in the scrollback, and asks full-screen programs to jump themselves", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const manager = newManager();
  await manager.showTab("one");
  manager.jump("one", "top");
  expect(terminal.scrollToTop).toHaveBeenCalledTimes(1);
  expect(backend.writeInput).not.toHaveBeenCalled();
  terminal.buffer.active.type = "alternate";
  manager.jump("one", "bottom");
  terminal.buffer.active.type = "normal";
  expect(backend.writeInput).toHaveBeenCalledWith("one", new TextEncoder().encode("\x1b[1;5F"));
});

const WIDE = { cols: 100, rows: 30 };
const PHONE = { cols: 50, rows: 28 };
const tab = (size: TermSize, on_phone = false): TabDto => ({ id: "one", name: "one", cwd: "/", size, on_phone });

it("replays every part of the history in the size it was printed for", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const data = [..."widephone"].map((c) => c.charCodeAt(0));
  vi.mocked(backend.attachTab).mockResolvedValueOnce({ data, sizes: [{ at: 0, size: WIDE }, { at: 4, size: PHONE }] });
  const manager = newManager();
  manager.setSizes([tab(PHONE, true)]);
  await manager.showTab("one");
  expect(parse()).toEqual([[100, 30], "wide", [50, 28], "phone"]);
});

it.each([
  ["Linux x86_64", { ctrlKey: true, shiftKey: true }],
  ["MacIntel", { metaKey: true }],
])("follows the size of a phone, and takes it back once it is used here (%s)", async (platform, newTab) => {
  vi.stubGlobal("navigator", { platform });
  vi.stubGlobal("requestAnimationFrame", (draw: () => void) => draw());
  const manager = newManager();
  manager.setSizes([tab(WIDE)]);
  await manager.showTab("one");
  parse();
  const onKey = terminal.attachCustomKeyEventHandler.mock.calls[0][0];
  const press = (key: string, held = {}) => onKey({ type: "keydown", key, code: key, preventDefault: vi.fn(), ...held });
  press("a");
  expect(backend.useTabHere).not.toHaveBeenCalled();

  // Between the output for the size before and the output for the new one.
  manager.writeOutput("one", new Uint8Array([66]));
  manager.setSizes([tab(PHONE, true)]);
  manager.writeOutput("one", new Uint8Array([67]));
  expect(parse()).toEqual(["B", [50, 28], "C"]);
  // The window's own size goes to the daemon, which keeps it for later.
  vi.mocked(backend.resizeTab).mockClear();
  await manager.showTab("one");
  expect(terminal.resize).toHaveBeenLastCalledWith(50, 28);

  press("Shift");
  press("T", newTab);
  expect(backend.useTabHere).not.toHaveBeenCalled();
  press("a");
  expect(backend.useTabHere).toHaveBeenCalledWith("one");
  manager.setSizes([tab(WIDE)]);
  expect(parse()).toContainEqual([100, 30]);
});

it("gives a tab in the back its size again before more output when a phone leaves it", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const manager = newManager();
  manager.setSizes([tab(WIDE)]);
  await manager.showTab("one");
  manager.hideAll();
  manager.setSizes([tab(PHONE, true)]);
  parse();
  expect(terminal).toMatchObject(PHONE);
  manager.setSizes([tab(WIDE)]);
  manager.writeOutput("one", new Uint8Array([68]));
  expect(parse()).toEqual([[100, 30], "D"]);
});

const letters = (text: string) => [...text].map((c) => c.charCodeAt(0));
const mayAnswer = () => !terminal.parser.registerCsiHandler.mock.calls[0][1]();

it("starts the terminal of another laptop over whenever a picture comes", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  vi.mocked(backend.attachTab).mockResolvedValueOnce({ data: [], sizes: [] });
  const manager = newManager();
  await manager.showTab("mac/one");
  expect(terminal.reset).not.toHaveBeenCalled();
  manager.drawPicture("mac/one", { data: letters("first"), sizes: [{ at: 0, size: PHONE }] });
  manager.writeOutput("mac/one", new Uint8Array(letters("more")));
  manager.drawPicture("mac/one", { data: letters("second"), sizes: [{ at: 0, size: WIDE }] });
  // Each only after everything before it was drawn.
  expect(parse()).toEqual(["(empty)", [50, 28], "first", "more", "(empty)", [100, 30], "second", [100, 30]]);
});

it("answers programs on another laptop only while they draw for this window", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const manager = newManager();
  const far = (elsewhere: boolean): TabDto => ({ ...tab(WIDE, elsewhere), id: "mac/one", on_laptop: elsewhere });
  manager.setSizes([far(false)]);
  await manager.showTab("mac/one");
  parse();
  expect(mayAnswer()).toBe(true);
  // What is in the picture was answered long ago.
  manager.drawPicture("mac/one", { data: letters("x"), sizes: [{ at: 0, size: WIDE }] });
  expect(mayAnswer()).toBe(false);
  parse();
  expect(mayAnswer()).toBe(true);
  manager.setSizes([far(true)]);
  expect(mayAnswer()).toBe(false);
});

it("leaves the answers to another laptop, but not to a phone", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const manager = newManager();
  await manager.showTab("one");
  manager.setSizes([tab(PHONE, true)]);
  expect(mayAnswer()).toBe(true);
  manager.setSizes([{ ...tab(WIDE, true), on_laptop: true }]);
  expect(mayAnswer()).toBe(false);
});

it("says nothing about another screen that has the same size", async () => {
  vi.stubGlobal("requestAnimationFrame", (draw: () => void) => draw());
  const manager = newManager();
  manager.setSizes([{ ...tab(WIDE, true), on_laptop: true }]);
  await manager.showTab("one");
  parse();
  const { classList: classes } = terminal.open.mock.calls[0][0];
  expect(classes.contains("same-size")).toBe(true);
  manager.setSizes([{ ...tab(PHONE, true), on_laptop: true }]);
  parse();
  expect(classes.contains("same-size")).toBe(false);
});

it("shrinks a terminal that is larger than the window", async () => {
  vi.stubGlobal("requestAnimationFrame", (draw: () => void) => draw());
  const manager = newManager();
  manager.setSizes([{ ...tab({ cols: 200, rows: 40 }, true), on_laptop: true }]);
  await manager.showTab("one");
  parse();
  expect(terminal.element.style).toMatchObject({ transform: "scale(0.5)", width: "200%", height: "200%" });
  manager.setSizes([tab(WIDE)]);
  parse();
  expect(terminal.element.style).toMatchObject({ transform: "", width: "", height: "" });
});
