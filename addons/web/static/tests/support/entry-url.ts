/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
/** The whole route of the page on screen, as its history entry keeps it (`routeUrl` in `route.ts`). The address bar
 *  shows a short address (`addressUrl`), so a test that asks which page, search or view state is open reads the entry.
 *  An entry the application did not write (a test's own `history.replaceState`) is its address. */
export function entryUrl(): URL {
  const state: unknown = history.state;
  const route = typeof state === "object" && state !== null ? (state as Record<string, unknown>)["route"] : undefined;
  return new URL(typeof route === "string" ? route : location.pathname + location.search, location.origin);
}
