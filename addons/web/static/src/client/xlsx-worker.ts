/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { readWorkbook } from "./xlsx-parser.js";

// This one-shot worker has no network inputs. Do not propagate XML diagnostics or document contents on error.
self.onmessage = async ({ data }: MessageEvent<{ bytes: ArrayBuffer; sheet?: string }>) => {
  try {
    self.postMessage(await readWorkbook(new Uint8Array(data.bytes), data.sheet));
  } catch (error) {
    const kind = error instanceof Error ? error.message : "";
    self.postMessage(kind === "limit" || kind === "unsupported" ? kind : "invalid");
  }
};
