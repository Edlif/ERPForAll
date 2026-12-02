/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button, el } from "./dom.js";
import { icon } from "./icons.js";
import { t } from "./translate.js";

export type GlassIntensity = "subtle" | "balanced" | "vivid";

export interface WallpaperPreset {
  id: string;
  label: string;
  description: string;
  tone: "light" | "dark";
  imageUrl?: string;
  cssBackground: string;
}

export interface WallpaperConfig {
  mode: "none" | "preset" | "custom";
  presetId: string;
  customDataUrl: string | null;
  customName: string | null;
  glassIntensity: GlassIntensity;
}

export const WALLPAPER_STORAGE_KEY = "erpforall.workspace.wallpaper.v1";
const MAX_UPLOAD_BYTES = 10 * 1024 * 1024;
const MAX_DIMENSION = 1920;
const ALLOWED_IMAGE_TYPES = new Set(["image/png", "image/jpeg", "image/webp"]);
const SAFE_DATA_IMAGE_URL = /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/=]+$/;

export const WALLPAPER_PRESETS: readonly WallpaperPreset[] = [
  {
    id: "none",
    label: "Clean Canvas",
    description: "Neutral workspace without wallpaper",
    tone: "light",
    cssBackground: "linear-gradient(135deg, #f3f6f9 0%, #e7eef5 100%)",
  },
  {
    id: "liquid-teal",
    label: "Liquid Teal",
    description: "Sculpted ocean-teal frosted glass wave on bright pearl canvas",
    tone: "light",
    imageUrl: "/theme_office_blue/static/wallpapers/liquid-teal.webp",
    cssBackground:
      'url("/theme_office_blue/static/wallpapers/liquid-teal.webp") center / cover no-repeat, ' +
      "linear-gradient(145deg, #eef6f6 0%, #d5eceb 52%, #edf3f4 100%)",
  },
  {
    id: "tahoe-ribbon",
    label: "Tahoe Ribbon",
    description: "Airy glacier-blue translucent silk ribbons on sunlit alabaster",
    tone: "light",
    imageUrl: "/theme_office_blue/static/wallpapers/tahoe-ribbon.webp",
    cssBackground:
      'url("/theme_office_blue/static/wallpapers/tahoe-ribbon.webp") center / cover no-repeat, ' +
      "linear-gradient(155deg, #f8f5f0 0%, #dbeafe 54%, #e2e8f0 100%)",
  },
  {
    id: "alpine-horizon",
    label: "Alpine Horizon",
    description: "Sunlit alpine mountain ridges fading into pastel morning mist",
    tone: "light",
    imageUrl: "/theme_office_blue/static/wallpapers/alpine-horizon.webp",
    cssBackground:
      'url("/theme_office_blue/static/wallpapers/alpine-horizon.webp") center / cover no-repeat, ' +
      "linear-gradient(160deg, #e7ecf4 0%, #cbd7e6 52%, #9db2c9 100%)",
  },
  {
    id: "architectural-silk",
    label: "Architectural Silk",
    description: "Minimalist curved travertine & frosted glass fins in morning light",
    tone: "light",
    imageUrl: "/theme_office_blue/static/wallpapers/architectural-silk.webp",
    cssBackground:
      'url("/theme_office_blue/static/wallpapers/architectural-silk.webp") center / cover no-repeat, ' +
      "linear-gradient(150deg, #f3f1ec 0%, #ddd7cc 48%, #a6b4c2 100%)",
  },
  {
    id: "midnight-aurora",
    label: "Midnight Aurora",
    description: "Deep midnight sapphire canvas with bioluminescent teal glass ribbons",
    tone: "dark",
    imageUrl: "/theme_office_blue/static/wallpapers/midnight-aurora.webp",
    cssBackground:
      'url("/theme_office_blue/static/wallpapers/midnight-aurora.webp") center / cover no-repeat, ' +
      "linear-gradient(155deg, #0b1320 0%, #12243a 52%, #0d1b2a 100%)",
  },
];

export const DEFAULT_WALLPAPER_CONFIG: WallpaperConfig = {
  mode: "preset",
  presetId: "liquid-teal",
  customDataUrl: null,
  customName: null,
  glassIntensity: "balanced",
};

function localizedPresetLabel(preset: WallpaperPreset): string {
  switch (preset.id) {
    case "none":
      return t("Clean Canvas");
    case "liquid-teal":
      return t("Liquid Teal");
    case "tahoe-ribbon":
      return t("Tahoe Ribbon");
    case "alpine-horizon":
      return t("Alpine Horizon");
    case "architectural-silk":
      return t("Architectural Silk");
    case "midnight-aurora":
      return t("Midnight Aurora");
    default:
      return preset.label;
  }
}

function isIntensity(value: unknown): value is GlassIntensity {
  return value === "subtle" || value === "balanced" || value === "vivid";
}

function isKnownPreset(id: unknown): id is string {
  return typeof id === "string" && WALLPAPER_PRESETS.some(preset => preset.id === id);
}

export function loadWallpaperConfig(): WallpaperConfig {
  try {
    const raw = window.localStorage.getItem(WALLPAPER_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_WALLPAPER_CONFIG };
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    const mode = parsed["mode"] === "preset" || parsed["mode"] === "custom" ? parsed["mode"] : "none";
    const presetId = isKnownPreset(parsed["presetId"]) ? parsed["presetId"] : "none";
    const customDataUrl =
      typeof parsed["customDataUrl"] === "string" && SAFE_DATA_IMAGE_URL.test(parsed["customDataUrl"])
        ? parsed["customDataUrl"]
        : null;
    const customName = typeof parsed["customName"] === "string" ? parsed["customName"].slice(0, 120) : null;
    const glassIntensity = isIntensity(parsed["glassIntensity"]) ? parsed["glassIntensity"] : "balanced";
    if (mode === "custom" && !customDataUrl) {
      return { mode: "none", presetId: "none", customDataUrl: null, customName: null, glassIntensity };
    }
    if (mode === "preset" && presetId === "none") {
      return { mode: "none", presetId: "none", customDataUrl, customName, glassIntensity };
    }
    return { mode, presetId, customDataUrl, customName, glassIntensity };
  } catch {
    return { ...DEFAULT_WALLPAPER_CONFIG };
  }
}

export function saveWallpaperConfig(config: WallpaperConfig): void {
  window.localStorage.setItem(WALLPAPER_STORAGE_KEY, JSON.stringify(config));
}

export function applyWallpaperConfig(config: WallpaperConfig, root: HTMLElement = document.documentElement): void {
  const activePreset =
    config.mode === "preset"
      ? WALLPAPER_PRESETS.find(preset => preset.id === config.presetId && preset.id !== "none")
      : undefined;
  const activeCustom =
    config.mode === "custom" && config.customDataUrl && SAFE_DATA_IMAGE_URL.test(config.customDataUrl)
      ? config.customDataUrl
      : null;

  if (!activePreset && !activeCustom) {
    root.removeAttribute("data-wallpaper");
    root.removeAttribute("data-wallpaper-tone");
    root.removeAttribute("data-glass-intensity");
    root.style.removeProperty("--workspace-bg-layer");
    return;
  }

  root.dataset["wallpaper"] = activeCustom ? "custom" : activePreset!.id;
  root.dataset["wallpaperTone"] = activeCustom ? "dark" : activePreset!.tone;
  root.dataset["glassIntensity"] = config.glassIntensity;
  root.style.setProperty(
    "--workspace-bg-layer",
    activeCustom ? `url("${activeCustom}")` : activePreset!.cssBackground,
  );
}

export function initWorkspaceWallpaper(root: HTMLElement = document.documentElement): WallpaperConfig {
  const config = loadWallpaperConfig();
  applyWallpaperConfig(config, root);
  return config;
}

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error(t("Could not read the selected image file.")));
    reader.onload = () => {
      if (typeof reader.result === "string") resolve(reader.result);
      else reject(new Error(t("Invalid image data.")));
    };
    reader.readAsDataURL(file);
  });
}

function compressImageDataUrl(dataUrl: string, mimeType: string): Promise<string> {
  if (dataUrl.length <= 250_000) return Promise.resolve(dataUrl);
  return new Promise(resolve => {
    let settled = false;
    const finish = (value: string): void => {
      if (settled) return;
      settled = true;
      window.clearTimeout(timer);
      resolve(value);
    };
    const timer = window.setTimeout(() => finish(dataUrl), 400);
    const img = new Image();
    img.onerror = () => finish(dataUrl);
    img.onload = () => {
      try {
        const scale = Math.min(1, MAX_DIMENSION / Math.max(img.naturalWidth || 1, img.naturalHeight || 1));
        const width = Math.max(1, Math.round((img.naturalWidth || 1) * scale));
        const height = Math.max(1, Math.round((img.naturalHeight || 1) * scale));
        const canvas = document.createElement("canvas");
        canvas.width = width;
        canvas.height = height;
        const ctx = canvas.getContext("2d");
        if (!ctx) {
          finish(dataUrl);
          return;
        }
        ctx.drawImage(img, 0, 0, width, height);
        const outType = mimeType === "image/png" ? "image/webp" : "image/jpeg";
        const compressed = canvas.toDataURL(outType, 0.84);
        if (SAFE_DATA_IMAGE_URL.test(compressed) && compressed.length < dataUrl.length) {
          finish(compressed);
          return;
        }
      } catch {
        // Fall back to original validated dataUrl when canvas is unavailable (e.g. jsdom).
      }
      finish(dataUrl);
    };
    img.src = dataUrl;
  });
}

export async function prepareUploadedWallpaper(file: File): Promise<{ dataUrl: string; name: string }> {
  if (!ALLOWED_IMAGE_TYPES.has(file.type)) {
    throw new Error(t("Please choose a PNG, JPEG, or WebP background image."));
  }
  if (file.size > MAX_UPLOAD_BYTES) {
    throw new Error(t("Background image must be 10 MB or smaller."));
  }
  const rawUrl = await readFileAsDataUrl(file);
  if (!SAFE_DATA_IMAGE_URL.test(rawUrl)) {
    throw new Error(t("Unsupported background image format."));
  }
  const dataUrl = await compressImageDataUrl(rawUrl, file.type);
  return { dataUrl, name: file.name.slice(0, 120) };
}

export interface WallpaperPickerOptions {
  compact?: boolean;
  onNotice?: (message: string) => void;
  onChange?: (config: WallpaperConfig) => void;
}

export function renderWallpaperPicker(options: WallpaperPickerOptions = {}): HTMLElement {
  let state = loadWallpaperConfig();
  const section = el("section", undefined, options.compact ? "wallpaper-picker is-compact" : "wallpaper-picker");
  section.setAttribute("aria-label", t("Workspace background and Liquid Glass"));

  const head = el("div", undefined, "wallpaper-picker-head");
  const titleWrap = el("div", undefined, "wallpaper-picker-title-wrap");
  const title = el("strong", t("Workspace Background & Liquid Glass"), "wallpaper-picker-title");
  const subtitle = el(
    "p",
    t("Choose a frosted backdrop or upload your own wallpaper image so Liquid Glass surfaces visibly refract the background."),
    "wallpaper-picker-desc",
  );
  titleWrap.append(title, subtitle);
  head.append(titleWrap);

  const fileInput = document.createElement("input");
  fileInput.type = "file";
  fileInput.accept = "image/png,image/jpeg,image/webp";
  fileInput.className = "wallpaper-file-input";
  fileInput.setAttribute("aria-label", t("Upload background image"));

  const actions = el("div", undefined, "wallpaper-picker-actions");
  const uploadBtn = button(t("Upload image…"), () => fileInput.click(), "erp-button wallpaper-upload-btn");
  uploadBtn.prepend(icon("image"));
  const resetBtn = button(t("Reset"), () => {
    commit({ mode: "none", presetId: "none", customDataUrl: null, customName: null, glassIntensity: "balanced" });
    options.onNotice?.(t("Workspace background reset to Clean Canvas."));
  }, "erp-button wallpaper-reset-btn");
  resetBtn.prepend(icon("refresh-cw"));
  actions.append(uploadBtn, resetBtn, fileInput);
  head.append(actions);

  const swatchGrid = el("div", undefined, "wallpaper-preset-grid");
  swatchGrid.setAttribute("role", "group");
  swatchGrid.setAttribute("aria-label", t("Background presets"));

  const intensityRow = el("div", undefined, "wallpaper-intensity-row");
  const intensityLabel = el("span", t("Glass effect"), "wallpaper-intensity-label");
  const intensityGroup = el("div", undefined, "wallpaper-intensity-group");
  intensityGroup.setAttribute("role", "group");
  intensityGroup.setAttribute("aria-label", t("Glass effect intensity"));

  const statusNote = el("p", "", "wallpaper-status-note hidden");
  statusNote.setAttribute("role", "status");

  const showError = (message: string): void => {
    statusNote.textContent = message;
    statusNote.classList.remove("hidden");
    statusNote.classList.add("is-error");
  };

  const clearStatus = (): void => {
    statusNote.textContent = "";
    statusNote.classList.add("hidden");
    statusNote.classList.remove("is-error");
  };

  const commit = (next: WallpaperConfig): void => {
    clearStatus();
    try {
      saveWallpaperConfig(next);
    } catch {
      showError(t("This image is too large for browser storage. Try a smaller JPG or WebP image."));
      return;
    }
    state = next;
    applyWallpaperConfig(state);
    renderControls();
    options.onChange?.(state);
  };

  const renderControls = (): void => {
    swatchGrid.replaceChildren();
    for (const preset of WALLPAPER_PRESETS) {
      const selected =
        (preset.id === "none" && state.mode === "none") ||
        (state.mode === "preset" && state.presetId === preset.id);
      const card = button("", () => {
        commit({
          ...state,
          mode: preset.id === "none" ? "none" : "preset",
          presetId: preset.id,
        });
      }, "wallpaper-swatch-btn");
      card.dataset["wallpaperPreset"] = preset.id;
      card.setAttribute("aria-pressed", String(selected));
      card.title = preset.description;

      const thumb = el("span", undefined, "wallpaper-swatch-thumb");
      thumb.style.background = preset.cssBackground;
      thumb.setAttribute("aria-hidden", "true");
      if (selected) thumb.append(icon("badge-check"));

      const label = el("span", localizedPresetLabel(preset), "wallpaper-swatch-label");
      card.append(thumb, label);
      swatchGrid.append(card);
    }

    if (state.customDataUrl) {
      const selected = state.mode === "custom";
      const customCard = button("", () => {
        commit({ ...state, mode: "custom" });
      }, "wallpaper-swatch-btn is-custom");
      customCard.dataset["wallpaperPreset"] = "custom";
      customCard.setAttribute("aria-pressed", String(selected));
      customCard.title = state.customName ?? t("Custom image");

      const thumb = el("span", undefined, "wallpaper-swatch-thumb");
      thumb.style.backgroundImage = `url("${state.customDataUrl}")`;
      thumb.style.backgroundSize = "cover";
      thumb.style.backgroundPosition = "center";
      thumb.setAttribute("aria-hidden", "true");
      if (selected) thumb.append(icon("badge-check"));

      const label = el("span", state.customName ?? t("Custom image"), "wallpaper-swatch-label");
      customCard.append(thumb, label);
      swatchGrid.append(customCard);
    }

    intensityGroup.replaceChildren();
    const intensities: Array<{ key: GlassIntensity; label: string }> = [
      { key: "subtle", label: t("Subtle") },
      { key: "balanced", label: t("Balanced") },
      { key: "vivid", label: t("Vivid") },
    ];
    for (const item of intensities) {
      const btn = button(item.label, () => {
        commit({ ...state, glassIntensity: item.key });
      }, "wallpaper-intensity-btn");
      btn.dataset["glassIntensity"] = item.key;
      btn.setAttribute("aria-pressed", String(state.glassIntensity === item.key));
      intensityGroup.append(btn);
    }

    resetBtn.disabled = state.mode === "none" && !state.customDataUrl;
    intensityRow.classList.toggle("is-muted", state.mode === "none");
  };

  fileInput.addEventListener("change", () => {
    const file = fileInput.files?.[0];
    fileInput.value = "";
    if (!file) return;
    void prepareUploadedWallpaper(file)
      .then(({ dataUrl, name }) => {
        commit({
          ...state,
          mode: "custom",
          customDataUrl: dataUrl,
          customName: name,
        });
        options.onNotice?.(`${t("Applied background image")}: ${name}`);
      })
      .catch((error: unknown) => {
        showError(error instanceof Error ? error.message : t("Could not load background image."));
      });
  });

  intensityRow.append(intensityLabel, intensityGroup);
  renderControls();
  section.append(head, swatchGrid, intensityRow, statusNote);
  return section;
}
