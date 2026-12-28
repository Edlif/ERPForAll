/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// The web client is shipped as one script. Embed the isolated reader as a trusted build-time constant.
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

export async function xlsxWorker() {
  const entry = fileURLToPath(new URL("../../addons/web/static/src/client/xlsx-worker.ts", import.meta.url));
  const bundle = await build({
    entryPoints: [entry], bundle: true, write: false, format: "iife", platform: "browser", target: "es2023", minify: true,
  });
  return { ERP_XLSX_WORKER: JSON.stringify(bundle.outputFiles[0].text) };
}
