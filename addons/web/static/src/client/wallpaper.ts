/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button, el } from "./dom.js";
import { icon } from "./icons.js";
import { t } from "./translate.js";

export type GlassIntensity = "subtle" | "balanced" | "vivid";

export interface WallpaperPreset {
  id: string;
  label: string;
  description: string;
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
    cssBackground: "linear-gradient(135deg, #f3f6f9 0%, #e7eef5 100%)",
  },
  {
    id: "tahoe-sky",
    label: "Tahoe Sky",
    description: "Airy sky blue, horizon mist & soft sunlit clouds",
    cssBackground:
      "radial-gradient(68% 60% at 14% 12%, #7dd3fc 0%, rgba(125,211,252,0) 64%), " +
      "radial-gradient(62% 58% at 86% 18%, #c4b5fd 0%, rgba(196,181,253,0) 62%), " +
      "radial-gradient(70% 56% at 54% 88%, #fed7aa 0%, rgba(254,215,170,0) 66%), " +
      "linear-gradient(155deg, #bae6fd 0%, #e0f2fe 46%, #f0f9ff 74%, #e2e8f0 100%)",
  },
  {
    id: "liquid-aurora",
    label: "Liquid Aurora",
    description: "Luminous teal, arctic cyan & soft violet silk",
    cssBackground:
      "radial-gradient(66% 58% at 16% 16%, #2dd4bf 0%, rgba(45,212,191,0) 62%), " +
      "radial-gradient(60% 58% at 84% 20%, #818cf8 0%, rgba(129,140,248,0) 62%), " +
      "radial-gradient(58% 54% at 48% 90%, #38bdf8 0%, rgba(56,189,248,0) 64%), " +
      "linear-gradient(145deg, #ccfbf1 0%, #e0f2fe 50%, #ede9fe 100%)",
  },
  {
    id: "silk-dune",
    label: "Silk Dune",
    description: "Warm champagne, rose quartz & architectural sand",
    cssBackground:
      "radial-gradient(64% 56% at 18% 18%, #fde68a 0%, rgba(253,230,138,0) 62%), " +
      "radial-gradient(58% 54% at 82% 24%, #fbcfe8 0%, rgba(251,207,232,0) 62%), " +
      "radial-gradient(66% 52% at 52% 90%, #bae6fd 0%, rgba(186,230,253,0) 64%), " +
      "linear-gradient(150deg, #fef3c7 0%, #fff7ed 48%, #f1f5f9 100%)",
  },
  {
    id: "alpine-mist",
    label: "Alpine Mist",
    description: "Glacier slate blue, sage frost & crisp mountain air",
    cssBackground:
      "radial-gradient(62% 58% at 20% 15%, #93c5fd 0%, rgba(147,197,253,0) 62%), " +
      "radial-gradient(56% 52% at 84% 22%, #a7f3d0 0%, rgba(167,243,208,0) 60%), " +
      "radial-gradient(64% 54% at 50% 92%, #cbd5e1 0%, rgba(203,213,225,0) 64%), " +
      "linear-gradient(160deg, #dbeafe 0%, #ecfeff 52%, #e2e8f0 100%)",
  },
  {
    id: "midnight-prism",
    label: "Midnight Prism",
    description: "Deep executive sapphire, indigo & teal refraction",
    cssBackground:
      "radial-gradient(58% 54% at 18% 18%, #0ea5e9 0%, rgba(14,165,233,0) 62%), " +
      "radial-gradient(56% 52% at 84% 24%, #7c3aed 0%, rgba(124,58,237,0) 60%), " +
      "radial-gradient(62% 50% at 50% 92%, #14b8a6 0%, rgba(20,184,166,0) 64%), " +
      "linear-gradient(155deg, #0f172a 0%, #1e293b 52%, #0f2942 100%)",
  },
];

export const DEFAULT_WALLPAPER_CONFIG: WallpaperConfig = {
  mode: "none",
  presetId: "none",
  customDataUrl: null,
  customName: null,
  glassIntensity: "balanced",
};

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
      return { ...DEFAULT_WALLPAPER_CONFIG, glassIntensity };
    }
    if (mode === "preset" && presetId === "none") {
      return { ...DEFAULT_WALLPAPER_CONFIG, customDataUrl, customName, glassIntensity };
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
    root.removeAttribute("data-glass-intensity");
    root.style.removeProperty("--workspace-bg-layer");
    return;
  }

  root.dataset["wallpaper"] = activeCustom ? "custom" : activePreset!.id;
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
    commit({ ...DEFAULT_WALLPAPER_CONFIG });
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

      const label = el("span", t(preset.label), "wallpaper-swatch-label");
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
