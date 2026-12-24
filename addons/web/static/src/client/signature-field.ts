/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button, el } from "./dom.js";
import type { Field } from "./metadata.js";
import { registerFieldWidget, type WidgetEnvironment, type WidgetHandle } from "./registry.js";
import { signatureDataUrlBytes } from "./signature-image.js";
import { createSignaturePad, type SignaturePadHandle } from "./signature-pad.js";
import { registerTranslations, t } from "./translate.js";
import { ClientError } from "./transport.js";

registerTranslations("id", {
  "Not signed yet.": "Belum ditandatangani.",
  "The stored signature is not a PNG or JPEG image.": "Tanda tangan yang tersimpan bukan gambar PNG atau JPEG.",
  "Signature: {field}": "Tanda tangan: {field}",
  "Sign": "Tanda tangani", "Sign again": "Tanda tangani ulang", "Remove signature": "Hapus tanda tangan",
  "Done": "Selesai", "Cancel": "Batal", "Signed": "Sudah",
  "{field} is required.": "{field} wajib diisi.",
  "Wait for the signature image, or correct it, before saving.": "Tunggu atau betulkan dulu gambar tanda tangannya sebelum disimpan.",
  "Signature input mode": "Cara tanda tangan", "Type name": "Ketik nama", "Draw": "Gambar", "Upload": "Unggah",
  "Signature": "Tanda tangan", "Name": "Nama", "Signature name": "Nama penanda tangan", "Signature font": "Huruf tanda tangan",
  "Image (PNG or JPEG, up to 2 MiB)": "Gambar (PNG atau JPEG, maksimal 2 MiB)", "Upload a signature image": "Unggah gambar tanda tangan",
  "Signature preview. Type a name or upload an image instead of drawing.": "Pratinjau tanda tangan. Bisa juga ketik nama atau unggah gambar.",
  "Clear signature": "Bersihkan", "Loading signature image…": "Memuat gambar tanda tangan…",
  "Signature image is invalid.": "Gambar tanda tangan tidak valid.", "Signature is empty.": "Tanda tangan masih kosong.",
  "Signature is ready.": "Tanda tangan siap.",
});

function source(value: unknown, field: Field): string {
  if (value === false || value === null || value === undefined) return "";
  if (typeof value !== "string") throw new ClientError("validation", `Signature field ${field.label} must contain text.`);
  return value;
}

function picture(value: string, field: Field): HTMLElement {
  if (!value) return el("span", t("Not signed yet."), "signature-field-note");
  try {
    signatureDataUrlBytes(value);
  } catch (error) {
    if (!(error instanceof ClientError)) throw error;
    return el("span", t("The stored signature is not a PNG or JPEG image."), "signature-field-note");
  }
  const image = el("img", undefined, "signature-field-image");
  image.src = value;
  image.alt = t("Signature: {field}", { field: field.label });
  return image;
}

/** `web.signature`: a text field that holds a signature picture as a data URL. It records a picture, not who signed. */
export function renderSignatureField(env: WidgetEnvironment): WidgetHandle {
  if (!env.draft) throw new ClientError("validation", "Signature fields require the RecordForm draft lifecycle.");
  const draft = env.draft;
  let field = env.field, value = source(env.value, field), before = value, message = "";
  let pad: SignaturePadHandle | undefined, dead = false;
  const node = el("div", undefined, "signature-field");

  const stage = (next: string): void => {
    if (next === value) return;
    const previous = value;
    // Set first: the form echoes a staged value back through update() before stage() returns.
    value = next;
    try { draft.stage(next === "" ? false : next); } catch (error) { value = previous; throw error; }
    message = "";
  };
  const close = (): void => { pad?.dispose(); pad = undefined; };
  const guarded = (job: () => void): void => { try { job(); } catch (error) { env.report(error); } };

  const open = (): void => {
    before = value;
    const current = createSignaturePad({
      label: field.label, mode: "draw", report: env.report, ...(env.signal ? { signal: env.signal } : {}),
      change: state => {
        if (dead || pad !== current || state.pending || state.invalid) return;
        // An empty pad keeps the signature there was; removing one is its own button.
        stage(state.empty ? before : current.exportPng() ?? before);
      },
    });
    pad = current;
    draw();
    current.canvas.scrollIntoView?.({ block: "nearest" });
  };

  function draw(): void {
    const content: HTMLElement[] = [];
    if (pad) {
      const actions = el("div", undefined, "signature-field-actions");
      actions.append(
        button(t("Done"), () => guarded(() => { close(); draw(); draft.commit(); })),
        button(t("Cancel"), () => guarded(() => { stage(before); close(); draw(); draft.commit(); })),
      );
      content.push(pad.node, actions);
    } else {
      content.push(el("span", field.label, "signature-field-label"), picture(value, field));
      if (!field.readonly) {
        const actions = el("div", undefined, "signature-field-actions");
        actions.append(button(value ? t("Sign again") : t("Sign"), () => guarded(open)));
        if (value) actions.append(button(t("Remove signature"), () => guarded(() => { stage(""); draw(); draft.commit(); })));
        content.push(actions);
      }
    }
    if (message) {
      const alert = el("p", message, "signature-error");
      alert.setAttribute("role", "alert");
      content.push(alert);
    }
    // The open pad keeps its place in the page: moving a canvas under the pen would end the stroke.
    if (pad && node.firstElementChild === pad.node) {
      while (node.lastElementChild !== pad.node) node.lastElementChild!.remove();
      node.append(...content.slice(1));
    } else node.replaceChildren(...content);
  }

  draw();
  return {
    node,
    dispose: () => { if (dead) return; dead = true; close(); },
    draft: {
      admit: next => { source(next, field); },
      flush: () => { /* Every finished stroke is staged already. */ },
      update: (next, occurrence) => {
        const incoming = source(next, occurrence);
        const same = incoming === value && occurrence.readonly === field.readonly && occurrence.label === field.label;
        field = occurrence;
        if (same) return;
        if (incoming !== value || field.readonly) { value = incoming; message = ""; close(); }
        draw();
      },
      validate: () => {
        const state = pad?.state();
        message = state?.pending || state?.invalid ? t("Wait for the signature image, or correct it, before saving.")
          : field.required && !field.readonly && !value ? t("{field} is required.", { field: field.label }) : "";
        draw();
        return message === "";
      },
      focus: () => { node.querySelector("button")?.focus(); },
      setDisabled: disabled => { node.toggleAttribute("inert", disabled); },
    },
  };
}

const signedCell = (env: WidgetEnvironment): WidgetHandle => {
  const node = el("span", source(env.value, env.field) ? t("Signed") : "", "field-read-value");
  node.setAttribute("aria-label", env.field.label);
  return { node, dispose: () => {} };
};
registerFieldWidget("web.signature", { kinds: ["text"], render: renderSignatureField });
// Lists and cards have no draft lifecycle: they say that there is a signature.
registerFieldWidget("list.web.signature", { kinds: ["text"], render: signedCell });
registerFieldWidget("card.web.signature", { kinds: ["text"], render: signedCell });
