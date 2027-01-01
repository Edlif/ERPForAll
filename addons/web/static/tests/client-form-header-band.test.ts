/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { createFieldControl } from "../src/client/fields.js";
import type { Field, Node } from "../src/client/metadata.js";
import { renderFormLayout } from "../src/client/form-layout.js";
import { actionButton } from "../src/client/dom.js";
import { RpcClient } from "../src/client/transport.js";

const css = readFileSync(resolve(process.cwd(), "..", "addons/web/static/src/client/client.css"), "utf8");
const rpc = new RpcClient(async () => { throw new Error("Unexpected RPC"); }, () => {});
const field = (name: string) => ({ kind: "field", force_save: false, field: { name }, label: name, widget: "char" });
const renderField = (node: Extract<Node, { kind: "field" }>, parent: HTMLElement): void => { const input = document.createElement("input"); input.name = node.field.name; parent.append(input); };
const renderButton = (node: { label: string }, parent: HTMLElement): HTMLButtonElement => { const control = document.createElement("button"); control.type = "button"; control.textContent = node.label; parent.append(control); return control; };
afterEach(() => { document.body.replaceChildren(); vi.unstubAllGlobals(); });

/// (partial: the smart-button box lands in the control row's host and every button carries an icon)
test("smart buttons render into the control row's host, each with an icon", () => {
  const stat = { kind: "stat_button", name: "open_lines", label: "Lines", variant: "secondary", confirm: null, invisible: null, children: [] };
  const nodes = [{ kind: "root", children: [{ kind: "sheet", children: [{ kind: "button_box", children: [stat] }] }] }] as unknown as Node[];
  const form = document.createElement("form"), smartHost = document.createElement("div");
  renderFormLayout(form, nodes, renderField, new Map(), renderButton as never, undefined, { smartHost });
  expect(form.querySelector(".form-button-box")).toBeNull();
  const button = smartHost.querySelector<HTMLElement>(":scope > .form-button-box > .form-stat-button")!;
  expect(button.querySelector(":scope > svg.erp-icon")?.getAttribute("data-icon")).toBe("layers");
});

/// (partial: the rail is a collapsed disclosure without a chatter, too)
test("the Record information rail is collapsed by default when the model has no thread", () => {
  const nodes = [{ kind: "root", children: [{ kind: "aside", children: [{ kind: "group", label: "Record information", columns: 2, colspan: 2, children: ["a", "b", "c", "d"].map(field) }] }] }] as unknown as Node[];
  const asideHost = document.createElement("aside");
  const labelled = (node: Extract<Node, { kind: "field" }>, parent: HTMLElement): void => { const label = document.createElement("label"); label.className = "field-label"; renderField(node, label); parent.append(label); };
  renderFormLayout(document.createElement("form"), nodes, labelled, new Map(), undefined, undefined, { asideHost });
  const aside = asideHost.querySelector<HTMLElement>(".form-aside")!;
  expect(aside.classList.contains("is-collapsed")).toBe(true);
  expect(aside.querySelector(".form-aside-toggle")?.textContent).toBe("Record information");
});

const radio = (options: Record<string, unknown>): Field & { widget: string; options: Record<string, unknown> } => ({ name: "format", label: "Format", kind: "selection", readonly: false, required: false, relation: null, relationField: null, selection: [["a", "A"], ["b", "B"]], widget: "radio", options });
const group = (options: Record<string, unknown>): HTMLElement => createFieldControl({ field: radio(options), value: "a", rpc, context: {}, change: vi.fn(), run: job => { void job(); } }).node.querySelector<HTMLElement>('[role="radiogroup"]')!;

/// (partial: a view that says horizontal:false keeps a column, otherwise the form lays the row out)
test("only an explicit horizontal:false marks a radio group as a column", () => {
  expect(group({}).dataset["explicitVertical"]).toBeUndefined();
  expect(group({ horizontal: false }).dataset["explicitVertical"]).toBe("");
});

const integer = (options: Record<string, unknown>): HTMLInputElement => createFieldControl({ field: { name: "year", label: "Year", kind: "integer", readonly: false, required: false, relation: null, relationField: null, selection: null, widget: "integer", options } as Field, value: 1974, rpc, context: {}, numericLocale: { decimal_point: ".", thousands_sep: ",", grouping: [3, 0] }, change: vi.fn(), run: job => { void job(); } }).node.querySelector("input")!;

/// (partial: a year is declared with the number input type; no server metadata)
test("an integer declared with type number shows no thousands separator, a plain one does", () => {
  expect(integer({ type: "number" }).value).toBe("1974");
  expect(integer({}).value).toBe("1,974");
});

/// (partial: density and affordance rules are tokens, not per-widget numbers)
test("the form stylesheet pins the 32px pitch, our radio, and hover-only edit affordances", () => {
  expect(css).toMatch(/\.record-form \{ --form-row-height: 28px; \}/);
  expect(css).toMatch(/\.record-form:not\(\.settings-form\) \.form-group-grid \{ row-gap: 4px; \}/);
  expect(css).toMatch(/\.field-radio-item input\[type="radio"\] \{[^}]*appearance: none/);
  expect(css).toMatch(/\.field-copy-clipboard:not\(:hover\):not\(:focus-within\) > button[^{]*\{ visibility: hidden; \}/);
  expect(css).toMatch(/--label: #3d4d59;/);
});

/// (partial: on a phone, tabs that do not fit leave the row for a More menu and the selected tab stays)
test("a phone's notebook row that overflows moves its last tabs into a More menu and never wraps", () => {
  vi.stubGlobal("innerWidth", 600);
  const pages = ["a", "b", "c", "d", "e"].map(name => ({ kind: "page", name, label: name.toUpperCase(), children: [field(name)] }));
  const nodes = [{ kind: "root", children: [{ kind: "sheet", children: [{ kind: "notebook", children: pages }] }] }] as unknown as Node[];
  // No layout in jsdom: a row is 100px per shown tab and 250px wide.
  const widthOf = vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (this: HTMLElement) { return this.classList.contains("form-tabs") ? [...this.querySelectorAll<HTMLElement>(".form-tab")].filter(tab => !tab.hidden).length * 100 : 0; });
  const clientOf = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) { return this.classList.contains("form-tabs") ? 250 : 0; });
  try {
    const form = document.createElement("form"); document.body.append(form);
    renderFormLayout(form, nodes, renderField, new Map());
    window.dispatchEvent(new Event("resize"));
    const shown = [...form.querySelectorAll<HTMLElement>(".form-tab")].filter(tab => !tab.hidden).map(tab => tab.textContent);
    expect(shown).toEqual(["A", "B"]);
    expect(form.querySelector<HTMLElement>(".form-tab-more")!.hidden).toBe(false);
    expect([...form.querySelectorAll<HTMLElement>(".form-tab-overflow-item")].filter(item => !item.hidden).map(item => item.textContent)).toEqual(["C", "D", "E"]);
    // Choosing a tab from the menu selects it, and it takes a place in the row.
    form.querySelectorAll<HTMLElement>(".form-tab-overflow-item")[3]!.click();
    expect(form.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("D");
    expect([...form.querySelectorAll<HTMLElement>(".form-tab")].filter(tab => !tab.hidden).map(tab => tab.textContent)).toContain("D");
  } finally { widthOf.mockRestore(); clientOf.mockRestore(); }
});

/// (partial: the tablist owns tabs only; More sits beside it and keeps focus through a fit)
test("the tab overflow lives beside the tablist and keeps focus when the row is fitted again", () => {
  vi.stubGlobal("innerWidth", 600);
  const pages = ["a", "b", "c", "d"].map(name => ({ kind: "page", name, label: name.toUpperCase(), children: [field(name)] }));
  const nodes = [{ kind: "root", children: [{ kind: "sheet", children: [{ kind: "notebook", children: pages }] }] }] as unknown as Node[];
  const widthOf = vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (this: HTMLElement) { return this.classList.contains("form-tabs") ? [...this.querySelectorAll<HTMLElement>(".form-tab")].filter(tab => !tab.hidden).length * 100 : 0; });
  const clientOf = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) { return this.classList.contains("form-tabs") ? 250 : 0; });
  try {
    const form = document.createElement("form"); document.body.append(form);
    renderFormLayout(form, nodes, renderField, new Map());
    const tablist = form.querySelector<HTMLElement>('[role="tablist"]')!;
    expect([...tablist.children].every(child => child.getAttribute("role") === "tab")).toBe(true);
    const more = form.querySelector<HTMLButtonElement>(".form-tab-more")!;
    expect(tablist.contains(more)).toBe(false);
    more.focus();
    window.dispatchEvent(new Event("resize"));
    expect(document.activeElement).toBe(more);
    expect(form.querySelectorAll(".form-tab-more")).toHaveLength(1);
    expect(form.querySelectorAll(".form-tab-overflow-menu")).toHaveLength(1);
  } finally { widthOf.mockRestore(); clientOf.mockRestore(); document.body.replaceChildren(); }
});

/// (partial: no layout in jsdom, so the rows themselves are the stylesheet's wrap rule)
test("above the phone width every tab stays in the row, which wraps instead of opening a More menu", () => {
  vi.stubGlobal("innerWidth", 600);
  const pages = ["a", "b", "c", "d", "e"].map(name => ({ kind: "page", name, label: name.toUpperCase(), children: [field(name)] }));
  const nodes = [{ kind: "root", children: [{ kind: "sheet", children: [{ kind: "notebook", children: pages }] }] }] as unknown as Node[];
  const widthOf = vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (this: HTMLElement) { return this.classList.contains("form-tabs") ? [...this.querySelectorAll<HTMLElement>(".form-tab")].filter(tab => !tab.hidden).length * 100 : 0; });
  const clientOf = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) { return this.classList.contains("form-tabs") ? 250 : 0; });
  try {
    const form = document.createElement("form"); document.body.append(form);
    renderFormLayout(form, nodes, renderField, new Map());
    const tabs = form.querySelector<HTMLElement>(".form-tabs")!, more = form.querySelector<HTMLButtonElement>(".form-tab-more")!;
    const shown = () => [...form.querySelectorAll<HTMLElement>(".form-tab")].filter(tab => !tab.hidden).map(tab => tab.textContent);
    expect(shown()).toEqual(["A", "B"]);
    expect(tabs.classList.contains("form-tabs-wrapped")).toBe(false);
    // The window grows while the More button has the focus.
    more.focus();
    vi.stubGlobal("innerWidth", 1280);
    window.dispatchEvent(new Event("resize"));
    expect(shown()).toEqual(["A", "B", "C", "D", "E"]);
    expect(more.hidden).toBe(true);
    expect(tabs.classList.contains("form-tabs-wrapped")).toBe(true);
    expect(document.activeElement?.textContent).toBe("A");
    form.querySelectorAll<HTMLElement>(".form-tab")[4]!.click();
    expect(form.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("E");
    expect(shown()).toHaveLength(5);
    expect(css).toMatch(/\.record-form:not\(\.settings-form\) \.form-tabs\.form-tabs-wrapped \{ flex-wrap: wrap; \}/);
  } finally { widthOf.mockRestore(); clientOf.mockRestore(); }
});

/// (partial: Duplicate is a built-in action with its own icon)
test("the Duplicate command carries the files icon like every other menu command", () => {
  const duplicate = actionButton("Duplicate", () => {}, "dropdown-item");
  expect(duplicate.textContent).toBe("Duplicate");
  expect(duplicate.querySelector(":scope > svg.erp-icon")?.getAttribute("data-icon")).toBe("files");
});

/// (partial: the stylesheet pins the quiet statusbar, the record menu and the shared chip rule)
test("the stylesheet pins plain statusbar stages, the dots record menu and one chip rule", () => {
  expect(css).toMatch(/\.statusbar-step\.is-passed \{ background: transparent; color: var\(--muted\); \}/);
  expect(css).toMatch(/\.record-menu-dots::before \{ top: -5px; \}/);
  expect(css).toMatch(/\.many2many-tags \.relation-chip \{ box-sizing: border-box; height: 22px;/);
  expect(css).toMatch(/\.form-tabs > \.form-tab\[hidden\] \{ display: none; \}/);
});

/// (partial: smart button overflow carries a chevron and form control panel polish rules stay pinned)
test("smart button More opener carries a chevron and control panel polish rules stay pinned", () => {
  const stats = Array.from({ length: 7 }, (_, i) => ({ kind: "stat_button", name: `stat_${i}`, label: `Stat ${i}`, variant: "secondary", confirm: null, invisible: null, children: [] }));
  const nodes = [{ kind: "root", children: [{ kind: "sheet", children: [{ kind: "button_box", children: stats }] }] }] as unknown as Node[];
  const form = document.createElement("form"), smartHost = document.createElement("div");
  const layout = renderFormLayout(form, nodes, renderField, new Map(), renderButton as never, undefined, { smartHost });
  try {
    const more = smartHost.querySelector<HTMLButtonElement>(".form-overflow-toggle");
    expect(more).not.toBeNull();
    expect(more!.querySelector("svg.erp-icon")?.getAttribute("data-icon")).toBe("chevron-down");
  } finally { layout.dispose(); }
  expect(css).toMatch(/\.control-panel-form:has\(> \.form-record-smart\) \.breadcrumb-collapsed-toggle \{[^}]*min-height: 0; height: 16px;/);
  expect(css).toMatch(/\.control-panel-form \.form-pager \{[^}]*gap: 0;/);
  expect(css).toMatch(/\.form-record-smart \.form-button-box \{[^}]*border: 1px solid var\(--line\);/);
  expect(css).toMatch(/\.field-currency-symbol \{ display: inline; padding: 0;/);
});

test("labelled section wrapping a single x2many field with matching caption removes duplicate label and keeps aria-labelledby", () => {
  const renderX2Many = (label: string) => (_node: Extract<Node, { kind: "field" }>, parent: HTMLElement): void => {
    const wrapper = document.createElement("div");
    wrapper.className = "x2many-field";
    wrapper.setAttribute("role", "group");
    const caption = document.createElement("span");
    caption.className = "x2many-caption";
    caption.id = "orig-caption";
    caption.textContent = label;
    wrapper.setAttribute("aria-labelledby", caption.id);
    wrapper.append(caption);
    parent.append(wrapper);
  };
  const sameNodes = [{ kind: "root", children: [{ kind: "sheet", children: [{ kind: "group", label: "Documents", columns: 2, colspan: 2, children: [field("managed_document_ids")] }] }] }] as unknown as Node[];
  const sameForm = document.createElement("form");
  renderFormLayout(sameForm, sameNodes, renderX2Many("Documents"), new Map());
  const title = sameForm.querySelector<HTMLElement>(".form-group-title")!;
  const x2many = sameForm.querySelector<HTMLElement>(".x2many-field")!;
  expect(title.textContent).toBe("Documents");
  expect(sameForm.querySelector(".x2many-caption")).toBeNull();
  expect(title.id).toBeTruthy();
  expect(x2many.getAttribute("aria-labelledby")).toBe(title.id);

  const diffNodes = [{ kind: "root", children: [{ kind: "sheet", children: [{ kind: "group", label: "Attachments", columns: 2, colspan: 2, children: [field("managed_document_ids")] }] }] }] as unknown as Node[];
  const diffForm = document.createElement("form");
  renderFormLayout(diffForm, diffNodes, renderX2Many("Documents"), new Map());
  expect(diffForm.querySelector(".x2many-caption")?.textContent).toBe("Documents");
});

test("smart button strip re-fits when statistic-change widens buttons past available track", () => {
  const stats = [
    { kind: "stat_button", name: "action_payments", label: "Payments", variant: "secondary", confirm: null, invisible: null, children: [] },
    { kind: "stat_button", name: "action_orders", label: "Purchase Orders", variant: "secondary", confirm: null, invisible: null, children: [] },
  ];
  const nodes = [{ kind: "root", children: [{ kind: "sheet", children: [{ kind: "button_box", children: stats }] }] }] as unknown as Node[];
  const form = document.createElement("form");
  const smartHost = document.createElement("div");
  smartHost.className = "form-record-smart";
  document.body.append(smartHost);
  let widened = false;
  const scrollSpy = vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (this: HTMLElement) {
    if (!this.classList.contains("form-button-box")) return 0;
    const direct = this.querySelectorAll(":scope > .form-stat-button").length;
    return widened ? direct * 160 : direct * 90;
  });
  const clientSpy = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
    return this.classList.contains("form-button-box") ? 200 : 0;
  });
  const rafSpy = vi.spyOn(window, "requestAnimationFrame").mockImplementation(cb => { cb(0); return 1; });
  const layout = renderFormLayout(form, nodes, renderField, new Map(), renderButton as never, undefined, { smartHost });
  try {
    const box = smartHost.querySelector<HTMLElement>(".form-button-box")!;
    expect(box.querySelectorAll(":scope > .form-stat-button")).toHaveLength(2);
    widened = true;
    box.dispatchEvent(new Event("statistic-change", { bubbles: true }));
    expect(box.querySelectorAll(":scope > .form-stat-button")).toHaveLength(1);
    expect(box.querySelector(":scope > .form-overflow-toggle")).not.toBeNull();
  } finally {
    layout.dispose();
    scrollSpy.mockRestore();
    clientSpy.mockRestore();
    rafSpy.mockRestore();
  }
});
