/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test } from "vitest";
import { indexMenus, searchMenus } from "../src/client/menu-search.js";

test("all reachable destinations are searchable by leaf or path, across aliases, categories and accents", () => {
  const node = (id: number, label: string, action: number | null, children: number[] = []) => ({ id, label, action, children, icon: null });
  const bills = Array.from({ length: 72 }, (_, i) => node(100 + i, `Bill ${i + 1}`, 300 + i));
  const nodes = [node(1, "Accounting", null, [2, 3]), node(2, "Véndors", null, bills.map(n => n.id)), node(3, "Unused", null),
    node(4, "Sales", null, [5]), node(5, "Bill 72", 371), ...bills];
  const entries = indexMenus([1, 4], new Map(nodes.map(n => [n.id, n])));
  expect(searchMenus(entries, "/acc")).toHaveLength(74);
  expect(searchMenus(entries, "sales / bill 72")[0]?.path).toBe("Sales / Bill 72");
  expect(searchMenus(entries, "vendors 72").map(e => [e.menu, e.action])).toEqual([[171, 371]]);
  expect(searchMenus(entries, "bill 72").map(e => e.id)).toEqual([171, 5]);
  expect(searchMenus(entries, "bill 72", new Set([4])).map(e => e.id)).toEqual([5]);
  expect(searchMenus(entries, "accounting")[0]?.menu).toBe(100);
  expect(searchMenus(entries, "unused")).toEqual([]);
});
