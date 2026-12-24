/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// Which theme and background this page shows: the user's own choice, else the company's, else what the database and
// the device had already.
import { applyWallpaperConfig, ClientError, loadWallpaperConfig, saveWallpaperConfig, WALLPAPER_PRESETS } from "@erpforall/client";
import type { ThemeChoiceEnvironment, WallpaperConfig } from "@erpforall/client";

/** What a user leaves to the company, and a company to the database or to its theme. */
export const FOLLOW_COMPANY = "company";
export const FOLLOW_DATABASE = "database";
export const MATCH_THEME = "theme";
/** The background the settings asked for the last time a page of this device applied one. */
export const APPLIED_KEY = "erpforall.appearance.wallpaper.v1";
/** The client's own background, which goes with the default theme. */
const DEFAULT_WALLPAPER = "liquid-teal";

export interface Choice { theme: string; wallpaper: string }
export interface Appearance { user: Choice; company: Choice }

function choice(raw: unknown, who: string): Choice {
  const body = typeof raw === "object" && raw !== null ? raw as Record<string, unknown> : {};
  const theme = body["theme"], wallpaper = body["wallpaper"];
  if (typeof theme !== "string" || typeof wallpaper !== "string") throw new ClientError("server", `Invalid appearance of the ${who}.`);
  return { theme, wallpaper };
}

/** The answer of `res.users.erp_appearance`. Another shape is an error, never "no choice". */
export function parseAppearance(raw: unknown): Appearance {
  if (typeof raw !== "object" || raw === null) throw new ClientError("server", "Invalid appearance response.");
  const body = raw as Record<string, unknown>;
  if (body["wire_major"] !== 1) throw new ClientError("unsupported", "Unsupported appearance response. Reload the page.");
  return { user: choice(body["user"], "user"), company: choice(body["company"], "company") };
}

/** The theme to show, or null for the theme of the database. */
export function effectiveTheme({ user, company }: Appearance): string | null {
  if (user.theme !== "") return user.theme;
  return company.theme === FOLLOW_DATABASE ? null : company.theme;
}

/** The background to show with theme `theme`. */
export function effectiveWallpaper({ user, company }: Appearance, theme: string): string {
  if (user.wallpaper !== FOLLOW_COMPANY) return user.wallpaper;
  if (company.wallpaper !== MATCH_THEME) return company.wallpaper;
  return theme === "default" ? DEFAULT_WALLPAPER : "none";
}

/** Show background `wanted` when the settings ask for another one than the last time. Between two changes the
 *  background picked on this device (home screen, Settings) stays. A device that never applied one keeps its own while
 *  the settings ask for the client's default. */
export function followWallpaper(wanted: string, storage: Pick<Storage, "getItem" | "setItem">): void {
  if (!WALLPAPER_PRESETS.some(preset => preset.id === wanted)) throw new ClientError("server", `Unknown background '${wanted}'.`);
  const applied = storage.getItem(APPLIED_KEY);
  if (applied === wanted) return;
  if (applied !== null || wanted !== DEFAULT_WALLPAPER) {
    const next: WallpaperConfig = { ...loadWallpaperConfig(), mode: wanted === "none" ? "none" : "preset", presetId: wanted };
    saveWallpaperConfig(next);
    applyWallpaperConfig(next);
  }
  storage.setItem(APPLIED_KEY, wanted);
}

/** Read the choices, show the background and answer the theme. A background that cannot be shown is reported and does
 *  not take the theme with it. */
export async function chooseAppearance(
  { rpc, context, catalog }: ThemeChoiceEnvironment, storage: Pick<Storage, "getItem" | "setItem">,
): Promise<string | null> {
  const appearance = parseAppearance(await rpc.call("res.users", "erp_appearance", { context }));
  const theme = effectiveTheme(appearance);
  const shown = theme !== null && catalog.themes.some(entry => entry.id === theme && entry.state !== "available") ? theme : catalog.active_theme;
  try { followWallpaper(effectiveWallpaper(appearance, shown), storage); }
  catch (error) { console.warn("The background stays as it is:", error instanceof Error ? error.message : error); }
  return theme;
}
