import { afterEach, expect, it, vi } from "vitest";
import { TerminalManager } from "./terminalManager";
import { backend } from "./backend";

const terminal = vi.hoisted(() => ({
  cols: 100, rows: 30, unicode: {},
  buffer: { active: { type: "normal", baseY: 0, viewportY: 0 } },
  loadAddon: vi.fn(), open: vi.fn(), registerLinkProvider: vi.fn(),
  attachCustomKeyEventHandler: vi.fn(), onData: vi.fn(), onBinary: vi.fn(),
  reset: vi.fn(), write: vi.fn(), scrollToBottom: vi.fn(), focus: vi.fn(),
  input: vi.fn(), onWriteParsed: vi.fn(), scrollToTop: vi.fn(),
  modes: { mouseTrackingMode: "any", applicationCursorKeysMode: false },
}));

const created = vi.hoisted(() => vi.fn());
vi.mock("@xterm/xterm", () => ({
  Terminal: class { constructor(options: object) { created(options); return terminal; } },
}));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} } }));
vi.mock("@xterm/addon-web-links", () => ({ WebLinksAddon: class {} }));
vi.mock("@xterm/addon-unicode11", () => ({ Unicode11Addon: class {} }));
vi.mock("./backend", () => ({
  backend: { resizeTab: vi.fn(), attachTab: vi.fn(async () => [65]), writeInput: vi.fn() },
}));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

function newManager(mayTakeFocus = () => true, onOpenUrl = vi.fn()): TerminalManager {
  vi.stubGlobal("ResizeObserver", class { observe() {} });
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  vi.stubGlobal("document", {
    createElement: () => ({
      classList: { toggle: vi.fn(), contains: () => true },
      clientWidth: 900, clientHeight: 600,
      append: vi.fn(), addEventListener: vi.fn(), setAttribute: vi.fn(),
      querySelector: () => null,
    }),
  });
  return new TerminalManager({ appendChild: vi.fn() } as unknown as HTMLElement, {
    getTabContext: () => null,
    onOpenPreview: vi.fn(), onOpenUrl, mayTakeFocus,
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

it("opens links that programs mark themselves", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const onOpenUrl = vi.fn();
  await newManager(() => true, onOpenUrl).showTab("one");
  const { linkHandler } = created.mock.calls[0][0];
  linkHandler.activate({}, "https://a.example/page");
  expect(onOpenUrl).toHaveBeenCalledWith("one", "https://a.example/page");
  // Other addresses, such as javascript:, stay plain text.
  expect(linkHandler.allowNonHttpProtocols ?? false).toBe(false);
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

it("attaches once across overlapping state updates and scrolls after xterm parses the replay", async () => {
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  const manager = newManager();
  await Promise.all([manager.showTab("one"), manager.showTab("one")]);
  expect(backend.resizeTab).toHaveBeenCalledBefore(vi.mocked(backend.attachTab));
  expect(backend.attachTab).toHaveBeenCalledTimes(1);
  expect(terminal.write).toHaveBeenCalledTimes(1);
  terminal.scrollToBottom.mockClear();
  const onParsed = terminal.write.mock.calls[0][1];
  onParsed();
  expect(terminal.scrollToBottom).toHaveBeenCalledTimes(1);
  await manager.showTab("one");
  expect(terminal.scrollToBottom).toHaveBeenCalledTimes(1);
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
