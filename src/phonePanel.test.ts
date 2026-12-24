import { expect, it } from "vitest";
import { devicesText, openRequest } from "./phonePanel";
import type { PhoneState } from "./types";

it("shows the first phone that asks and was not put off", () => {
  const request = (id: string) => ({ id, name: "phone", code: "12 34" });
  const phone: PhoneState = {
    enabled: true, keep_awake: false, awake: false, addresses: [], devices: [],
    requests: [request("a"), request("b")],
  };
  expect(openRequest(phone, new Set())?.id).toBe("a");
  expect(openRequest(phone, new Set(["a"]))?.id).toBe("b");
  expect(openRequest(phone, new Set(["a", "b"]))).toBeNull();
  expect(openRequest(null, new Set())).toBeNull();
});

it("counts what is connected", () => {
  const phone = (devices: PhoneState["devices"]): PhoneState => ({
    enabled: true, keep_awake: false, awake: false, addresses: [], requests: [], devices,
  });
  const device = (connected: boolean, laptop?: boolean) => ({ id: "a", name: "a", connected, laptop });
  expect(devicesText(phone([device(true), device(true, true), device(false)]))).toBe("2 connected");
  expect(devicesText(phone([device(false)]))).toBe("on");
  expect(devicesText({ ...phone([]), enabled: false })).toBe("off");
  expect(devicesText({ ...phone([device(true)]), requests: [{ id: "r", name: "phone", code: "1" }] })).toBe("1 asks");
  expect(devicesText(null)).toBe("off");
});
