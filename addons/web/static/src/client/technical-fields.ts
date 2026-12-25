/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
/** Text fields that name a model, a field of a model or a value of such a field, shown as searchable choices by their
 *  names. The record keeps the technical name, so rules, exports and installed data stay as they are; an installed
 *  value that no longer exists stays visible and is marked.
 *
 *  `web.model_name` takes no settings. The other two read them from the constant `context` of the field in the view.
 *  Settings that name a field take one name or several to try in turn; `parent.` is the record that owns the line.
 *  - `model_field`: the field that names the model; `model` names a fixed model instead.
 *  - `web.field_name`: `types` are the field types offered, `comodel_field` offers only links to the model named
 *    there, `only` narrows them to the `'stored'`, the `'groupable'` or the `'writable'` ones (without id, created by …),
 *    `follow` lets the user go through a link to a field behind it, and `fill` sets other fields of the form from the
 *    chosen field, each to its `'type'` or its `'relation'`. A cell edited in its row sets one value only, so it
 *    fills nothing.
 *  - `web.field_value`: `field` names the field the value is for, `types` limits the suggestions to those field types,
 *    `relation_field` is a field that names a linked model and `relation` a fixed one: the names of its records are
 *    suggested. `fill` then sets other fields of the form from the chosen record, each from the record's field named.
 */
import { createChoiceInput, type Choice } from "./choice-input.js";
import { el } from "./dom.js";
import { constantContext } from "./field-relations.js";
import { fieldShell } from "./field-shell.js";
import type { Field } from "./metadata.js";
import { array, object, text } from "./metadata.js";
import { registerFieldWidget, type WidgetEnvironment, type WidgetHandle } from "./registry.js";
import { registerTranslations, t } from "./translate.js";
import { ClientError, type RpcClient } from "./transport.js";

registerTranslations("id", {
  "Search a model by name": "Cari model berdasarkan nama",
  "Choose the model first": "Pilih modelnya dulu",
  "Choose a field": "Pilih field",
  "Choose or type a value": "Pilih atau ketik nilai",
  "Yes": "Ya",
  "No": "Tidak",
});

export interface FieldInfo {
  label: string; type: string; relation: string | null; selection: readonly (readonly [string, string])[] | null;
  /** The field has a column, so it can be filtered and added up. */
  stored: boolean;
  /** Records can be grouped by the field. */
  groupable: boolean;
}
export type FieldInfos = ReadonlyMap<string, FieldInfo>;
type Rpc = Pick<RpcClient, "call">;

/** One answer per client connection and key; a refused or failed read is asked again. */
function cached<T>(store: WeakMap<Rpc, Map<string, Promise<T>>>, rpc: Rpc, key: string, load: () => Promise<T>): Promise<T> {
  let known = store.get(rpc);
  if (!known) { known = new Map(); store.set(rpc, known); }
  let answer = known.get(key);
  if (!answer) {
    answer = load();
    answer.catch(() => known.delete(key));
    known.set(key, answer);
  }
  return answer;
}
const modelStore = new WeakMap<Rpc, Map<string, Promise<readonly Choice[]>>>();
const fieldStore = new WeakMap<Rpc, Map<string, Promise<FieldInfos>>>();

/** The models the user may read, by name. */
export function modelChoices(rpc: Rpc, context: Record<string, unknown>): Promise<readonly Choice[]> {
  return cached(modelStore, rpc, "", async () => array(await rpc.call("ir.model", "erp_model_choices", { context }), "model choices").map(row => {
    const pair = array(row, "model choice");
    return { value: text(pair[0], "model name"), label: text(pair[1], "model label"), detail: text(pair[0], "model name") };
  }));
}

/** The fields of a model the user may read. */
export function modelFields(rpc: Rpc, context: Record<string, unknown>, model: string): Promise<FieldInfos> {
  return cached(fieldStore, rpc, model, async () => {
    const raw = object(await rpc.call(model, "fields_get", { attributes: ["string", "type", "relation", "selection", "store", "groupable"], context }), "field list");
    return new Map(Object.entries(raw).map(([name, value]) => {
      const info = object(value, `field ${name}`), relation = info["relation"], selection = info["selection"];
      return [name, {
        label: text(info["string"], "field label"), type: text(info["type"], "field type"), relation: typeof relation === "string" && relation ? relation : null,
        selection: Array.isArray(selection) ? selection.flatMap(pair => Array.isArray(pair) && typeof pair[0] === "string" && typeof pair[1] === "string" ? [[pair[0], pair[1]] as const] : []) : null,
        stored: info["store"] === true, groupable: info["groupable"] === true,
      }] as const;
    }));
  });
}

/** The fields of a model as choices, by name; `accept` narrows them. With `follow` a link also opens to the fields of
 *  the linked record: such a choice is the path `partner_id.city_id`. */
export async function fieldChoices(rpc: Rpc, context: Record<string, unknown>, model: string, accept: (info: FieldInfo, name: string) => boolean, follow = false, prefix = ""): Promise<Choice[]> {
  return [...await modelFields(rpc, context, model)].flatMap(([name, info]): Choice[] => {
    const taken = accept(info, name), value = prefix + name, opens = follow && info.type === "many2one" && info.relation !== null && prefix.split(".").length <= DEPTH;
    if (!taken && !opens) return [];
    return [{ value, label: info.label, detail: name, ...(taken ? {} : { only: true }), ...(opens ? { into: () => fieldChoices(rpc, context, info.relation!, accept, true, `${value}.`) } : {}) }];
  }).sort((a, b) => a.label.localeCompare(b.label));
}
/** Links followed from one field at most. */
const DEPTH = 2;

/** The field a name or path leads to, with the names on the way ("Contact › City"), or null when there is none. */
export async function fieldAt(rpc: Rpc, context: Record<string, unknown>, model: string, path: string): Promise<{ label: string; info: FieldInfo } | null> {
  const labels: string[] = [];
  let from: string | null = model, info: FieldInfo | undefined;
  for (const name of path.split(".")) {
    info = from ? (await modelFields(rpc, context, from)).get(name) : undefined;
    if (!info) return null;
    labels.push(info.label); from = info.relation;
  }
  return info ? { label: labels.join(" › "), info } : null;
}

const MODEL_NAME = /^[a-z_][a-z0-9_]*(\.[a-z_][a-z0-9_]*)*$/;
const SETTINGS = ["model", "model_field", "types", "comodel_field", "only", "follow", "fill", "field", "relation_field", "relation"];
const KEPT = new Set(["id", "display_name", "create_uid", "create_date", "write_uid", "write_date"]);

/** The settings of the field in the view: constant values only. */
function settings(field: Field): Readonly<Record<string, unknown>> {
  if (!field.options?.context) return {};
  const config = constantContext(field);
  if (!config) throw new ClientError("validation", `The context of ${field.name} takes constant values only.`);
  const unknown = Object.keys(config).find(key => !SETTINGS.includes(key));
  if (unknown !== undefined) throw new ClientError("unsupported", `Unknown context key of ${field.name}: ${unknown}.`);
  return config;
}
const listOf = (value: unknown): string[] => typeof value === "string" ? [value] : Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];

/** The text in the first of the named fields that holds one, on the record or (`parent.`) on the record that owns it. */
function textAt(environment: WidgetEnvironment, names: readonly string[]): string {
  for (const name of names) {
    const owned = name.startsWith("parent.");
    const value = (owned ? environment.parentValues : environment.values)?.[owned ? name.slice(7) : name];
    if (typeof value === "string" && value) return value;
  }
  return "";
}
function modelOf(environment: WidgetEnvironment, config: Readonly<Record<string, unknown>>): string {
  const model = typeof config["model"] === "string" ? config["model"] : textAt(environment, listOf(config["model_field"]));
  return MODEL_NAME.test(model) ? model : "";
}

interface Source { choices(query: string): Promise<readonly Choice[]>; nameOf?(value: string): Promise<string | null>; free?: boolean; placeholder: string; picked?(value: string): Promise<Record<string, unknown>> }

/** The control of all three: the choice input, or the name alone where the field is read-only or shown in a list. */
function technicalControl(environment: WidgetEnvironment, source: Source): WidgetHandle {
  const { field, viewContext = "form" } = environment;
  const value = typeof environment.value === "string" ? environment.value : "";
  const nameOf = source.nameOf ?? (async wanted => (await source.choices("")).find(choice => choice.value === wanted)?.label ?? null);
  let disposed = false;
  if (field.readonly || viewContext !== "form" || !environment.messages) {
    const shown = el("span", value || (viewContext === "form" ? "—" : ""), "field-read-value");
    if (value) {
      shown.title = value;
      // A name that cannot be read leaves the technical one: a list must not fail over it.
      nameOf(value).then(name => { if (!disposed && name) shown.textContent = name; }, () => undefined);
    }
    return { node: fieldShell({ ...field, readonly: true }, shown, viewContext).node, dispose: () => { disposed = true; } };
  }
  const control = createChoiceInput({
    label: field.label, value, required: field.required, placeholder: source.placeholder, choices: query => source.choices(query), nameOf,
    ...(source.free ? { free: true } : {}),
    environment: { messages: environment.messages, report: environment.report, ...(environment.signal ? { signal: environment.signal } : {}) },
    change: next => {
      if (!source.picked || !next) { environment.change(next || false); return; }
      environment.run(async () => {
        const more = await source.picked!(next);
        if (disposed) return;
        // Only fields the user may change here are filled; the others keep their value.
        const writable = Object.entries(more).filter(([name]) => environment.fields?.some(other => other.name === name && !other.readonly));
        if (writable.length && environment.changeValues) environment.changeValues({ [field.name]: next, ...Object.fromEntries(writable) });
        else environment.change(next);
      });
    },
  });
  control.input.required = field.required;
  control.input.dataset["focusKey"] = `technical:${field.name}`;
  return { node: fieldShell(field, control.node, viewContext).node, prepareValidation: () => control.close(), dispose: () => { disposed = true; control.dispose(); } };
}

/** `web.model_name`: a text that names a model. */
export function modelNameField(environment: WidgetEnvironment): WidgetHandle {
  return technicalControl(environment, { placeholder: t("Search a model by name"), choices: () => modelChoices(environment.rpc, environment.context) });
}

/** The value of a filled field: the type of a chosen field in the words of a selection, or the model it links to. */
function filled(target: Field | undefined, what: unknown, info: FieldInfo): unknown {
  if (what === "relation") return info.relation ?? false;
  if (what !== "type") throw new ClientError("validation", "A filled field takes 'type' or 'relation'.");
  const keys = target?.selection?.map(([key]) => key);
  const near: Record<string, string> = { monetary: "float", html: "text", bigint: "integer" };
  return !keys || keys.includes(info.type) ? info.type : keys.includes(near[info.type] ?? "") ? near[info.type] : undefined;
}

const ONLY: Record<string, (info: FieldInfo, name: string) => boolean> = {
  stored: info => info.stored, groupable: info => info.groupable, writable: (_, name) => !KEPT.has(name),
};

/** `web.field_name`: a text that names a field of the model another field names. */
export function fieldNameField(environment: WidgetEnvironment): WidgetHandle {
  const config = settings(environment.field), types = listOf(config["types"]), { rpc, context } = environment;
  const only = config["only"] === undefined ? () => true : ONLY[String(config["only"])];
  if (!only) throw new ClientError("validation", `The field picker of ${environment.field.name} knows only 'stored', 'groupable' and 'writable'.`);
  const at = async (path: string) => { const model = modelOf(environment, config); return model ? fieldAt(rpc, context, model, path) : null; };
  const source: Source = {
    placeholder: t("Choose a field"),
    choices: async () => {
      const model = modelOf(environment, config), comodel = config["comodel_field"] === undefined ? "" : textAt(environment, listOf(config["comodel_field"]));
      if (!model || config["comodel_field"] !== undefined && !comodel) throw new ClientError("validation", `${t("Choose the model first")}.`);
      return fieldChoices(rpc, context, model, (info, name) => (!types.length || types.includes(info.type)) && (!comodel || info.relation === comodel) && only(info, name), config["follow"] === true);
    },
    nameOf: async value => (await at(value))?.label ?? null,
  };
  const fill = config["fill"];
  if (fill && typeof fill === "object") source.picked = async value => {
    const info = (await at(value))?.info;
    if (!info) return {};
    return Object.fromEntries(Object.entries(fill).map(([name, what]) => [name, filled(environment.fields?.find(field => field.name === name), what, info)]).filter(([, next]) => next !== undefined));
  };
  return technicalControl(environment, source);
}

/** `web.field_value`: a text that holds a value for such a field. It suggests the keys of a selection, yes and no, and
 *  the names of linked records; any other text may be typed. */
export function fieldValueField(environment: WidgetEnvironment): WidgetHandle {
  const config = settings(environment.field), types = listOf(config["types"]), { rpc, context } = environment;
  const fill = config["fill"] && typeof config["fill"] === "object" ? config["fill"] as Record<string, unknown> : null;
  const records = new Map<string, Record<string, unknown>>();
  const info = async (): Promise<FieldInfo | null> => {
    const model = modelOf(environment, config), name = textAt(environment, listOf(config["field"]));
    const found = model && name ? (await modelFields(rpc, context, model)).get(name) : undefined;
    return found && (!types.length || types.includes(found.type)) ? found : null;
  };
  return technicalControl(environment, {
    placeholder: t("Choose or type a value"), free: true,
    choices: async query => {
      const field = await info();
      if (field?.selection) return field.selection.map(([value, label]) => ({ value, label, ...(value === label ? {} : { detail: value }) }));
      if (field?.type === "boolean") return [{ value: "true", label: t("Yes"), detail: "true" }, { value: "false", label: t("No"), detail: "false" }];
      const linked = typeof config["relation"] === "string" ? config["relation"] : textAt(environment, listOf(config["relation_field"])) || field?.relation || "";
      if (!MODEL_NAME.test(linked)) return [];
      const specification = Object.fromEntries(["display_name", ...listOf(Object.values(fill ?? {}))].map(name => [name, {}]));
      return array(await rpc.call(linked, "web_name_search", { name: query, specification, limit: 20, context }), "records").map(row => {
        const record = object(row, "record"), name = text(record["display_name"], "record name");
        records.set(name, record);
        return { value: name, label: name };
      });
    },
    nameOf: async value => (await info())?.selection?.find(([key]) => key === value)?.[1] ?? null,
    // What the chosen record leaves empty does not empty the field.
    ...(fill ? { picked: async (value: string) => Object.fromEntries(Object.entries(fill).map(([name, from]) => [name, records.get(value)?.[String(from)]]).filter(([, next]) => next !== undefined && next !== false && next !== "")) } : {}),
  });
}

registerFieldWidget("web.model_name", { kinds: ["char"], render: modelNameField });
registerFieldWidget("web.field_name", { kinds: ["char"], render: fieldNameField });
registerFieldWidget("web.field_value", { kinds: ["char"], render: fieldValueField });
