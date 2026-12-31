/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { IANAZone } from "luxon";
import type { NotificationService } from "./notifications.js";
import { registerTranslations, t } from "./translate.js";

registerTranslations("id", {
  "Times are shown in {zone}, but this device is set to {device}.": "Waktu ditampilkan dalam zona {zone}, sedangkan perangkat ini memakai zona {device}.",
  "Ask an administrator to change your time zone.": "Minta administrator untuk mengubah zona waktu Anda.",
  "Use {device}": "Pakai {device}",
  "Keep {zone}": "Tetap pakai {zone}",
});

/**
 * Warn when the session's time `zone` and the device's have different UTC offsets now. The device zone is only offered,
 * never applied: reports and the assistant read the stored zone, and screen and paper must agree. `use` stores the device
 * zone on the user; without it (the user may not write the own record) the notice names who can.
 */
export function showZoneNotice(notifications: NotificationService, userId: number, zone: string, use?: (device: string) => Promise<void>): void {
  const device = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const now = Date.now(), offset = IANAZone.create(device).offset(now), session = IANAZone.create(zone).offset(now);
  // NaN: this browser does not know the zone of the device or of the session, so there is nothing to compare or offer.
  if (Number.isNaN(offset) || Number.isNaN(session) || offset === session) return;
  const key = `erp.zone-notice.kept.${userId}`, pair = `${zone} ${device}`;
  try { if (window.localStorage.getItem(key) === pair) return; }
  catch (error) { console.warn("Could not read the time zone choice.", error); }
  const message = t("Times are shown in {zone}, but this device is set to {device}.", { zone, device });
  const close = notifications.add(use ? message : `${message} ${t("Ask an administrator to change your time zone.")}`, {
    level: "warning", sticky: true,
    actions: [
      ...(use ? [{ label: t("Use {device}", { device }), run: () => use(device) }] : []),
      { label: t("Keep {zone}", { zone }), run: () => {
        try { window.localStorage.setItem(key, pair); }
        catch (error) { console.warn("Could not save the time zone choice.", error); }
        close();
      } },
    ],
  });
}
