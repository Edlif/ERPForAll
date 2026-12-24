/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { RpcClient, ThemeCatalog, WidgetEnvironment } from "@erpforall/client";
import { loadWallpaperConfig, saveWallpaperConfig } from "@erpforall/client";
import { APPLIED_KEY, chooseAppearance, effectiveTheme, effectiveWallpaper, parseAppearance, type Appearance } from "../src/appearance.js";
import { installedThemes, themeChoiceWidget } from "../src/theme-choice.js";

const theme = (id: string, state: "active" | "installed" | "available") => ({
  id, addon: "x", name: id.toUpperCase(), description: "", stylesheet: null, shell: "topbar", preview_colors: ["#000000", "#000000", "#000000"], state, builtin: id === "default",
});
const catalog = { wire_major: 1, registry_version: "r", active_theme: "default", revision: "1", can_manage: false,
  themes: [theme("default", "active"), theme("gold", "installed"), theme("blue", "available")] } as unknown as ThemeCatalog;
const appearance = (user: [string, string], company: [string, string]): Appearance =>
  ({ user: { theme: user[0], wallpaper: user[1] }, company: { theme: company[0], wallpaper: company[1] } });
const answer = (value: Appearance) => ({ rpc: { call: vi.fn(async () => ({ wire_major: 1, ...value })) } as unknown as RpcClient, context: { allowed_company_ids: [2, 1] }, catalog });

beforeEach(() => { window.localStorage.clear(); });
afterEach(() => { for (const name of ["data-wallpaper", "data-wallpaper-tone", "data-glass-intensity", "style"]) document.documentElement.removeAttribute(name); });

test("the user's theme wins over the company's, and the company's over the database's", () => {
  expect(effectiveTheme(appearance(["", "company"], ["database", "theme"]))).toBeNull();
  expect(effectiveTheme(appearance(["", "company"], ["gold", "theme"]))).toBe("gold");
  expect(effectiveTheme(appearance(["default", "company"], ["gold", "theme"]))).toBe("default");
});

test("the background follows the user, the company, then the theme", () => {
  expect(effectiveWallpaper(appearance(["", "midnight-aurora"], ["gold", "none"]), "gold")).toBe("midnight-aurora");
  expect(effectiveWallpaper(appearance(["", "company"], ["gold", "tahoe-ribbon"]), "gold")).toBe("tahoe-ribbon");
  expect(effectiveWallpaper(appearance(["", "company"], ["gold", "theme"]), "gold")).toBe("none");
  expect(effectiveWallpaper(appearance(["", "company"], ["database", "theme"]), "default")).toBe("liquid-teal");
});

test("the choice is read for the page's companies and its background is shown and kept on the device", async () => {
  const environment = answer(appearance(["", "company"], ["gold", "tahoe-ribbon"]));
  expect(await chooseAppearance(environment, window.localStorage)).toBe("gold");
  expect(environment.rpc.call).toHaveBeenCalledWith("res.users", "erp_appearance", { context: { allowed_company_ids: [2, 1] } });
  expect(document.documentElement.dataset["wallpaper"]).toBe("tahoe-ribbon");
  expect(loadWallpaperConfig()).toMatchObject({ mode: "preset", presetId: "tahoe-ribbon" });
});

test("a background picked on the device stays until the settings ask for another one", async () => {
  const environment = answer(appearance(["", "company"], ["gold", "tahoe-ribbon"]));
  await chooseAppearance(environment, window.localStorage);
  saveWallpaperConfig({ ...loadWallpaperConfig(), presetId: "alpine-horizon" });
  await chooseAppearance(environment, window.localStorage);
  expect(loadWallpaperConfig().presetId).toBe("alpine-horizon");
  await chooseAppearance(answer(appearance(["", "none"], ["gold", "tahoe-ribbon"])), window.localStorage);
  expect(loadWallpaperConfig()).toMatchObject({ mode: "none", presetId: "none" });
  expect(document.documentElement.hasAttribute("data-wallpaper")).toBe(false);
});

test("installing the addon changes nothing on a device that picked its own background", async () => {
  saveWallpaperConfig({ ...loadWallpaperConfig(), presetId: "midnight-aurora" });
  expect(await chooseAppearance(answer(appearance(["", "company"], ["database", "theme"])), window.localStorage)).toBeNull();
  expect(loadWallpaperConfig().presetId).toBe("midnight-aurora");
  expect(window.localStorage.getItem(APPLIED_KEY)).toBe("liquid-teal");
});

test("an unknown background is reported and does not take the theme with it", async () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  expect(await chooseAppearance(answer(appearance(["gold", "beach"], ["database", "theme"])), window.localStorage)).toBe("gold");
  expect(warn).toHaveBeenCalledWith("The background stays as it is:", "Unknown background 'beach'.");
  warn.mockRestore();
});

test("an answer of another shape is an error, never no choice", () => {
  expect(() => parseAppearance(null)).toThrow("Invalid appearance response.");
  expect(() => parseAppearance({ wire_major: 2 })).toThrow("Unsupported appearance response.");
  expect(() => parseAppearance({ wire_major: 1, user: { theme: "", wallpaper: "company" }, company: {} })).toThrow("Invalid appearance of the company.");
});

function widget(value: unknown, themes: Promise<unknown>) {
  const change = vi.fn(), report = vi.fn();
  const field = { name: "appearance_theme", kind: "char", label: "Appearance", readonly: false, required: false };
  const handle = themeChoiceWidget({ field, value, change, report, context: {}, rpc: { call: async () => themes } } as unknown as WidgetEnvironment);
  document.body.replaceChildren(handle.node);
  return { change, report, handle };
}

test("My Preferences offers the company theme and the installed themes, and stores nothing for the company theme", async () => {
  expect(installedThemes(catalog)).toEqual([["default", "DEFAULT"], ["gold", "GOLD"]]);
  const { change, report } = widget("gold", Promise.resolve(catalog));
  await vi.waitFor(() => expect(document.querySelectorAll("option")).toHaveLength(3));
  const select = document.querySelector("select")!;
  expect([...select.options].map(option => [option.value, option.textContent])).toEqual([["company", "Company theme"], ["default", "DEFAULT"], ["gold", "GOLD"]]);
  expect(select.value).toBe("gold");
  for (const [value, stored] of [["default", "default"], ["company", false]] as const) {
    select.value = value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
    expect(change).toHaveBeenLastCalledWith(stored);
  }
  expect(report).not.toHaveBeenCalled();
});

test("a user without an own theme sees the company theme selected", async () => {
  widget(false, Promise.resolve(catalog));
  await vi.waitFor(() => expect(document.querySelectorAll("option")).toHaveLength(3));
  expect(document.querySelector("select")!.value).toBe("company");
});

test("a theme list that cannot be read is reported and the stored theme stays visible", async () => {
  const { report } = widget("old", Promise.reject(new Error("offline")));
  await vi.waitFor(() => expect(report).toHaveBeenCalled());
  expect(document.body.innerHTML).toContain("old (not installed)");
});
