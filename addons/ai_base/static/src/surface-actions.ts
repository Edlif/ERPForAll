/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// The server selects the method, schema, and exact preview. A surface can only name an offer.
import { icon } from "@erpforall/client";
import { operations, type Operation } from "./operations.js";
import type { SurfaceHost } from "./surface.js";
import { object } from "./surface-data.js";
import { button, element } from "./surface/panels.js";

type Values = Record<string, unknown>;
interface ActionState {
  values: Values;
  listeners: Set<() => void>;
  schema?: Values;
  target?: string;
  readOnly?: boolean;
  busy?: boolean;
  error?: string;
  preview?: {id: string; name: string; values: Values};
  receipt?: Operation;
  result?: unknown;
}
const shared = new WeakMap<object, ActionState>();

function label(key: string) {
  if (key === "ids") return "Record IDs";
  return key.replaceAll("_", " ").replace(/^./, c => c.toUpperCase());
}

function heading(target: string, company: number) {
  const parts = target.split(".");
  const method = parts.pop()!;
  const header = element("header");
  header.className = "ai-action-heading";
  const title = label(method.replace(/^(?:action|button)_/, "") || method);
  const model = parts.length ? label(parts.join(" ")) + " · " : "";
  header.append(element("h4", title), element("small", model + "Company #" + company));
  return header;
}

function primary(title: string, click: () => void) {
  const action = button(title, click);
  action.classList.add("erp-button-primary");
  return action;
}

function receipt(status: string) {
  const done = status === "completed" || status === "document_approved";
  const waiting = status === "awaiting_approval" || status === "document_pending";
  const stopped = status === "document_denied" || status === "document_cancelled";
  const summary = element("p", status === "completed" ? "Action completed" : label(status));
  summary.className = "ai-action-receipt";
  summary.setAttribute("role", "status");
  if (done || waiting || stopped) {
    summary.dataset["tone"] = done ? "success" : waiting ? "warning" : "danger";
    summary.prepend(icon(done ? "clipboard-check" : waiting ? "clock" : "x"));
  }
  return summary;
}

function recordIds(values: unknown): number[] {
  if (!Array.isArray(values) || values.some(id => !Number.isSafeInteger(id) || Number(id) < 1)) {
    throw new Error("Choose valid records.");
  }
  return values as number[];
}

function relation(field: string, target: string) {
  if (field === "ids") return target.slice(0, target.lastIndexOf("."));
  if (field === "partner_id") return "res.partner";
  if (field === "product_id") return "product.product";
  if (field === "attachment_ids") return "ir.attachment";
  return undefined;
}

/** Only an explicit choice from a fresh search sets an ID. */
function picker(model: string, many: boolean, value: unknown, host: SurfaceHost,
  update: (value: unknown) => void, signal: AbortSignal) {
  const box = element("div"), query = element("input"), list = element("div"), status = element("small");
  box.className = "ai-action-picker";
  const selected = element("div"), choices = new Map<number,string>();
  const ids = value == null ? [] : recordIds(many ? value : [value]);
  query.type = "search"; query.placeholder = "Find a record"; query.setAttribute("aria-label", "Find " + model);
  const changed = () => {
    update(many ? [...ids] : ids[0]); query.value = ""; list.replaceChildren(); draw();
  };
  function draw() {
    selected.replaceChildren();
    for (const id of ids) {
      const remove = button((choices.get(id) ?? model) + " · #" + id + " ×", () => {
        ids.splice(ids.indexOf(id),1); changed();
      });
      selected.append(remove);
    }
  }
  draw();
  const find = button("Search", () => void search());
  query.onkeydown = event => {
    if (event.key === "Enter") { event.preventDefault(); find.click(); }
  };
  async function search() {
    if (find.disabled || !host.rpc) return;
    find.disabled = true; status.textContent = "Searching…"; list.replaceChildren();
    try {
      const rows = await host.rpc.call(model, "web_name_search", {
        name:query.value.trim(),domain:[],specification:{display_name:{}},limit:10,context:{allowed_company_ids:[host.company]},
      }, {signal});
      if (signal.aborted) return;
      if (!Array.isArray(rows)) throw new Error("Invalid search result.");
      status.textContent = rows.length ? "" : "No matching records.";
      for (const raw of rows) {
        const row = object(raw), id = recordIds([row["id"]])[0]!, title = row["display_name"];
        if (typeof title !== "string") throw new Error("Invalid record name.");
        choices.set(id,title);
        list.append(button(title + " · #" + id, () => {
          if (!many) ids.length = 0;
          if (!ids.includes(id)) ids.push(id);
          changed();
        }));
      }
    } catch (e) { if (!signal.aborted) status.textContent = e instanceof Error ? e.message : "Search failed."; }
    finally { find.disabled = false; }
  }
  if (!host.rpc) find.disabled = true;
  box.append(selected,query,find,status,list);
  return box;
}

function inputs(state: ActionState, host: SurfaceHost, signal: AbortSignal, change: () => void) {
  const schema = state.schema!, fields = object(schema["properties"]);
  const required = new Set(Array.isArray(schema["required"]) ? schema["required"] : []);
  const controls = element("div");
  controls.className = "ai-action-fields";
  const readers: Array<() => void> = [];
  for (const [key,raw] of Object.entries(fields)) {
    const spec = object(raw);
    const shape = Array.isArray(spec["anyOf"]) ? object(spec["anyOf"].find(v => object(v)["type"] !== "null")) : spec;
    const type = shape["type"], value = state.values[key], model = relation(key,state.target!);
    const field = model ? (key === "ids" ? "Records" : label(key.replace(/_ids?$/, ""))) : label(key);
    const row = element("div"), caption = field + (required.has(key) ? " *" : "");
    row.append(element("span",caption));
    const update = (v: unknown) => { state.values[key] = v; change(); };
    let read: () => unknown;
    if (model && (type === "integer" || type === "array")) {
      row.append(picker(model,type === "array",value,host,update,signal));
      read = () => state.values[key] ?? (type === "array" ? [] : undefined);
    } else if (type === "boolean") {
      const input = element("input"); input.type = "checkbox"; input.checked = value === true;
      input.setAttribute("aria-label",caption); input.onchange = () => update(input.checked);
      read = () => input.checked; row.append(input);
    } else if (type === "string" || type === "integer" || type === "number") {
      const input = element("input");
      input.type = type !== "string" ? "number" : key.endsWith("_date") ? "date" : key === "email" ? "email" : "text";
      if (type === "number") input.step = "any";
      if (key === "quantity" || key === "amount") input.inputMode = "decimal";
      input.value = value == null ? "" : String(value);
      input.required = required.has(key);
      input.setAttribute("aria-label",caption);
      input.oninput = () => update(input.value);
      read = () => {
        if (!input.reportValidity()) throw new Error("Check " + label(key) + ".");
        if (type === "string") return input.value || (required.has(key) ? "" : undefined);
        if (!input.value) return undefined;
        const n = input.valueAsNumber;
        if (!Number.isFinite(n) || (type === "integer" && !Number.isSafeInteger(n))) throw new Error("Check " + label(key) + ".");
        return n;
      };
      row.append(input);
    } else { throw new Error("Unsupported assistant form field: " + key); }
    readers.push(() => {
      const v = read();
      if (required.has(key) && (v == null || (key === "ids" && Array.isArray(v) && !v.length))) {
        throw new Error("Choose " + label(key) + ".");
      }
      if (v !== undefined) args[key] = v;
    });
    controls.append(row);
  }
  let args: Values;
  return {controls, collect: () => {args = {}; for (const read of readers) read(); return args;}};
}

function details(values: Values) {
  const dl = element("dl");
  for (const [key,value] of Object.entries(values)) {
    dl.append(element("dt",label(key)),element("dd",typeof value === "string" ? value : JSON.stringify(value)));
  }
  return dl;
}

export function renderActionForm(name:string, host:SurfaceHost, key:object, prefill?:Values, loadImmediately = true) {
  const root = element("section");
  root.className = "ai-action-form";
  if (!host.sessionId || !host.requestId || !host.token || !host.chat) {
    root.append(heading(name,host.company));
    if (host.startWorkflow) root.append(primary("Start in assistant", () => host.startWorkflow!(name)));
    else root.append(element("p","Ask for this action in a new assistant message."));
    return root;
  }
  const chat = host.chat;
  const state:ActionState = shared.get(key) ?? {values:{...prefill},listeners:new Set()};
  shared.set(key,state);
  const notify = () => { for (const listener of state.listeners) listener(); };
  let scope = new AbortController();
  function ensureActive() {
    if (chat.conversationId !== host.sessionId) throw new Error("Reopen the original conversation.");
  }
  async function request(kind:string, fields:Values) {
    ensureActive();
    const response = await fetch("/erp/ai/assistant/ui",{
      method:"POST",credentials:"same-origin",redirect:"error",cache:"no-store",
      headers:{"Content-Type":"application/json","X-CSRF-Token":host.token!},
      body:JSON.stringify({company_id:host.company,session_id:host.sessionId,request_id:host.requestId,kind,...fields})
    });
    if (!response.headers.get("content-type")?.includes("application/json")) throw new Error("Reopen the assistant to check this action.");
    const result = object(await response.json());
    ensureActive();
    if (!response.ok) throw new Error(typeof result["message"] === "string" ? result["message"] : "Action unavailable.");
    return result;
  }
  async function run(job:()=>Promise<void>) {
    if (state.busy) return;
    state.busy = true; state.error = undefined; notify();
    try { await job(); }
    catch (e) { state.error = e instanceof Error ? e.message : "Action failed."; }
    finally { state.busy = false; notify(); }
  }
  function load() {
    void run(async () => {
      const raw = await request("describe",{name});
      if (raw["name"] !== name || typeof raw["readOnly"] !== "boolean" || typeof raw["target"] !== "string") throw new Error("Invalid action descriptor.");
      state.target = raw["target"]; state.readOnly = raw["readOnly"];
      state.schema = object(raw["inputSchema"]);
    });
  }
  function draw() {
    scope.abort(); scope = new AbortController();
    root.replaceChildren(heading(state.target ?? name,host.company));
    if (state.error) {
      const error = element("p",state.error); error.setAttribute("role","alert"); root.append(error);
    }
    if (state.busy) {
      const progress = element("p","Checking action…");
      progress.setAttribute("role","status");
      root.append(progress);
      return;
    }
    if (state.receipt) {
      const item=state.receipt;
      const links = element("div");
      links.className = "ai-action-buttons";
      root.append(receipt(item.status), links);
      const target=item.result ?? (item.ids.length===1 ? {res_model:item.model,res_id:item.ids[0]!} : undefined);
      const open = (title:string, model:string, id:number) => {
        if (host.open && host.run) links.append(button(title, () => host.run!(() => host.open!({
          type:"ir.actions.act_window",name:title,res_model:model,res_id:id,views:[[false,"form"]],target:"current",
        },{sourceCompanyId:host.company}))));
      };
      if (target) open("Open record",target.res_model,target.res_id);
      if (item.approval_request_id) {
        const id = item.approval_request_id;
        open("View approval","approval.request.view",id);
        if (item.status === "awaiting_approval") links.append(primary("Check approval", () => void run(async () => {
          ensureActive();
          state.receipt=await chat.resumeOperation(id);
        })));
      }
      return;
    }
    if (state.preview) {
      const preview = state.preview;
      const review = element("div"), actions = element("div");
      review.className = "ai-action-review";
      review.append(element("strong","Review before confirming"), element("code", preview.name), details(preview.values));
      actions.className = "ai-action-buttons";
      const confirm = primary("Confirm action", () => void run(async () => {
        const result = await request("confirm",{proposal_id:preview.id});
        state.receipt=operations([result["operation"]])[0]!;
        state.preview=undefined;
      }));
      confirm.prepend(icon("shield-check"));
      actions.append(button("Edit", () => {state.preview = undefined; state.error = undefined; notify();}), confirm);
      root.append(review,actions);
      return;
    }
    if (!state.schema) {root.append(primary("Open form",load));return;}
    try {
      const form=inputs(state,host,scope.signal,() => {
        state.result=undefined;
        root.querySelector("dl")?.remove();
        for (const other of state.listeners) if (other !== draw) other();
      });
      root.append(form.controls,primary(state.readOnly ? "Run report" : "Review action", () => {
        let args:Values;
        try {args=form.collect();} catch(e) {state.error=e instanceof Error ? e.message : "Check the form."; notify(); return;}
        void run(async () => {
          const response=await request("prepare",{name,arguments:args});
          if (state.readOnly) {
            if (!Object.hasOwn(response, "result")) throw new Error("Missing action result.");
            state.result=response["result"]; return;
          }
          if (response["name"]!==state.target || typeof response["proposal_id"]!=="string") throw new Error("Invalid action preview.");
          state.preview={id:response["proposal_id"],name:state.target!,values:object(response["arguments"])};
        });
      }));
      if (state.result !== undefined) root.append(details({result:state.result}));
    } catch(e) {root.append(element("p",e instanceof Error ? e.message : "Form unavailable."));}
  }
  state.listeners.add(draw);
  if (loadImmediately && !state.schema && !state.busy && !state.error) load(); else draw();
  return Object.assign(root,{dispose:()=>{scope.abort();state.listeners.delete(draw);}});
}
