/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Field, View } from "../src/client/metadata.js";
import { RecordForm } from "../src/client/record-form.js";
import { RecordState } from "../src/client/record.js";
import { fieldWidgets, type WidgetEnvironment } from "../src/client/registry.js";
import { setClientLanguage } from "../src/client/translate.js";
import { RpcClient } from "../src/client/transport.js";
import "../src/client/fields.js";

/** A PNG header, one empty IDAT and IEND: what the pad admits before a browser decodes it. `mark` tells two apart. */
function png(mark: number): string {
  const bytes = new Uint8Array(58), view = new DataView(bytes.buffer);
  bytes.set([137, 80, 78, 71, 13, 10, 26, 10]); view.setUint32(8, 13); bytes.set([73, 72, 68, 82], 12);
  view.setUint32(16, 2); view.setUint32(20, 1); bytes[24] = 8; bytes[25] = 6; bytes[29] = mark;
  view.setUint32(33, 1); bytes.set([73, 68, 65, 84], 37); view.setUint32(46, 0); bytes.set([73, 69, 78, 68], 50);
  return `data:image/png;base64,${btoa(String.fromCharCode(...bytes))}`;
}
const OLD = png(1), DRAWN = png(2);
const disposers: (() => void)[] = [];
beforeEach(() => {
  const context = Object.fromEntries(["clearRect", "fillText", "beginPath", "moveTo", "lineTo", "stroke", "arc", "fill", "drawImage"].map(name => [name, vi.fn()]));
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(() => ({ ...context, measureText: () => ({ width: 100 }) }) as unknown as CanvasRenderingContext2D);
  vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockReturnValue(DRAWN);
});
afterEach(() => { setClientLanguage("en_US"); disposers.splice(0).forEach(stop => stop()); document.body.replaceChildren(); vi.restoreAllMocks(); });

async function fixture(stored: string | false, extra: Partial<Field> = {}) {
  const field: Field = { name: "signature", kind: "text", label: "Recipient", required: false, readonly: false, selection: null, relation: null, relationField: null, ...extra };
  const saved: unknown[] = [];
  let value: unknown = stored;
  const rpc = new RpcClient(async (path, init) => {
    const method = String(path).split("/").at(-1)!, args = JSON.parse(String(init?.body)) as Record<string, unknown>;
    if (method === "onchange") return new Response(JSON.stringify({ value: {} }));
    if (method === "web_save") { value = (args["vals"] as Record<string, unknown>)["signature"]; saved.push(value); }
    return new Response(JSON.stringify([{ id: 1, signature: value }]));
  }, () => {});
  const state = new RecordState(rpc, "test.paper", [field], {}); await state.load(1);
  const form = document.createElement("form"); document.body.append(form);
  const view: View = { type: "form", mode: "record", identity: { kind: "stored", id: 1 }, fields: [field], nodes: [{ kind: "root", children: [{ kind: "field", field, label: field.label, widget: "web.signature" }] }] } as View;
  const report = vi.fn();
  const surface = new RecordForm({ form, state, view, rpc, context: {}, report, run: job => { void job().catch(report); },
    stage: (name, next) => state.change(name, next), commit: async name => { await state.onchange(name); surface.render(); },
    openRecord: async () => {}, change: (name, next) => state.change(name, next), button: () => {} });
  disposers.push(() => surface.dispose()); surface.render();
  const press = (label: string) => {
    const found = [...form.querySelectorAll("button")].find(item => item.textContent === label);
    if (!found) throw new Error(`No button ${label}: ${form.textContent}`);
    found.click();
  };
  const stroke = () => {
    const canvas = form.querySelector("canvas")!;
    vi.spyOn(canvas, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, width: 400, height: 100, bottom: 100, right: 400, x: 0, y: 0, toJSON: () => ({}) });
    for (const type of ["pointerdown", "pointermove", "pointerup"]) {
      const event = new MouseEvent(type, { clientX: 20, clientY: 20, bubbles: true });
      Object.defineProperty(event, "pointerId", { value: 1 }); canvas.dispatchEvent(event);
    }
  };
  const image = () => form.querySelector<HTMLImageElement>("img.signature-field-image")?.src ?? null;
  return { form, state, surface, report, press, stroke, image, saved };
}

test("a stored signature is shown as its picture, and an unsigned field says so", async () => {
  const f = await fixture(OLD); expect(f.image()).toBe(OLD); expect(f.form.querySelector("img")!.alt).toBe("Signature: Recipient");
  expect((await fixture(false)).form.textContent).toContain("Not signed yet.");
  const odd = await fixture("iVBORw0KGgo="); expect(odd.image()).toBeNull(); expect(odd.form.textContent).toContain("not a PNG or JPEG image");
});

test("a drawn signature is in the draft after the stroke, so Save keeps it without Done", async () => {
  const f = await fixture(false); f.press("Sign"); f.stroke();
  expect(f.state.values["signature"]).toBe(DRAWN); expect(f.state.dirty).toBe(true);
  const canvas = f.form.querySelector("canvas");
  f.surface.render(); expect(f.form.querySelector("canvas")).toBe(canvas);
  await f.state.save();
  expect(f.saved).toEqual([DRAWN]); expect(f.form.querySelector("canvas")).toBeNull(); expect(f.image()).toBe(DRAWN);
  expect(f.report).not.toHaveBeenCalled();
});

test("cancel and an emptied pad keep the signature there was, only Remove takes it away", async () => {
  const f = await fixture(OLD); f.press("Sign again"); f.stroke(); expect(f.state.values["signature"]).toBe(DRAWN);
  f.press("Clear signature"); expect(f.state.values["signature"]).toBe(OLD);
  f.stroke(); f.press("Cancel"); expect(f.state.values["signature"]).toBe(OLD); expect(f.image()).toBe(OLD);
  f.press("Remove signature"); expect(f.state.values["signature"]).toBe(false); expect(f.form.textContent).toContain("Not signed yet.");
  expect(f.report).not.toHaveBeenCalled();
});

test("a readonly field has no way to sign, and a required one refuses an empty save", async () => {
  const locked = await fixture(OLD, { readonly: true }); expect(locked.image()).toBe(OLD); expect(locked.form.querySelector("button")).toBeNull();
  const f = await fixture(false, { required: true }); expect(f.surface.valid()).toBe(false);
  expect(f.form.querySelector('.signature-field [role="alert"]')!.textContent).toBe("Recipient is required.");
  f.press("Sign"); f.stroke(); expect(f.surface.valid()).toBe(true); expect(f.form.querySelector('.signature-field > [role="alert"]')).toBeNull();
});

test("lists say that there is a signature, and the texts are Indonesian for an Indonesian user", async () => {
  const cell = (value: unknown) => fieldWidgets.get("list.web.signature").render({ field: { label: "Recipient" }, value } as unknown as WidgetEnvironment).node.textContent;
  expect([cell(OLD), cell(false)]).toEqual(["Signed", ""]);
  setClientLanguage("id_ID");
  const f = await fixture(false); expect(f.form.textContent).toContain("Belum ditandatangani."); f.press("Tanda tangani");
  expect([...f.form.querySelectorAll("button")].map(item => item.textContent)).toEqual(["Ketik nama", "Gambar", "Unggah", "Bersihkan", "Selesai", "Batal"]);
});
