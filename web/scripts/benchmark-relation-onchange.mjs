#!/usr/bin/env node
/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// From web/: node scripts/benchmark-relation-onchange.mjs [line count] [baseline git revision]
// CHROME_BIN may point to a locally installed Chrome instead of Playwright's Chromium.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { chromium } from "playwright";

const count = Number(process.argv[2] ?? 5000);
assert.ok(Number.isSafeInteger(count) && count > 0);
const root = fileURLToPath(new URL("../../", import.meta.url));
const relative = "addons/web/static/src/client/record.ts";
const entry = resolve(root, relative);
const sources = new Map([["current", { entryPoints: [entry] }]]);
if (process.argv[3]) {
  const git = args => execFileSync("git", args, { cwd: root, encoding: "utf8" });
  const revision = git(["rev-parse", "--verify", "--end-of-options", process.argv[3] + "^{commit}"]).trim();
  const contents = git(["show", revision + ":" + relative]);
  sources.set("baseline", { stdin: { contents, loader: "ts", resolveDir: dirname(entry) } });
}
const browser = await chromium.launch({
  headless: true,
  ...(process.env.CHROME_BIN ? { executablePath: process.env.CHROME_BIN } : {}),
});
try {
  const page = await browser.newPage();
  for (const [name, source] of sources) {
    const bundled = await build({
      ...source, bundle: true, format: "iife", globalName: name, write: false, target: "es2022",
    });
    await page.addScriptTag({ content: bundled.outputFiles[0].text });
  }
  const results = await page.evaluate(({ count, names }) => {
    const fields = [{ name: "line_ids", kind: "one2many" }];
    const rows = Array.from({ length: count }, (_, i) => ({ id: i + 1, amount: 1 }));
    const linked = { line_ids: rows.map(row => [4, row.id, row]) };
    const changed = { line_ids: [...rows].reverse().map(row => [1, row.id, { amount: 2 }]) };
    const result = {};
    for (const [operation, initial, commands, amount] of [
      ["project_new_links", {}, linked, 1],
      ["update_existing_lines", { line_ids: rows }, changed, 2],
    ]) {
      const samples = new Map(names.map(name => [name, []]));
      for (let pass = 0; pass < 13; pass++) {
        for (const name of pass % 2 ? [...names].reverse() : names) {
          const start = performance.now();
          const actual = globalThis[name].applyOnchangeUpdate(fields, initial, commands, false).values.line_ids;
          const elapsed = performance.now() - start;
          if (actual.length !== count || actual.some((line, i) => line.id !== i + 1 || line.amount !== amount)) {
            throw new Error("Incorrect relation command result");
          }
          if (pass >= 4) samples.get(name).push(elapsed);
        }
      }
      result[operation] = {};
      for (const [name, times] of samples) {
        times.sort((a, b) => a - b);
        result[operation][name] = { median_ms: times[4], samples_ms: times };
      }
    }
    return result;
  }, { count, names: [...sources.keys()] });
  console.log(JSON.stringify({ browser: browser.version(), lines: count, ...results }));
} finally {
  await browser.close();
}
