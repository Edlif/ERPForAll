/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, test } from "vitest";
import { knownMenuIcon } from "../../../web/static/src/client/icons.js";

test.each([
  "mrp/views/menus.xml",
  "mrp_planning/views/planning.xml",
  "mrp_planning/views/performance.xml",
  "mrp_reporting/views/reports.xml",
])("every Manufacturing submenu in %s declares a shipped navigation icon", file => {
  const source = readFileSync(resolve(process.cwd(), "../addons", file), "utf8");
  const view = new DOMParser().parseFromString(source, "application/xml");
  expect(view.querySelector("parsererror")).toBeNull();
  const menus = [...view.querySelectorAll("menuitem[parent]")];
  expect(menus.length).toBeGreaterThan(0);
  for (const menu of menus) {
    const id = menu.getAttribute("id");
    const value = view.querySelector(`record[model="ir.ui.menu"][id="${id}"] > field[name="web_icon"]`);
    expect(knownMenuIcon(value?.textContent), menu.getAttribute("name") ?? file).not.toBeNull();
  }
});
