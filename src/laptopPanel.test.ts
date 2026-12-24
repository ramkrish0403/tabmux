import { expect, it } from "vitest";
import { connecting } from "./laptopPanel";
import type { LaptopDto } from "./types";

it("tells how far connecting a laptop has come", () => {
  const laptop = (status: LaptopDto["status"], code?: string): LaptopDto => ({ id: "m", name: "mac", status, code, workspaces: [] });
  expect(connecting(laptop("found"), "mac", false)?.text).toBe("Asking mac…");
  expect(connecting(laptop("asking"), "mac", true)?.text).toBe("Asking mac…");
  expect(connecting(laptop("asking", "80 71"), "mac", true)?.code).toBe("80 71");
  expect(connecting(laptop("found"), "mac", true)).toEqual({ text: "mac did not allow it.", over: true });
  expect(connecting(null, "mac", true)?.over).toBe(true);
  expect(connecting(laptop("open"), "mac", true)).toBeNull();
});

it("says where to answer on a server", () => {
  const server: LaptopDto = { id: "s", name: "box", status: "asking", code: "80 71", workspaces: [], server: true };
  expect(connecting(server, "box", true)?.text).toContain("type y");
  expect(connecting(server, "box", true)?.command).toBe("tabmux server allow");
  expect(connecting({ ...server, server: false }, "box", true)?.text).toContain("choose Allow");
  expect(connecting({ ...server, server: false }, "box", true)?.command).toBeUndefined();
});
