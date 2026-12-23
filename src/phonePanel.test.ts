import { expect, it } from "vitest";
import { openRequest } from "./phonePanel";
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
