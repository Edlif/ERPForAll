/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { filterChoices, type Choice } from "../src/client/choice-input.js";
import { DialogService } from "../src/client/dialog-service.js";
import type { MessageServices } from "../src/client/messages.js";
import type { Field } from "../src/client/metadata.js";
import { PopoverService } from "../src/client/popover.js";
import { resolveFieldWidget, type WidgetEnvironment } from "../src/client/registry.js";
import { RpcClient } from "../src/client/transport.js";
import "../src/client/fields.js";

const FIELDS: Record<string, Record<string, unknown>> = {
  "crm.lead": {
    id: { string: "ID", type: "integer", store: true, groupable: true }, name: { string: "Lead", type: "char", store: true, groupable: true },
    partner_id: { string: "Contact", type: "many2one", relation: "res.partner", store: true, groupable: true }, score: { string: "Score", type: "float", store: true, groupable: true },
    total: { string: "Total", type: "monetary", store: false, groupable: false },
    gender: { string: "Gender", type: "selection", selection: [["m", "Male"], ["f", "Female"]], store: true, groupable: true }, won: { string: "Won", type: "boolean", store: true, groupable: true },
  },
  "res.partner": { city_id: { string: "City", type: "many2one", relation: "res.city", store: true, groupable: true }, age: { string: "Age", type: "integer", store: true, groupable: true } },
  "x.answer": { lead_id: { string: "Lead", type: "many2one", relation: "crm.lead" }, task_id: { string: "Task", type: "many2one", relation: "project.task" } },
};
const MODELS = [["crm.lead", "Lead"], ["res.partner", "Contact"], ["project.task", "Task"]];
const stops: (() => void)[] = [];
beforeEach(() => {
  // jsdom has no top layer; the popover service only needs the calls to exist.
  for (const name of ["showPopover", "hidePopover"]) Object.defineProperty(HTMLElement.prototype, name, { configurable: true, value() {} });
});
afterEach(() => {
  stops.splice(0).forEach(stop => stop()); document.body.replaceChildren(); vi.restoreAllMocks();
  for (const name of ["showPopover", "hidePopover"]) Reflect.deleteProperty(HTMLElement.prototype, name);
});
const settle = async (ms = 90) => { await new Promise(done => setTimeout(done, ms)); };

/** The context of a view as the server sends it: the expression of a dictionary of constants. */
function context(values: Record<string, unknown>): Field["options"] {
  const nodes: unknown[] = [];
  const add = (value: unknown): number => nodes.push(Array.isArray(value) ? { kind: "list", items: value.map(add) }
    : value !== null && typeof value === "object" ? { kind: "dict", items: Object.entries(value).map(([key, item]) => [add(key), add(item)]) }
    : { kind: "literal", value: { kind: typeof value === "boolean" ? "bool" : "str", value } }) - 1;
  add(values);
  return { context: { schema: 1, nodes } } as unknown as Field["options"];
}

function harness(field: Partial<Field>, values: Record<string, unknown> = {}, extra: Partial<WidgetEnvironment> = {}) {
  const calls: string[] = [];
  const rpc = new RpcClient(async (path, init) => {
    const [model, method] = String(path).split("/").slice(-2) as [string, string], args = JSON.parse(String(init?.body)) as Record<string, unknown>;
    calls.push(`${model}.${method}`);
    if (method === "erp_model_choices") return new Response(JSON.stringify(MODELS));
    if (method === "fields_get" && FIELDS[model]) return new Response(JSON.stringify(FIELDS[model]));
    if (method === "web_name_search") return new Response(JSON.stringify([{ id: 7, display_name: "Bank Syariah", bic: "BSI" }, { id: 8, display_name: "Bank Daerah", bic: false }].filter(row => row.display_name.toLowerCase().includes(String(args["name"]).toLowerCase()))));
    return new Response("{}", { status: 404 });
  }, () => {});
  const host = document.createElement("div"); document.body.append(host);
  const popovers = new PopoverService(document.body), dialogs = new DialogService(document.body);
  stops.push(() => { popovers.dispose(); dialogs.dispose(); });
  const change = vi.fn(), changeValues = vi.fn(), report = vi.fn();
  const full = { name: "target", kind: "char", label: "Target", required: false, readonly: false, selection: null, relation: null, relationField: null, ...field } as Field;
  const env = { field: full, value: values[full.name] ?? false, values, viewContext: "form", rpc, context: {}, messages: { popovers, dialogs } as unknown as MessageServices,
    change, changeValues, report, run: (job: () => Promise<void>) => { void job().catch(report); }, ...extra, fields: [full, ...(extra.fields ?? [])] } as unknown as WidgetEnvironment;
  const handle = resolveFieldWidget(full.widget!, env.viewContext ?? "form").render(env);
  host.append(handle.node); stops.push(() => handle.dispose());
  const input = host.querySelector("input")!;
  const options = () => [...document.querySelectorAll<HTMLElement>('.editor-autocomplete-list [role="option"]:not([aria-disabled])')].map(row => row.textContent);
  const pick = (label: string) => { const row = [...document.querySelectorAll<HTMLElement>('.editor-autocomplete-list [role="option"]')].find(item => item.textContent === label); if (!row) throw new Error(`No option ${label}: ${options().join(" | ")}`); row.click(); };
  const type = async (text: string) => { input.focus(); input.value = text; input.dispatchEvent(new Event("input")); await settle(); };
  return { host, input, options, pick, type, change, changeValues, report, calls };
}
const other = (name: string, extra: Partial<Field> = {}): Field => ({ name, kind: "char", label: name, required: false, readonly: false, selection: null, relation: null, relationField: null, ...extra });

test("typed words find a choice by its name or its technical name, names that start with the text first", () => {
  const choices: Choice[] = [{ value: "account.move", label: "Journal Entry" }, { value: "x", label: "The Lead" }, { value: "crm.lead", label: "Lead" }];
  expect(filterChoices(choices, "lead").map(choice => choice.value)).toEqual(["crm.lead", "x"]);
  expect(filterChoices(choices, "entry journal").map(choice => choice.value)).toEqual(["account.move"]);
  expect(filterChoices(choices, "account.move").map(choice => choice.value)).toEqual(["account.move"]);
});

test("a model is shown by its name and picked from the models the user may read", async () => {
  const f = harness({ widget: "web.model_name" }, { target: "crm.lead" });
  await settle(0); expect(f.input.value).toBe("Lead"); expect(f.input.title).toBe("crm.lead");
  await f.type("contact"); expect(f.options()).toEqual(["Contact  ·  res.partner"]);
  f.pick("Contact  ·  res.partner");
  expect(f.change).toHaveBeenCalledExactlyOnceWith("res.partner"); expect(f.input.value).toBe("Contact"); expect(f.report).not.toHaveBeenCalled();
});

test("a search left without a choice keeps the model, and a model that is gone stays visible and is marked", async () => {
  const f = harness({ widget: "web.model_name" }, { target: "crm.lead" });
  await settle(0); await f.type("cont"); f.input.dispatchEvent(new Event("blur"));
  expect(f.input.value).toBe("Lead"); expect(f.change).not.toHaveBeenCalled();
  const gone = harness({ widget: "web.model_name" }, { target: "old.model" });
  await settle(0); expect(gone.input.value).toBe("old.model"); expect(gone.host.querySelector(".choice-input-unknown")).not.toBeNull();
});

test("the cross empties an optional field; a required one has none", async () => {
  const f = harness({ widget: "web.model_name" }, { target: "crm.lead" }); await settle(0);
  f.host.querySelector<HTMLButtonElement>(".many2one-clear-btn")!.click(); expect(f.change).toHaveBeenCalledExactlyOnceWith(false);
  expect(harness({ widget: "web.model_name", required: true }, { target: "crm.lead" }).host.querySelector(".many2one-clear-btn")).toBeNull();
});

test("a field is picked from the model of the owner record and fills the type and the linked model", async () => {
  const f = harness({ widget: "web.field_name", options: context({ model_field: ["parent.model", "model"], only: "writable", fill: { kind: "type", relation: "relation" } }) }, {},
    { parentValues: { model: "crm.lead" }, fields: [other("kind", { kind: "selection", selection: [["char", "Text"], ["float", "Amount"], ["many2one", "Link"]] }), other("relation")] });
  await f.type(""); expect(f.options()).toEqual(["Contact  ·  partner_id", "Gender  ·  gender", "Lead  ·  name", "Score  ·  score", "Total  ·  total", "Won  ·  won"]);
  f.pick("Contact  ·  partner_id"); await settle(0);
  expect(f.changeValues).toHaveBeenCalledExactlyOnceWith({ target: "partner_id", kind: "many2one", relation: "res.partner" });
  await f.type("total"); f.pick("Total  ·  total"); await settle(0);
  expect(f.changeValues).toHaveBeenLastCalledWith({ target: "total", kind: "float", relation: false }); expect(f.report).not.toHaveBeenCalled();
});

test("a filled field the user may not change is left alone", async () => {
  const f = harness({ widget: "web.field_name", options: context({ model: "crm.lead", fill: { relation: "relation" } }) }, {}, { fields: [other("relation", { readonly: true })] });
  await f.type("contact"); f.pick("Contact  ·  partner_id"); await settle(0);
  expect(f.changeValues).not.toHaveBeenCalled(); expect(f.change).toHaveBeenCalledExactlyOnceWith("partner_id");
});

test("the field choices keep to the types, the stored fields and the links to the chosen model", async () => {
  const typed = harness({ widget: "web.field_name", options: context({ model: "crm.lead", types: ["float", "monetary"], only: "stored" }) });
  await typed.type(""); expect(typed.options()).toEqual(["Score  ·  score"]);
  const linked = harness({ widget: "web.field_name", options: context({ model: "x.answer", types: "many2one", comodel_field: "model" }) }, { model: "crm.lead" });
  await linked.type(""); expect(linked.options()).toEqual(["Lead  ·  lead_id"]);
});

test("without a model the picker says to choose it first and asks the server nothing", async () => {
  const f = harness({ widget: "web.field_name", options: context({ model_field: "model" }) }, { model: false });
  await f.type("x"); expect(f.report.mock.calls[0]![0]).toMatchObject({ message: "Choose the model first." }); expect(f.calls).toEqual([]);
});

test("a link opens to the fields behind it, and the stored path is shown by its names", async () => {
  const f = harness({ widget: "web.field_name", options: context({ model: "crm.lead", types: "integer", only: "groupable", follow: true }) }, { target: "partner_id.age" });
  await settle(0); expect(f.input.value).toBe("Contact › Age");
  await f.type(""); expect(f.options()).toEqual(["Contact  ›", "ID  ·  id"]);
  f.pick("Contact  ›"); await settle(0); expect(f.options()).toEqual(["Age  ·  age", "City  ›"]);
  f.pick("Age  ·  age"); expect(f.change).not.toHaveBeenCalled(); // the value it already had
});

test("a value offers the keys of a selection by name, yes and no, and still takes typed text", async () => {
  const f = harness({ widget: "web.field_value", options: context({ model: "crm.lead", field: "of" }) }, { of: "gender" });
  await f.type(""); expect(f.options()).toEqual(["Male  ·  m", "Female  ·  f"]); f.pick("Female  ·  f");
  expect(f.change).toHaveBeenCalledExactlyOnceWith("f"); expect(f.input.value).toBe("f");
  await f.type("other"); f.input.dispatchEvent(new Event("change")); expect(f.change).toHaveBeenLastCalledWith("other");
  const flag = harness({ widget: "web.field_value", options: context({ model: "crm.lead", field: "of" }) }, { of: "won" });
  await flag.type(""); expect(flag.options()).toEqual(["Yes  ·  true", "No  ·  false"]);
  const only = harness({ widget: "web.field_value", options: context({ model: "crm.lead", field: "of", types: "selection" }) }, { of: "won" });
  await only.type(""); expect(only.options()).toEqual([]);
});

test("a value can be the name of a record, which fills another field with what that record holds", async () => {
  const f = harness({ widget: "web.field_value", options: context({ relation: "res.bank", fill: { bic: "bic" } }) }, {}, { fields: [other("bic")] });
  await f.type("sya"); f.pick("Bank Syariah"); await settle(0); expect(f.changeValues).toHaveBeenCalledExactlyOnceWith({ target: "Bank Syariah", bic: "BSI" });
  await f.type("dae"); f.pick("Bank Daerah"); await settle(0); expect(f.change).toHaveBeenCalledExactlyOnceWith("Bank Daerah"); // no BIC there: the field keeps its own
});

test("lists and read-only fields show the names, and keep the stored text when nothing names it", async () => {
  const cell = harness({ widget: "web.field_name", options: context({ model_field: "parent.model" }) }, { target: "partner_id.city_id" }, { viewContext: "list", parentValues: { model: "crm.lead" } });
  await settle(0); expect(cell.host.textContent).toBe("Contact › City"); expect(cell.input).toBeNull();
  const locked = harness({ widget: "web.model_name", readonly: true }, { target: "old.model" }); await settle(0); expect(locked.host.textContent).toContain("old.model");
});

test("a misspelt setting in a view is an error, not a picker that offers everything", () => {
  expect(() => harness({ widget: "web.field_name", options: context({ modelfield: "model" }) })).toThrow("Unknown context key of target: modelfield.");
  expect(() => harness({ widget: "web.field_name", options: context({ model: "crm.lead", only: "store" }) })).toThrow("knows only 'stored', 'groupable' and 'writable'");
});
