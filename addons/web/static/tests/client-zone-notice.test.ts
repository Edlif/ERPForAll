/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { NotificationService } from "../src/client/notifications.js";
import { setClientLanguage } from "../src/client/translate.js";
import { showZoneNotice } from "../src/client/zone-notice.js";

let host: HTMLElement;
const reported: unknown[] = [];
const device = (timeZone: string): void => {
  vi.spyOn(Intl.DateTimeFormat.prototype, "resolvedOptions").mockReturnValue({ timeZone } as Intl.ResolvedDateTimeFormatOptions);
};
/** The notices a fresh page load shows to user 2 in `zone`. */
const load = (zone: string, use?: (device: string) => Promise<void>): HTMLElement[] => {
  host.replaceChildren();
  showZoneNotice(new NotificationService(host, error => reported.push(error)), 2, zone, use);
  return [...host.querySelectorAll<HTMLElement>(".client-notification")];
};
const message = (notice: HTMLElement): string => notice.querySelector(".client-notification-message")!.textContent!;
const actions = (notice: HTMLElement): HTMLButtonElement[] => [...notice.querySelectorAll<HTMLButtonElement>(".client-notification-actions button")];
const use = async (): Promise<void> => {};
/** Fake timers replace `Intl` as well unless they are named, and with it the device zone set above. */
const fakeClock = (): void => { vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout"] }); };

beforeEach(() => { reported.length = 0; host = document.createElement("div"); document.body.append(host); });
afterEach(() => { vi.restoreAllMocks(); vi.useRealTimers(); localStorage.clear(); setClientLanguage("en_US"); document.body.replaceChildren(); });

test("a session zone with another UTC offset than the device is named in a warning that stays", () => {
  fakeClock();
  device("Asia/Jakarta");
  const [notice] = load("UTC", use);
  expect(message(notice!)).toBe("Times are shown in UTC, but this device is set to Asia/Jakarta.");
  expect(notice!.dataset["level"]).toBe("warning");
  expect(actions(notice!).map(action => action.textContent)).toEqual(["Use Asia/Jakarta", "Keep UTC"]);
  vi.advanceTimersByTime(60_000);
  expect(notice!.isConnected).toBe(true);
});

test("zones with the same UTC offset now need no notice, whatever their names and their offset in another season", () => {
  fakeClock();
  device("Asia/Bangkok");
  expect(load("Asia/Jakarta", use)).toEqual([]);
  device("Europe/London");
  vi.setSystemTime(new Date("2026-01-15T12:00:00Z"));
  expect(load("UTC", use)).toEqual([]);
  vi.setSystemTime(new Date("2026-07-15T12:00:00Z"));
  expect(load("UTC", use)).toHaveLength(1);
});

test("a zone this browser does not know, of the device or of the session, gets no notice", () => {
  device("Etc/Unknown");
  expect(load("Asia/Jakarta", use)).toEqual([]);
  device("Asia/Jakarta");
  expect(load("Etc/Unknown", use)).toEqual([]);
});

test("Keep is remembered for this pair of zones only", async () => {
  device("Asia/Jakarta");
  const [notice] = load("UTC", use);
  actions(notice!)[1]!.click();
  await vi.waitFor(() => expect(notice!.isConnected).toBe(false));
  expect(load("UTC", use)).toEqual([]);
  expect(load("Asia/Tokyo", use)).toHaveLength(1);
  device("Asia/Tokyo");
  expect(load("UTC", use)).toHaveLength(1);
});

test("closing the notice only hides it until the next page load", () => {
  device("Asia/Jakarta");
  const [notice] = load("UTC", use);
  notice!.querySelector<HTMLButtonElement>(".client-notification-close")!.click();
  expect(notice!.isConnected).toBe(false);
  expect(load("UTC", use)).toHaveLength(1);
});

test("Use passes the device zone on, and a refusal is reported while the notice stays", async () => {
  device("Asia/Jakarta");
  const asked: string[] = [];
  const refusal = new Error("Wrong value for res.users.tz: 'Asia/Jakarta'");
  const [notice] = load("UTC", async zone => { asked.push(zone); throw refusal; });
  actions(notice!)[0]!.click();
  await vi.waitFor(() => expect(reported).toEqual([refusal]));
  expect(asked).toEqual(["Asia/Jakarta"]);
  expect(notice!.isConnected).toBe(true);
});

test("a browser without storage still shows and closes the notice", async () => {
  device("Asia/Jakarta");
  const warned = vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(window, "localStorage", "get").mockImplementation(() => { throw new Error("denied"); });
  const [notice] = load("UTC", use);
  actions(notice!)[1]!.click();
  await vi.waitFor(() => expect(notice!.isConnected).toBe(false));
  expect(warned).toHaveBeenCalledTimes(2);
  expect(reported).toEqual([]);
});

test("the notice follows the user's language", () => {
  device("Asia/Jakarta");
  setClientLanguage("id_ID");
  const [notice] = load("UTC", use);
  expect(message(notice!)).toBe("Waktu ditampilkan dalam zona UTC, sedangkan perangkat ini memakai zona Asia/Jakarta.");
  expect(actions(notice!).map(action => action.textContent)).toEqual(["Pakai Asia/Jakarta", "Tetap pakai UTC"]);
});
