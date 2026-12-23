import { expect, it } from "vitest";
import { openRequest, phoneStatus } from "./phonePanel";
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

it("shows a connected phone, but not a connected laptop", () => {
  const phone = (devices: PhoneState["devices"]): PhoneState => ({
    enabled: true, keep_awake: false, awake: false, addresses: [], requests: [], devices,
  });
  const device = (connected: boolean, laptop?: boolean) => ({ id: "a", name: "a", connected, laptop });
  expect(phoneStatus(phone([device(true)]))).toBe("connected");
  expect(phoneStatus(phone([device(true, true), device(false)]))).toBe("on");
  expect(phoneStatus({ ...phone([]), enabled: false })).toBe("off");
  expect(phoneStatus(null)).toBe("off");
});
