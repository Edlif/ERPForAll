/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { el } from "./dom.js";
import { ClientError, type RpcClient } from "./transport.js";
import { MAX_COLUMNS, MAX_ROWS, MAX_TEXT, XLSX_BYTES, XLSX_MIME, type PreviewResult, type SheetPreview } from "./xlsx-preview.js";

declare const ERP_XLSX_WORKER: string;

/** The worker receives only bytes already authorized by the attachment route. Terminate it even on a stalled parser. */
async function preview(bytes: ArrayBuffer, sheet: string | undefined, signal: AbortSignal): Promise<SheetPreview> {
  signal.throwIfAborted();
  if (typeof Worker !== "function" || typeof ERP_XLSX_WORKER !== "string") {
    throw new ClientError("unsupported", "This browser cannot open an isolated workbook preview.");
  }
  const url = URL.createObjectURL(new Blob([ERP_XLSX_WORKER], { type: "text/javascript" }));
  let worker: Worker;
  try { worker = new Worker(url); } finally { URL.revokeObjectURL(url); }
  let timeout: ReturnType<typeof setTimeout>, abort: () => void;
  return new Promise<SheetPreview>((resolve, reject) => {
    const fail = (message: string): void => reject(new ClientError("validation", message));
    abort = () => reject(signal.reason);
    timeout = setTimeout(() => fail("The workbook took too long to preview."), 5000);
    signal.addEventListener("abort", abort, { once: true });
    worker.onerror = event => { event.preventDefault(); fail("The workbook reader could not start."); };
    worker.onmessage = ({ data }: MessageEvent<PreviewResult>) => {
      if (data === "limit") fail("This workbook exceeds the preview limits.");
      else if (data === "unsupported") fail("This workbook contains unsupported features or is protected.");
      else if (data === "invalid") fail("This file is not a readable XLSX workbook.");
      else resolve(data);
    };
    worker.postMessage({ bytes, sheet }, [bytes]);
  }).finally(() => {
    clearTimeout(timeout);
    signal.removeEventListener("abort", abort);
    worker.terminate();
  });
}

function grid(sheet: SheetPreview): HTMLElement {
  if (!sheet.columns) return el("p", "No cells in the preview area.");
  const table = el("table", undefined, "document-viewer-sheet");
  table.setAttribute("aria-label", sheet.selected);
  const headings = table.createTHead().insertRow();
  for (let c = 0; c <= sheet.columns; c++) {
    const label = el("th", c ? String.fromCharCode(64 + c) : "Row");
    label.scope = "col";
    headings.append(label);
  }
  const body = table.createTBody();
  sheet.rows.forEach((values, index) => {
    const row = body.insertRow(), label = el("th", String(index + 1));
    label.scope = "row";
    row.append(label);
    for (let c = 0; c < sheet.columns; c++) row.insertCell().textContent = values[c] ?? "";
  });
  return table;
}

/** Switching sheets always rechecks access and drops the previous cells before fetching. */
export function showWorkbook(
  rpc: RpcClient, url: string, mime: string | undefined, signal: AbortSignal,
  controls: HTMLElement, column: HTMLElement, stage: HTMLElement, status: HTMLElement,
  fail: (error: ClientError) => void,
): void {
  const selector = el("select"), label = el("label", "Sheet "), note = el("span");
  selector.autocomplete = "off";
  note.setAttribute("role", "status");
  label.append(selector);
  controls.replaceChildren(label, note);
  let pending: AbortController | undefined;
  const load = async (name?: string): Promise<void> => {
    pending?.abort();
    const request = pending = new AbortController();
    const cancelled = AbortSignal.any([signal, request.signal]);
    column.replaceChildren();
    note.textContent = "";
    stage.scrollTop = stage.scrollLeft = 0;
    status.hidden = false;
    try {
      const file = await rpc.getFile(url, mime ?? XLSX_MIME, { signal: cancelled, maxBytes: XLSX_BYTES });
      cancelled.throwIfAborted();
      const sheet = await preview(await file.blob.arrayBuffer(), name, cancelled);
      if (cancelled.aborted) return;
      selector.replaceChildren(...sheet.names.map(s => new Option(s, s, false, s === sheet.selected)));
      note.textContent = [
        sheet.truncated ? "Preview truncated." : "Read-only preview.",
        `Up to ${MAX_ROWS} rows, ${MAX_COLUMNS} columns and ${MAX_TEXT} characters per cell. Raw values without formatting.`,
        sheet.formulas ? "Formulas show saved results only and may be out of date." : "",
      ].join(" ").trim();
      column.append(grid(sheet));
      controls.hidden = false;
      status.hidden = true;
    } catch (error) {
      if (cancelled.aborted) return;
      controls.hidden = true;
      controls.replaceChildren();
      fail(error instanceof ClientError ? error : new ClientError("server", "Could not read the workbook. Try again or download it."));
    }
  };
  selector.addEventListener("change", () => void load(selector.value));
  void load();
}
