import { afterEach, expect, it, vi } from "vitest";
import { TerminalManager } from "./terminalManager";
import { backend } from "./backend";

const terminal = vi.hoisted(() => ({
  cols: 100, rows: 30, unicode: {},
  buffer: { active: { type: "normal", baseY: 0, viewportY: 0 } },
  loadAddon: vi.fn(), open: vi.fn(), registerLinkProvider: vi.fn(),
  attachCustomKeyEventHandler: vi.fn(), onData: vi.fn(), onBinary: vi.fn(),
  reset: vi.fn(), write: vi.fn(), scrollToBottom: vi.fn(),
}));

vi.mock("@xterm/xterm", () => ({ Terminal: class { constructor() { return terminal; } } }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} } }));
vi.mock("@xterm/addon-web-links", () => ({ WebLinksAddon: class {} }));
vi.mock("@xterm/addon-unicode11", () => ({ Unicode11Addon: class {} }));
vi.mock("./backend", () => ({
  backend: { resizeTab: vi.fn(), attachTab: vi.fn(async () => [65]) },
}));

afterEach(() => vi.unstubAllGlobals());

it("attaches once across overlapping state updates and scrolls after xterm parses the replay", async () => {
  vi.stubGlobal("ResizeObserver", class { observe() {} });
  vi.stubGlobal("requestAnimationFrame", vi.fn());
  vi.stubGlobal("document", {
    createElement: () => ({
      classList: { toggle: vi.fn(), contains: () => true },
      clientWidth: 900, clientHeight: 600,
    }),
  });
  const manager = new TerminalManager({ appendChild: vi.fn() } as unknown as HTMLElement, {
    getTabContext: () => null,
    onOpenPreview: vi.fn(), onOpenUrl: vi.fn(),
  });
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
