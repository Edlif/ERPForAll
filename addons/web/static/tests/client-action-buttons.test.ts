/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// A form button that names a server action runs it on the record, and the Print and Actions menus of a page hold what
// belongs to that page.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { actionsBesideForm, actionsOfPage } from "../src/client/bound-actions.js";
import { reportsOfPage, splitPageReports } from "../src/client/report-print.js";
import { configureClientTemplates } from "../src/client/registry.js";
import { HumanApp } from "../src/client/app.js";
import type { View } from "../src/client/metadata.js";

const bootstrap = {
  wire_major: 1, registry_version: "r1", asset_version: "a1",
  identity: { uid: 2, name: "Operator", internal: true },
  companies: [{ id: 1, name: "Company" }], current_company_id: 1, allowed_company_ids: [1], active_company_ids: [1],
  locale: { lang: "en_US", tz: "UTC", date_format: "%m/%d/%Y", time_format: "%H:%M:%S" },
  csrf: { logout: "test-token-not-secret" }
};
const modifiers = { readonly: null, required: null, invisible: null };
const details = { size: "normal", circle: false, classes: [], debounce_ms: 0, block_ui: false };
const step = (id: number, label: string) => ({ kind: "action_button", target: { kind: "action", id }, label, variant: "primary", confirm: null, modifiers, details });
const name = { kind: "field", force_save: false, field: { model: "test.note", name: "name" }, widget: "char", options: {}, modifiers, label: "Name" };
const views = {
  wire_major: 1, registry_version: "r1", description_version: "n1", model: "test.note", notices: [],
  fields: { "test.note": { name: { type: "char", label: "Name", required: true, readonly: false, relation: null, relation_field: null, selection: null } } },
  views: [
    { identity: { kind: "stored", id: 1 }, type: "form", schema_major: 1, renderer: "web.form", root: 0,
      nodes: [{ kind: "form", record_mode: "record", children: [2, 1] }, name, { kind: "header", children: [3, 4] }, step(41, "Create report"), step(21, "Other notes")] },
    { identity: { kind: "stored", id: 2 }, type: "list", schema_major: 1, renderer: "web.list", root: 0, nodes: [{ kind: "list", children: [1] }, name] }
  ]
};
const windowAction = (id: number, title: string, context: unknown = null) => ({ wire_major: 1, id, name: title, model: "test.note", target: "current", views: [{ id: 2, type: "list" }, { id: 1, type: "form" }], domain: null, context });
const bound = [{ id: 41, name: "Note: Create report" }, { id: 42, name: "Another page: Archive" }];

let app: HumanApp | undefined;
/** What the server action answers, how often it ran, and the window context of the notes page. */
let answer: unknown, runs: Record<string, unknown>[], calls: string[], context: unknown;

beforeEach(() => {
  answer = false; runs = []; calls = []; context = null;
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value(this: HTMLDialogElement) { this.open = true; } });
  Object.defineProperty(HTMLDialogElement.prototype, "close", { configurable: true, value(this: HTMLDialogElement) { this.open = false; } });
  configureClientTemplates([{ name: "web.HumanControlPanel", render: () => {
    const root = document.createElement("section");
    root.setAttribute("data-control-panel", "");
    for (const key of ["breadcrumbs", "search", "actions", "extension", "tools"]) {
      const node = document.createElement("div");
      node.setAttribute(`data-control-${key}`, "");
      root.append(node);
    }
    return root;
  } }]);
});
afterEach(() => { app?.dispose(); app = undefined; vi.restoreAllMocks(); vi.unstubAllGlobals(); document.body.replaceChildren(); history.replaceState(null, "", "/");
  Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal"); Reflect.deleteProperty(HTMLDialogElement.prototype, "close"); });

async function start(path = "/erp/action-20"): Promise<HTMLElement> {
  vi.stubGlobal("fetch", vi.fn(async (url: string, init: RequestInit) => {
    const body = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
    const call = url.split("/").slice(-2).join("/");
    calls.push(call);
    const id = (body["ids"] as number[] | undefined)?.[0];
    let value: unknown = [];
    if (call.endsWith("erp_load_web_menus")) value = { wire_major: 1, registry_version: "r1", roots: [10], nodes: [{ module: null, id: 10, parent_id: null, label: "Notes", action_id: 20, children: [], icon: null }] };
    else if (call.endsWith("erp_load_web_action_views")) value = { action: windowAction(id!, "Notes", context), views };
    else if (call.endsWith("erp_load_web_action")) value = windowAction(id!, "Other notes");
    else if (call === "test.note/get_views") value = views;
    else if (call.endsWith("erp_bound_actions")) value = bound;
    else if (call.endsWith("erp_print_reports")) value = [{ report: "test.receipt", name: "Receipt" }, { report: "test.request", name: "Request" }];
    else if (call.endsWith("erp_run")) { runs.push(body); value = answer; }
    else if (call.endsWith("erp_normalize_action_result")) {
      const result = body["result"] as Record<string, unknown>;
      value = { wire_major: 1, result: result["type"] === "ir.actions.client"
        ? { kind: "notification", message: (result["params"] as Record<string, unknown>)["message"], title: null, level: "success", then_close: false }
        : { kind: "current_window", name: result["name"], model: result["res_model"], context: {},
          views: result["res_id"] === undefined ? [{ id: null, type: "list" }, { id: null, type: "form" }] : [{ id: null, type: "form" }],
          domain: result["res_id"] === undefined ? [] : [["id", "=", result["res_id"]]], ...(result["res_id"] === undefined ? {} : { res_id: result["res_id"] }) } };
    }
    else if (call === "test.note/web_search_read") value = { length: 1, records: [{ id: 5, name: "Source" }] };
    else if (call === "test.note/web_read") value = [{ id, name: id === 5 ? "Source" : "Created report" }];
    return new Response(JSON.stringify(value), { headers: { "Content-Type": "application/json" } });
  }));
  history.replaceState(null, "", path);
  const root = document.createElement("div");
  for (const region of ["header", "navigation", "notice", "content"]) {
    const node = document.createElement("div");
    node.setAttribute(`data-client-${region}`, "");
    root.append(node);
  }
  document.body.append(root);
  app = new HumanApp(root, bootstrap);
  await app.start();
  return root;
}
const shows = (root: HTMLElement, value: string) => vi.waitFor(() => expect(root.querySelector<HTMLInputElement>('input[name="name"]')?.value).toBe(value));
async function openNote(root: HTMLElement): Promise<void> {
  root.querySelector<HTMLElement>("tbody tr[data-id='5']")!.click();
  await shows(root, "Source");
}
const headerButton = (root: HTMLElement, label: string) => [...root.querySelectorAll<HTMLButtonElement>("button")].find(button => button.textContent === label)!;
const menuItems = async (root: HTMLElement, toggle: string, item: string) => {
  const open = await vi.waitFor(() => { const found = root.querySelector<HTMLElement>(toggle); expect(found?.closest<HTMLElement>(".nav-dropdown")?.hidden).toBe(false); return found!; });
  open.click();
  return [...open.closest(".nav-dropdown")!.querySelectorAll(item)].map(node => node.textContent);
};

test("a form button that names a server action runs it on the record and opens the record it answers", async () => {
  answer = { type: "ir.actions.act_window", name: "Report", res_model: "test.note", res_id: 8 };
  const root = await start();
  await openNote(root);
  headerButton(root, "Create report").click();
  await shows(root, "Created report");
  expect(runs).toHaveLength(1);
  expect(runs[0]).toMatchObject({ action_id: 41, res_model: "test.note", res_ids: [5] });
  expect(calls).not.toContain("ir.actions.act_window/erp_load_web_action");
});

test("a server action that only changed the record shows its message and reads the record again", async () => {
  answer = { type: "ir.actions.client", tag: "display_notification", params: { message: "Approved." } };
  const root = await start();
  await openNote(root);
  const reads = calls.filter(call => call === "test.note/web_read").length;
  headerButton(root, "Create report").click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("Approved."));
  await vi.waitFor(() => expect(calls.filter(call => call === "test.note/web_read")).toHaveLength(reads + 1));
  expect(runs).toHaveLength(1);
});

test("a button that names a window action still opens it", async () => {
  const root = await start();
  await openNote(root);
  headerButton(root, "Other notes").click();
  await vi.waitFor(() => expect(calls).toContain("ir.actions.act_window/erp_load_web_action"));
  expect(runs).toEqual([]);
});

test("the Actions menu of the form leaves out what the form has as a button, and that of the list holds only it", async () => {
  const root = await start();
  root.querySelector<HTMLInputElement>(".list-row-select")!.click();
  expect(await menuItems(root, ".bound-actions-toggle-btn", ".bound-action-btn")).toEqual(["Note: Create report"]);
  await openNote(root);
  expect(await menuItems(root, ".form-record-menus .bound-actions-toggle-btn", ".bound-action-btn")).toEqual(["Another page: Archive"]);
});

test("a page that names its reports prints only those", async () => {
  // {'print_reports': ['test.receipt']}, as the server sends an action context
  context = { schema: 1, nodes: [{ kind: "literal", value: { kind: "str", value: "print_reports" } }, { kind: "literal", value: { kind: "str", value: "test.receipt" } }, { kind: "list", items: [1] }, { kind: "dict", items: [[0, 2]] }] };
  const root = await start();
  await openNote(root);
  expect(await menuItems(root, ".form-record-menus .print-toggle-btn:not(.bound-actions-toggle-btn)", ".dropdown-item")).toEqual(["Receipt"]);
});

test("without a naming page every action and report is offered", () => {
  const form = { type: "form", mode: "record", nodes: [{ kind: "button", target: { kind: "action", id: 7 } }], fields: [] } as unknown as View;
  expect(actionsOfPage(bound, undefined)).toEqual(bound);
  expect(actionsOfPage(bound, form)).toEqual(bound);
  expect(actionsBesideForm(bound, form)).toEqual(bound);
  const designed = { report: "layout.3", name: "My layout", render: async () => {} };
  expect(reportsOfPage([{ report: "test.receipt", name: "Receipt" }, designed], [])).toEqual([designed]);
  expect(splitPageReports({ default_kind: "in" })).toEqual({ context: { default_kind: "in" }, reports: undefined });
  expect(splitPageReports({ default_kind: "in", print_reports: ["test.receipt"] })).toEqual({ context: { default_kind: "in" }, reports: ["test.receipt"] });
  expect(() => splitPageReports({ print_reports: "test.receipt" })).toThrow("must be a list of report names");
});
