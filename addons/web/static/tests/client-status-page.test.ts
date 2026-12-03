/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, expect, test } from "vitest";
import { showBootFailure, showExpiredSession } from "../src/client/status-page.js";
import { setClientLanguage } from "../src/client/translate.js";

afterEach(() => { document.body.replaceChildren(); setClientLanguage("en_US"); });

test("expiry clears the previous screen, focuses its heading and keeps the validated login target", () => {
  const root = document.createElement("div");
  document.body.append(root);
  root.textContent = "Private content";
  const target = "/erp/login?redirect=%2Ferp%2Fhome";
  setClientLanguage("id_ID");
  showExpiredSession(root, target, true);
  expect(root.querySelector("main.status-page h1")).toBe(document.activeElement);
  expect(document.activeElement?.textContent).toBe("Sesi berakhir");
  expect(root.textContent).not.toContain("Private content");
  expect(root.querySelector(".status-card [role=alert]")?.textContent).toContain("belum disimpan");
  expect(root.querySelector("a.status-action")?.getAttribute("href")).toBe(target);
  showExpiredSession(root, target, false);
  expect(root.querySelector("[role=alert]")).toBeNull();
});

test("an unavailable client displays diagnostics as text and offers a recovery link", () => {
  const root = document.createElement("div");
  document.body.append(root);
  showBootFailure(root, "<b>Unable to start</b>");
  expect(root.querySelector("main.status-page h1")).toBe(document.activeElement);
  expect(root.querySelector("[role=alert]")?.textContent).toBe("<b>Unable to start</b>");
  expect(root.querySelector("b")).toBeNull();
  expect(root.querySelector(".status-card a")?.getAttribute("href")).toBe("/erp");
});
