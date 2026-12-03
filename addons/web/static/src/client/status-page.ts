/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { el } from "./dom.js";
import { productName } from "./product-name.js";
import { registerTranslations, t } from "./translate.js";

registerTranslations("id", {
  "Session expired": "Sesi berakhir",
  "Your session has expired. Sign in again.": "Silakan masuk kembali untuk melanjutkan.",
  "Unsaved changes on this page were lost. Sign in, then enter them again.": "Perubahan yang belum disimpan telah hilang. Masuk kembali, lalu masukkan ulang perubahan tersebut.",
  "Sign in": "Masuk",
  "Unable to load the application": "Aplikasi tidak dapat dimuat",
  "Go to home": "Kembali ke beranda",
});

function showPage(host: HTMLElement, title: string, description: HTMLElement, action: HTMLAnchorElement, warning?: string): void {
  const main = el("main", undefined, "status-page");
  const card = el("section", undefined, "status-card");
  const brand = el("div", undefined, "status-brand");
  for (const variant of ["light", "dark"] as const) {
    const logo = el("img", undefined, `brand-logo brand-logo-${variant}`);
    logo.src = variant === "light" ? "/erp/brand/logo.svg" : "/erp/brand/logo-dark.svg";
    logo.alt = productName(host.ownerDocument);
    brand.append(logo);
  }
  const heading = el("h1", title);
  heading.id = "status-page-title";
  heading.tabIndex = -1;
  main.setAttribute("aria-labelledby", heading.id);
  description.classList.add("status-description");
  card.append(brand, heading, description);
  if (warning) {
    const note = el("p", warning, "status-warning");
    note.setAttribute("role", "alert");
    card.append(note);
  }
  action.className = "erp-button erp-button-primary status-action";
  card.append(action);
  main.append(card);
  host.replaceChildren(main);
  heading.focus();
}

export function showExpiredSession(host: HTMLElement, signIn: string, lostEdits: boolean): void {
  const action = el("a", t("Sign in"));
  action.href = signIn;
  showPage(host, t("Session expired"), el("p", t("Your session has expired. Sign in again.")), action,
    lostEdits ? t("Unsaved changes on this page were lost. Sign in, then enter them again.") : undefined);
}

export function showBootFailure(host: HTMLElement, message: string): void {
  const action = el("a", t("Go to home"));
  action.href = "/erp";
  const description = el("p", message);
  description.setAttribute("role", "alert");
  showPage(host, t("Unable to load the application"), description, action);
}
