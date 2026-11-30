/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { describe, expect, it } from "vitest";
import { civil, dateAt, monday, slots, utc } from "../src/time.js";
describe("meeting time and shared availability", () => {
  it("handles local Mondays and rejects a skipped civil time", () => {
    expect(monday("2027-01-03")).toBe("2026-12-28");
    expect(civil(dateAt("2026-11-30", 540, "Asia/Jakarta"), "Asia/Jakarta")).toBe("2026-11-30T09:00:00");
    expect(() => dateAt("2026-03-08", 150, "America/New_York")).toThrow();
  });
  it("excludes conflicting intervals and offers an immediately adjacent slot", () => {
    const busy = [{ start: "2026-12-01 02:00:00", end: "2026-12-01 02:30:00" }];
    const free = slots("2026-12-01", "Asia/Jakarta", busy, 30, new Date("2026-11-30T00:00:00Z"));
    expect(utc(free[0]!)).toBe("2026-12-01 02:30:00");
  });
});
