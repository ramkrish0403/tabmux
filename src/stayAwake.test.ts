import { expect, it } from "vitest";
import { awakeText, computersAwake } from "./stayAwake";
import type { LaptopDto, StateSnapshot, StaysAwake } from "./types";

it("says what happens with the lid closed", () => {
  const mac = (when: StaysAwake["when"]) => awakeText({ when, ignores_lid: false });
  const linux = (when: StaysAwake["when"]) => awakeText({ when, ignores_lid: true });
  for (const when of ["working", "always"] as const) expect(mac(when)).toMatch(/a Mac always sleeps when it is closed/i);
  expect(linux("working")).toContain("even with the lid closed");
  expect(linux("always")).toContain("With the lid closed, it stays awake only while agents work");
  expect(mac("off")).toBe(linux("off"));
  for (const when of ["working", "always"] as const) expect(awakeText({ when, ignores_lid: true }, true)).not.toContain("lid");
});

it("lists the computers that can be asked", () => {
  const awake: StaysAwake = { when: "off", ignores_lid: true };
  const laptop = (name: string, more: Partial<LaptopDto> = {}): LaptopDto =>
    ({ id: name, name, status: "open", workspaces: [], stays_awake: awake, ...more });
  const state: StateSnapshot = {
    computer: "desk", workspaces: [],
    phone: { enabled: true, stays_awake: awake, awake: false, addresses: [], devices: [], requests: [] },
    laptops: [laptop("mac"), laptop("old", { stays_awake: null }), laptop("asleep", { status: "asleep" })],
  };
  const names = (s: StateSnapshot) => computersAwake(s).map(({ id, name }) => [id, name]);
  expect(names(state)).toEqual([[null, "desk"], ["mac", "mac"]]);
  // A daemon from before this setting.
  expect(names({ ...state, phone: { ...state.phone!, stays_awake: null } })).toEqual([["mac", "mac"]]);
  expect(names({ workspaces: [] })).toEqual([]);
});
