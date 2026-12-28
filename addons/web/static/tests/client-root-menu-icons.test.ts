/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { globSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, test } from "vitest";
import { menuIcon } from "../src/client/icons.js";

const addons = resolve(process.cwd(), "../addons");
const read = (file: string) => readFileSync(resolve(addons, file), "utf8");

function xml(source: string, file: string) {
  const doc = new DOMParser().parseFromString(source, "application/xml");
  expect(doc.querySelector("parsererror"), file).toBeNull();
  return doc;
}

test("every shipped root menu keeps a coloured app tile from the Base bundle", () => {
  const files = globSync("*/**/*.xml", { cwd: addons, exclude: ["*/static/**", "*/tests/**", "*/node_modules/**"] });
  const menus = new Map<string, { child: boolean; icons: string[] }>();
  for (const file of files) {
    const source = read(file);
    if (!source.includes("<menuitem") && !source.includes("ir.ui.menu")) continue;
    const addon = file.split(/[\\/]/)[0];
    for (const node of xml(source, file).querySelectorAll('menuitem, record[model="ir.ui.menu"]')) {
      const local = node.getAttribute("id");
      if (!local) throw new Error(`Missing menu external ID in ${file}`);
      const id = local.includes(".") ? local : `${addon}.${local}`;
      const menu = menus.get(id) ?? { child: false, icons: [] };
      if (node.localName === "menuitem") {
        menu.child ||= !!node.getAttribute("parent") || !!node.parentElement?.closest("menuitem");
        menu.icons.push(node.getAttribute("web_icon") ?? "");
      } else {
        // A separate record, even in another addon, can overwrite the declared icon.
        menu.child ||= !!node.querySelector('field[name="parent_id"][ref]');
        for (const field of node.querySelectorAll('field[name="web_icon"]')) menu.icons.push(field.textContent.trim());
      }
      menus.set(id, menu);
    }
  }

  const roots = [...menus].filter(([, menu]) => !menu.child);
  expect(roots.length).toBeGreaterThan(0);
  const bundle = JSON.parse(read("base/static/dist/manifest.json")).static_files;
  for (const [id, { icons }] of roots) {
    expect(icons.length, id).toBeGreaterThan(0);
    for (const value of icons) {
      expect(value, id).toMatch(/^base,static\/description\/icons\/[\w-]+\.svg$/);
      const path = value.slice("base,".length);
      expect(bundle, id).toContain(path);
      expect(menuIcon(value).getAttribute("src"), id).toBe("/base/" + path);
      const svg = xml(read("base/" + path), path);
      expect(svg.documentElement.localName, id).toBe("svg");
      const colours = new Set<string>();
      for (const attr of ["fill", "stroke", "stop-color"]) {
        for (const node of svg.querySelectorAll(`[${attr}]`)) {
          const value = node.getAttribute(attr)!.toLowerCase();
          if (/^#[0-9a-f]{6}$/.test(value)) colours.add(value);
        }
      }
      expect(colours.size, id).toBeGreaterThan(1);
      expect([...colours].some(hex => !/^#(..)\1\1$/.test(hex)), id).toBe(true);
    }
  }
});
