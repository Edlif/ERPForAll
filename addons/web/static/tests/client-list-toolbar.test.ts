/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { configureClientTemplates, registerOverviewToolbarAction } from "../src/client/registry.js";
import { overviewToolbarButtons } from "../src/client/overview-toolbar.js";
import { HumanApp } from "../src/client/app.js";

const bootstrap = {
  wire_major: 1, registry_version: "r1", asset_version: "a1",
  identity: { uid: 2, name: "Operator", internal: true },
  companies: [{ id: 1, name: "Company" }], current_company_id: 1, allowed_company_ids: [1], active_company_ids: [1],
  locale: { lang: "en_US", tz: "UTC", date_format: "%m/%d/%Y", time_format: "%H:%M:%S" },
  csrf: { logout: "test-token-not-secret" },
};
const field = { kind: "field", force_save: false, field: { model: "test.note", name: "name" }, widget: "char", options: {}, modifiers: { readonly: null, required: null, invisible: null }, label: "Name" };
const description = {
  wire_major: 1, registry_version: "r1", description_version: "d1", model: "test.note",
  fields: { "test.note": { name: { type: "char", label: "Name", required: true, readonly: false, relation: null, relation_field: null, selection: null } } },
  notices: [],
  views: [
    { identity: { kind: "stored", id: 1 }, type: "form", schema_major: 1, renderer: "web.form", root: 0, nodes: [{ kind: "form", record_mode: "record", children: [1] }, field] },
    { identity: { kind: "stored", id: 2 }, type: "list", schema_major: 1, renderer: "web.list", root: 0, nodes: [{ kind: "list", children: [1] }, field] },
  ],
};

const requested: (readonly unknown[])[] = [], opened: Record<string, unknown>[] = [];
let pageContext: Record<string, unknown> | null = null;
registerOverviewToolbarAction("test.note_import", {
  model: "test.note", viewType: "list", label: "Import notes",
  offered: context => context["default_kind"] === "imported",
  request: domain => { requested.push(domain); return { xmlId: "test.action_import", viewMode: "form", domain: [], context: { default_name: "Import" } }; },
});
registerOverviewToolbarAction("test.note_plan", {
  model: "test.note", viewType: "gantt", label: "Plan notes",
  request: () => ({ xmlId: "test.action_plan", viewMode: "list", domain: [], context: {} }),
});

let app: HumanApp | undefined;
const showModalDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "showModal");
const closeDialogDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "close");
beforeEach(() => {
  // jsdom has no modal dialogs: the error dialog needs them, as in client-app.test.ts.
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value(this: HTMLDialogElement) { this.open = true; } });
  Object.defineProperty(HTMLDialogElement.prototype, "close", { configurable: true, value(this: HTMLDialogElement) { this.open = false; } });
  requested.length = 0; opened.length = 0; pageContext = null;
  configureClientTemplates([{ name: "web.HumanControlPanel", render: () => {
    const root = document.createElement("section");
    root.setAttribute("data-control-panel", "");
    for (const key of ["breadcrumbs", "search", "actions", "extension", "tools"]) {
      const node = document.createElement("div"); node.setAttribute(`data-control-${key}`, ""); root.append(node);
    }
    return root;
  } }]);
  history.replaceState(null, "", "/erp/action-20?view_type=list");
  vi.stubGlobal("fetch", vi.fn(async (path: string, init?: RequestInit) => {
    if (path.endsWith("erp_load_web_action_ref")) opened.push(JSON.parse(String(init?.body)) as Record<string, unknown>);
    const value = path.endsWith("erp_load_web_menus") ? { wire_major: 1, registry_version: "r1", roots: [10], nodes: [{ module: null, id: 10, parent_id: null, label: "Notes", action_id: 20, children: [], icon: null }] }
      : (path.endsWith("erp_load_web_action") || path.endsWith("erp_load_web_action_ref") || path.endsWith("erp_load_web_action_views"))
        ? (() => { const action = { wire_major: 1, id: 20, name: "Notes", model: "test.note", target: "current", views: [{ id: 2, type: "list" }, { id: 1, type: "form" }], domain: null, context: pageContext };
          return path.endsWith("erp_load_web_action_views") ? { action, views: description } : action; })()
      : path.endsWith("get_views") ? description
      : path.endsWith("web_search_read") ? { length: 1, records: [{ id: 5, name: "Meeting Notes" }] } : [];
    return new Response(JSON.stringify(value), { headers: { "Content-Type": "application/json" } });
  }));
});
afterEach(() => {
  if (showModalDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "showModal", showModalDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  if (closeDialogDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "close", closeDialogDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
});
afterEach(() => { app?.dispose(); app = undefined; vi.unstubAllGlobals(); vi.restoreAllMocks(); document.body.replaceChildren(); history.replaceState(null, "", "/"); });

function host(): HTMLElement {
  const root = document.createElement("div");
  for (const region of ["header", "navigation", "notice", "content"]) {
    const node = document.createElement("div"); node.setAttribute(`data-client-${region}`, ""); root.append(node);
  }
  document.body.append(root);
  return root;
}

const actionLabels = (root: HTMLElement): (string | null)[] =>
  [...root.querySelectorAll<HTMLButtonElement>("[data-control-actions] > button")].map(node => node.textContent);

test("a list offers the registered action beside New on the page whose context it accepts", async () => {
  pageContext = { schema: 1, nodes: [
    { kind: "literal", value: { kind: "str", value: "default_kind" } }, { kind: "literal", value: { kind: "str", value: "imported" } },
    { kind: "dict", items: [[0, 1]] },
  ] };
  const root = host(); app = new HumanApp(root, bootstrap); await app.start();
  await vi.waitFor(() => expect(root.textContent).toContain("Meeting Notes"));
  // the registered action sits beside New, before the pin every switchable page offers
  expect(actionLabels(root)).toEqual(["New", "Import notes", "Add to My Dashboard"]);
  [...root.querySelectorAll<HTMLButtonElement>("[data-control-actions] > button")][1]!.click();
  await vi.waitFor(() => expect(opened).toHaveLength(1));
  expect(opened[0]).toMatchObject({ xml_id: "test.action_import" });
  expect(requested).toEqual([[]]);
});

test("another page of the same model keeps New alone", async () => {
  const root = host(); app = new HumanApp(root, bootstrap); await app.start();
  await vi.waitFor(() => expect(root.textContent).toContain("Meeting Notes"));
  expect(actionLabels(root)).toEqual(["New", "Add to My Dashboard"]);
});

test("an action without a condition is offered on every page of its view type only", () => {
  const labels = (view: string): (string | null)[] =>
    overviewToolbarButtons("test.note", view, () => [], async () => {}, () => {}).map(node => node.textContent);
  expect(labels("gantt")).toEqual(["Plan notes"]);
  expect(labels("list")).toEqual([]);
});
