/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, test } from "vitest";
import {
  WALLPAPER_PRESETS,
  WALLPAPER_STORAGE_KEY,
  applyWallpaperConfig,
  initWorkspaceWallpaper,
  loadWallpaperConfig,
  prepareUploadedWallpaper,
  renderWallpaperPicker,
} from "../src/client/wallpaper.js";

afterEach(() => {
  window.localStorage.clear();
  document.documentElement.removeAttribute("data-wallpaper");
  document.documentElement.removeAttribute("data-wallpaper-tone");
  document.documentElement.removeAttribute("data-glass-intensity");
  document.documentElement.style.removeProperty("--workspace-bg-layer");
  document.body.replaceChildren();
});

describe("workspace wallpaper & Liquid Glass backdrop", () => {
  test("every built-in image is served by Base on databases without an optional theme", () => {
    const addon = resolve(process.cwd(), "..", "addons/base");
    const declared = readFileSync(resolve(addon, "static/dist/manifest.json"), "utf8");
    const manifest = JSON.parse(declared) as { static_files: string[] };
    const images = WALLPAPER_PRESETS.filter(preset => preset.imageUrl !== undefined);
    expect(images).toHaveLength(5);
    for (const preset of images) {
      const url = preset.imageUrl!;
      expect(url).toMatch(/^\/base\/static\/wallpapers\//);
      const path = url.slice("/base/".length);
      expect(manifest.static_files).toContain(path);
      expect(preset.cssBackground).toContain(url);
      expect(readFileSync(resolve(addon, path)).subarray(8, 12).toString()).toBe("WEBP");
    }
  });

  test("defaults to Liquid Teal, switches presets and glass intensity, sets tone, and resets cleanly", () => {
    const host = document.createElement("div");
    document.body.append(host);
    host.append(renderWallpaperPicker());

    const initial = initWorkspaceWallpaper();
    expect(initial.mode).toBe("preset");
    expect(initial.presetId).toBe("liquid-teal");
    expect(document.documentElement.dataset["wallpaper"]).toBe("liquid-teal");
    expect(document.documentElement.dataset["wallpaperTone"]).toBe("light");

    const auroraBtn = host.querySelector<HTMLButtonElement>('[data-wallpaper-preset="midnight-aurora"]')!;
    expect(auroraBtn).not.toBeNull();
    auroraBtn.click();
    expect(document.documentElement.dataset["wallpaper"]).toBe("midnight-aurora");
    expect(document.documentElement.dataset["wallpaperTone"]).toBe("dark");

    const tahoeBtn = host.querySelector<HTMLButtonElement>('[data-wallpaper-preset="tahoe-ribbon"]')!;
    expect(tahoeBtn).not.toBeNull();
    tahoeBtn.click();

    expect(document.documentElement.dataset["wallpaper"]).toBe("tahoe-ribbon");
    expect(document.documentElement.dataset["wallpaperTone"]).toBe("light");
    expect(document.documentElement.dataset["glassIntensity"]).toBe("balanced");
    expect(document.documentElement.style.getPropertyValue("--workspace-bg-layer")).toContain("tahoe-ribbon.webp");

    const vividBtn = host.querySelector<HTMLButtonElement>('[data-glass-intensity="vivid"]')!;
    vividBtn.click();
    expect(document.documentElement.dataset["glassIntensity"]).toBe("vivid");

    // Re-initializing from storage restores the exact state
    document.documentElement.removeAttribute("data-wallpaper");
    document.documentElement.removeAttribute("data-wallpaper-tone");
    document.documentElement.removeAttribute("data-glass-intensity");
    const restored = initWorkspaceWallpaper();
    expect(restored.mode).toBe("preset");
    expect(restored.presetId).toBe("tahoe-ribbon");
    expect(restored.glassIntensity).toBe("vivid");
    expect(document.documentElement.dataset["wallpaper"]).toBe("tahoe-ribbon");

    const resetBtn = host.querySelector<HTMLButtonElement>(".wallpaper-reset-btn")!;
    resetBtn.click();
    expect(document.documentElement.hasAttribute("data-wallpaper")).toBe(false);
    expect(document.documentElement.hasAttribute("data-wallpaper-tone")).toBe(false);
    expect(document.documentElement.style.getPropertyValue("--workspace-bg-layer")).toBe("");
  });

  test("rejects untrusted storage payloads and invalid upload formats", async () => {
    window.localStorage.setItem(
      WALLPAPER_STORAGE_KEY,
      JSON.stringify({
        mode: "custom",
        presetId: "none",
        customDataUrl: "javascript:alert(1)",
        glassIntensity: "balanced",
      }),
    );
    const loaded = loadWallpaperConfig();
    expect(loaded.mode).toBe("none");
    expect(loaded.customDataUrl).toBeNull();

    applyWallpaperConfig({
      mode: "custom",
      presetId: "none",
      customDataUrl: "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=",
      customName: "bad.svg",
      glassIntensity: "vivid",
    });
    expect(document.documentElement.hasAttribute("data-wallpaper")).toBe(false);

    const svgFile = new File(["<svg/>"], "evil.svg", { type: "image/svg+xml" });
    await expect(prepareUploadedWallpaper(svgFile)).rejects.toThrow(/PNG, JPEG, or WebP/i);

    const validPng = new File([new Uint8Array([137, 80, 78, 71])], "glass-bg.png", { type: "image/png" });
    const prepared = await prepareUploadedWallpaper(validPng);
    expect(prepared.name).toBe("glass-bg.png");
    expect(prepared.dataUrl).toMatch(/^data:image\/png;base64,/);
  });
});
