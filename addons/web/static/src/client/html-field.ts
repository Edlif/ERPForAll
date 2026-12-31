/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { el } from "./dom.js";
import { createHtmlEditor, type HtmlEditorHandle } from "./html-editor.js";
import { admitHtml, htmlEditorLimits, previewHtml } from "./html-editor-document.js";
import type { MessageServices } from "./messages.js";
import type { Field } from "./metadata.js";
import type { WidgetEnvironment, WidgetHandle } from "./registry.js";
import { ClientError } from "./transport.js";

function source(value: unknown, field: Field): string {
  if (value === false || value === null || value === undefined) return "";
  if (typeof value !== "string") throw new ClientError("validation", `Html field ${field.label} must contain text.`);
  return value;
}

/** Form HTML field adapter over the merged HTML editor. RecordForm owns draft, validation and commit lifecycle. */
export function renderHtmlField(env: WidgetEnvironment): WidgetHandle {
  if (env.viewContext === "list") return renderListHtmlField(env);
  let field = env.field;
  let dead = false;
  if (field.kind !== "html") throw new ClientError("validation", "The html widget requires an html field.");
  if (!env.draft) throw new ClientError("validation", "Html fields require the RecordForm draft lifecycle.");
  const draft = env.draft;
  let validating = false;
  const initial = source(env.value, field);

  // The editor opens link popovers and dialogs and reports its own failures: a host that gives neither cannot host it.
  if (!env.messages) throw new ClientError("unsupported", "The html widget requires the host message services (popovers and dialogs).");
  if (typeof env.report !== "function") throw new ClientError("unsupported", "The html widget requires an error reporter from its host.");
  const messages: Pick<MessageServices, "popovers" | "dialogs"> = env.messages;

  const node = el("div", undefined, "field-label html-field");
  const limits = htmlEditorLimits();
  let editor: HtmlEditorHandle | undefined;
  let preview: HTMLElement | undefined;
  let presented: string | undefined;
  let disabled = false;

  function makeEditor(value: string): HtmlEditorHandle {
    return createHtmlEditor({
      environment: { messages, report: env.report, ...(env.signal ? { signal: env.signal } : {}) },
      label: field.label, value, readonly: field.readonly, required: field.required, disabled,
      ...(env.attachImages ? { attachImages: env.attachImages } : {}),
      change: html => {
        if (dead) return;
        presented = html;
        draft.stage(html === "" ? false : html);
        if (validating) editor?.setInvalid(field.required && !field.readonly && html === "" ? `${field.label} is required.` : "");
      },
    });
  }

  function update(text: string): void {
    if (presented !== text) {
      try {
        if (editor) editor.setValue(text);
        else {
          editor = makeEditor(text);
          node.replaceChildren(editor.node);
          preview = undefined;
        }
      } catch (error) {
        if (!(error instanceof ClientError) || error.kind !== "unsupported") throw error;
        const fragment = previewHtml(document, text, limits);
        editor?.dispose();
        editor = undefined;
        preview = el("section", undefined, "html-field-preview");
        preview.setAttribute("aria-label", field.label);
        preview.tabIndex = disabled ? -1 : 0;
        preview.append(fragment);
        const note = el("p", "This formatting is available in read-only view.", "html-field-preview-note");
        node.replaceChildren(preview, note);
      }
      presented = text;
    }
    editor?.setReadonly(field.readonly);
    editor?.setRequired(field.required);
    node.classList.toggle("field-readonly", field.readonly || !!preview);
  }
  update(initial);

  const onFocusOut = (event: FocusEvent): void => {
    if (dead || !editor || (event.relatedTarget instanceof Node && node.contains(event.relatedTarget))) return;
    draft.commit();
  };
  node.addEventListener("focusout", onFocusOut);

  return {
    node,
    dispose: () => {
      if (dead) return;
      dead = true;
      node.removeEventListener("focusout", onFocusOut);
      editor?.dispose();
    },
    draft: {
      admit: value => {
        const text = source(value, field);
        if (text === presented) return;
        try {
          admitHtml(document, text, limits, "initial");
        } catch (error) {
          if (!(error instanceof ClientError) || error.kind !== "unsupported") throw error;
          previewHtml(document, text, limits);
        }
      },
      flush: () => { editor?.exportHtml(); },
      update: (value, next) => { field = next; update(source(value, field)); },
      validate: () => {
        validating = true;
        if (!editor) return true;
        const invalid = field.required && !field.readonly && editor.exportHtml() === "";
        editor.setInvalid(invalid ? `${field.label} is required.` : "");
        return !invalid;
      },
      focus: () => { if (editor) editor.focus(); else preview?.focus(); },
      setDisabled: value => {
        disabled = value;
        editor?.setDisabled(value);
        if (preview) preview.tabIndex = value ? -1 : 0;
      },
    },
  };
}

/** Extract readable text in an inert template. None of the parsed nodes enter the live document. */
export function htmlFieldText(value: string): string {
  const template = document.createElement("template");
  template.innerHTML = value;
  template.content.querySelectorAll("script,style").forEach(node => node.remove());
  for (const block of template.content.querySelectorAll("p,div,li,br,h1,h2,h3,h4,h5,h6")) block.after(" ");
  return (template.content.textContent ?? "").replace(/\s+/g, " ").trim();
}

/** List cells have no RecordForm draft lifecycle: they display safe read-only plain text. */
export function renderListHtmlField(env: WidgetEnvironment): WidgetHandle {
  const value = env.value;
  if (value !== false && value !== null && value !== undefined && typeof value !== "string") {
    throw new ClientError("server", `Html field ${env.field.label} must contain text.`);
  }
  const text = typeof value === "string" && value !== "" ? htmlFieldText(value) : "";
  const node = el("span", text, "field-read-value list-html");
  node.setAttribute("aria-label", env.field.label);
  return { node, dispose: () => {} };
}
