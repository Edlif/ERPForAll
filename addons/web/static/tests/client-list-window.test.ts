/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// jsdom has no layout: web/scripts/browser-list-workflow.mjs measures the list in Chromium.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { listWindow } from "../src/client/list-window.js";
import { lastRule } from "./support/stylesheet.js";

const css = (name: string): string => readFileSync(resolve(process.cwd(), "..", "addons/web/static/src/client", name), "utf8");

afterEach(() => { vi.unstubAllGlobals(); document.body.replaceChildren(); });

/** A list of 80 rows; `stopped` runs as each row leaves. */
function mount(stopped: (index: number, body: HTMLElement) => void = () => undefined) {
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  const viewport = document.createElement("div"), body = document.createElement("tbody");
  const table = document.createElement("table"); table.append(body); viewport.append(table);
  const list = listWindow(viewport, body, 80, 1, (index, stops) => {
    stops.push(() => stopped(index, body));
    return document.createElement("tr");
  });
  return { viewport, body, list };
}
const indexes = (body: HTMLElement): number[] =>
  [...body.querySelectorAll<HTMLElement>("tr[data-index]")].map(row => Number(row.dataset["index"]));

test("a windowed list is sized from the window below the sticky bars, and keeps its cap inside a dashboard card", () => {
  const box = ":root .table-scroll.list-results.list-window";
  const height = /max-height:\s*([^;]+);/.exec(lastRule(css("client.css"), box).body)?.[1];
  expect(height).toBe("max(70dvh, calc(100dvh - var(--app-bar-height) - var(--control-panel-height, 61px) - 48px))");
  expect(lastRule(css("client.css"), ".search-panel-main:has(> .list-window)").body).toMatch(/padding-bottom:\s*0/);
  expect(lastRule(css("personal-dashboard.css"), ":root .personal-content .table-scroll.list-results.list-window").body)
    .toMatch(/max-height:\s*min\(70dvh, 760px\)/);
});

test("the first rows of a list that is not on the page yet cover the whole window", () => {
  vi.stubGlobal("innerHeight", 1400);
  const { body, list } = mount();
  expect(indexes(body)).toEqual(Array.from({ length: 40 }, (_, i) => i)); // 1400px of 40px rows, and 5 more
  list.dispose();
});

test("new rows are mounted before the old ones leave, so removing a focused row cannot move the scroll position", async () => {
  const left: boolean[] = [];
  const { viewport, body, list } = mount((index, rows) => { if (index < 10) left.push(indexes(rows).includes(60)); });
  viewport.scrollTop = 2400;
  viewport.dispatchEvent(new Event("scroll"));
  await vi.waitFor(() => expect(left).toEqual(Array(10).fill(true)));
  const shown = indexes(body);
  expect(shown).toEqual(Array.from({ length: shown.length }, (_, i) => shown[0]! + i));
  expect(shown).toContain(60);
  viewport.scrollTop = 0;
  viewport.dispatchEvent(new Event("scroll"));
  await vi.waitFor(() => expect(indexes(body)[0]).toBe(0));
  const back = indexes(body);
  expect(back).toEqual(Array.from({ length: back.length }, (_, i) => i));
  expect(back).not.toContain(60);
  list.dispose();
});

test("a record keeps its shade while the list scrolls by an odd number of rows", async () => {
  const { viewport, body, list } = mount();
  const shaded = (): number[] => [...body.querySelectorAll<HTMLElement>("tr.list-row-even")].map(row => Number(row.dataset["index"]));
  for (const [top, first] of [[0, 0], [1000, 19], [1040, 20], [1080, 21]] as const) {
    viewport.scrollTop = top;
    viewport.dispatchEvent(new Event("scroll"));
    await vi.waitFor(() => expect(indexes(body)[0]).toBe(first));
    expect(shaded()).toEqual(indexes(body).filter(index => index % 2 === 1));
  }
  list.dispose();
});
