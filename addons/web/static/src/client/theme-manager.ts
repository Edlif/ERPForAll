/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button, choose, el } from "./dom.js";
import { icon } from "./icons.js";
import { activateDatabaseTheme, type ThemeCatalog, type ThemeEntry } from "./theme.js";
import { t } from "./translate.js";
import type { RpcClient } from "./transport.js";
import { renderWallpaperPicker } from "./wallpaper.js";

export interface ThemeCardSearchEntry {
  element: HTMLElement;
  titleEl: HTMLElement;
  helpEl?: HTMLElement;
  labelText: string;
  helpText?: string;
  keyText: string;
  searchText?: string;
}

export interface ThemeManagerOptions {
  catalog: ThemeCatalog;
  rpc: RpcClient;
  context: Record<string, unknown>;
  hasUnsavedEdits: () => boolean;
  isBusy: () => boolean;
  run: (job: () => Promise<void>) => void;
  operation: (job: () => Promise<void>) => Promise<void>;
  notice: (message: string) => void;
  reloadSettings: () => Promise<void>;
  reloadApp?: () => void;
}

function buildPreview(theme: ThemeEntry): HTMLElement {
  const [primary, canvas, surface] = theme.preview_colors;
  const preview = el("div", undefined, "theme-preview");
  preview.dataset["shell"] = theme.shell;
  preview.setAttribute("aria-hidden", "true");
  preview.style.setProperty("--tm-primary", primary);
  preview.style.setProperty("--tm-canvas", canvas);
  preview.style.setProperty("--tm-surface", surface);

  if (theme.shell === "office_sidebar") {
    const rail = el("div", undefined, "theme-preview-rail");
    rail.append(
      el("span", undefined, "theme-preview-dot"),
      el("span", undefined, "theme-preview-bar"),
      el("span", undefined, "theme-preview-bar is-dim"),
      el("span", undefined, "theme-preview-bar is-dim"),
    );
    const body = el("div", undefined, "theme-preview-main");
    body.append(
      el("div", undefined, "theme-preview-subbar"),
      el("div", undefined, "theme-preview-sheet"),
    );
    preview.append(rail, body);
  } else {
    const topbar = el("div", undefined, "theme-preview-topbar");
    topbar.append(
      el("span", undefined, "theme-preview-brand"),
      el("span", undefined, "theme-preview-pill"),
      el("span", undefined, "theme-preview-pill is-dim"),
    );
    const body = el("div", undefined, "theme-preview-cards");
    body.append(
      el("div", undefined, "theme-preview-sheet"),
      el("div", undefined, "theme-preview-sheet is-secondary"),
    );
    preview.append(topbar, body);
  }
  return preview;
}

function stateLabel(state: ThemeEntry["state"]): string {
  if (state === "active") return t("Active");
  if (state === "installed") return t("Installed");
  return t("Available");
}

function shellLabel(shell: ThemeEntry["shell"]): string {
  return shell === "office_sidebar" ? t("Sidebar layout") : t("Top-bar layout");
}

/**
 * Render the centralized Themes manager gallery inside General Settings.
 * Returns search metadata entries so Settings search filters and highlights theme cards.
 */
export function renderThemeManager(
  container: HTMLElement,
  options: ThemeManagerOptions,
): ThemeCardSearchEntry[] {
  const { catalog, rpc, context, hasUnsavedEdits, isBusy, run, operation, notice, reloadSettings } = options;
  const reloadApp = options.reloadApp ?? (() => window.location.reload());

  const wrapper = el("div", undefined, "theme-manager");
  wrapper.dataset["activeTheme"] = catalog.active_theme;

  const installedCount = catalog.themes.filter(item => item.state === "active" || item.state === "installed").length;
  const availableCount = catalog.themes.filter(item => item.state === "available").length;
  const activeEntry = catalog.themes.find(item => item.state === "active");

  const summaryParts = [
    `${t("Active theme")}: ${activeEntry?.name ?? catalog.active_theme}`,
    `${installedCount} ${t("installed")}`,
  ];
  if (availableCount > 0) summaryParts.push(`${availableCount} ${t("available")}`);

  const summary = el("p", `${summaryParts.join(" · ")} — ${t("applies database-wide for all users.")}`, "theme-manager-summary");
  wrapper.append(summary);

  const grid = el("div", undefined, "theme-manager-grid");
  const searchEntries: ThemeCardSearchEntry[] = [];

  for (const theme of catalog.themes) {
    const card = el("article", undefined, "theme-card");
    card.dataset["themeId"] = theme.id;
    card.dataset["themeAddon"] = theme.addon;
    card.dataset["themeState"] = theme.state;
    card.dataset["themeShell"] = theme.shell;

    const preview = buildPreview(theme);

    const body = el("div", undefined, "theme-card-body");
    const header = el("div", undefined, "theme-card-head");
    const titleEl = el("strong", theme.name, "theme-card-title");
    const badge = el("span", stateLabel(theme.state), "theme-status-badge");
    badge.dataset["state"] = theme.state;
    header.append(titleEl, badge);

    const descEl = el("p", theme.description, "theme-card-desc");

    const meta = el("div", undefined, "theme-card-meta");
    const swatches = el("span", undefined, "theme-swatches");
    swatches.setAttribute("aria-hidden", "true");
    for (const color of theme.preview_colors) {
      const dot = el("span", undefined, "theme-swatch");
      dot.style.background = color;
      swatches.append(dot);
    }
    meta.append(
      swatches,
      el("span", shellLabel(theme.shell), "theme-meta-shell"),
      el("code", theme.addon, "theme-meta-addon"),
    );

    body.append(header, descEl, meta);

    const footer = el("div", undefined, "theme-card-actions");
    if (theme.state === "active") {
      const activeBtn = el("button", undefined, "erp-button theme-btn-active") as HTMLButtonElement;
      activeBtn.type = "button";
      activeBtn.disabled = true;
      activeBtn.dataset["readonly"] = "true";
      activeBtn.setAttribute("aria-pressed", "true");
      activeBtn.append(icon("badge-check"), el("span", t("Active")));
      footer.append(activeBtn);
    } else if (catalog.can_manage && theme.state === "installed") {
      const activateBtn = button(
        t("Activate"),
        () => {
          if (isBusy()) return;
          run(async () => {
            await operation(async () => {
              if (
                hasUnsavedEdits() &&
                (await choose(
                  t("Unsaved changes"),
                  t("Discard unsaved settings changes before switching theme?"),
                  [t("Discard"), t("Cancel")],
                )) !== t("Discard")
              ) {
                return;
              }
              try {
                await activateDatabaseTheme(rpc, theme.id, catalog.revision, context);
              } catch (error) {
                await reloadSettings();
                throw error;
              }
              notice(`${t("Theme switched to")} ${theme.name}. ${t("Reloading the application…")}`);
              reloadApp();
            });
          });
        },
        "erp-button primary theme-btn-activate",
      );
      activateBtn.dataset["activateTheme"] = theme.id;
      footer.append(activateBtn);
    } else if (catalog.can_manage && theme.state === "available") {
      const installBtn = button(
        t("Install"),
        () => {
          if (isBusy()) return;
          run(async () => {
            await operation(async () => {
              if (
                hasUnsavedEdits() &&
                (await choose(
                  t("Unsaved changes"),
                  t("Discard unsaved settings changes before installing a theme?"),
                  [t("Discard"), t("Cancel")],
                )) !== t("Discard")
              ) {
                return;
              }
              if (
                (await choose(
                  `${t("Install theme")}?`,
                  `${t("Install")} ${theme.name} (${theme.addon}) ${t("so administrators can activate it for this database?")}`,
                  [t("Install"), t("Cancel")],
                )) !== t("Install")
              ) {
                return;
              }
              try {
                await rpc.post("/erp/module/install", { modules: [theme.addon] }, { write: true });
              } catch (error) {
                notice(t("Theme installation status may have changed. Reloading settings…"));
                await reloadSettings();
                throw error;
              }
              notice(`${theme.name} ${t("installed. Reloading the application…")}`);
              reloadApp();
            });
          });
        },
        "erp-button theme-btn-install",
      );
      installBtn.dataset["installTheme"] = theme.addon;
      footer.append(installBtn);
    } else {
      footer.append(el("span", t("Administrator required to switch theme"), "theme-readonly-note"));
    }

    card.append(preview, body, footer);
    grid.append(card);

    searchEntries.push({
      element: card,
      titleEl,
      helpEl: descEl,
      labelText: theme.name,
      helpText: theme.description,
      keyText: `theme.${theme.id}`,
      searchText: `theme themes appearance ${theme.id} ${theme.addon} ${shellLabel(theme.shell)} ${stateLabel(theme.state)}`,
    });
  }

  wrapper.append(grid);
  wrapper.append(renderWallpaperPicker({ onNotice: notice }));
  container.append(wrapper);
  return searchEntries;
}
