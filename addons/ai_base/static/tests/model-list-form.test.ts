/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, expect, test, vi } from "vitest";
import "../../../web/static/src/client/fields.js";
import "../src/client.js";
import { MessageServices } from "../../../web/static/src/client/messages.js";
import { RecordForm } from "../../../web/static/src/client/record-form.js";
import { RecordState } from "../../../web/static/src/client/record.js";
import { describeViews } from "../../../web/static/src/client/metadata.js";
import { RpcClient } from "../../../web/static/src/client/transport.js";

const stops: (() => void)[] = [];
afterEach(() => { for (const stop of stops.splice(0)) stop(); vi.unstubAllGlobals(); document.body.replaceChildren(); });
const catalog = (models: string[], allowed = models) => Response.json({ models, allowed_models: allowed });

async function setup(model: "ai.provider" | "ai.route" | "ai.budget") {
  const multi = model === "ai.provider", key = multi ? "allowed_models" : "model";
  const record = multi ? { id: 1, name: "first", family: "anthropic", base_url: "https://provider.example/v1", model_limit: 5, allowed_models: ["old"] }
    : { id: 1, name: "Assistant", provider_id: { id: 1, display_name: "First" }, model: "old" };
  const writes: unknown[] = [];
  const rpc = new RpcClient(async (url, init) => {
    const args = JSON.parse(String(init?.body));
    switch (String(url).split("/").at(-1)) {
      case "web_read": return Response.json([record]);
      case "onchange": return Response.json({ value: {} });
      case "web_save": writes.push(args.vals); return Response.json([{ ...record, ...args.vals }]);
      default: throw new Error("Unexpected RPC " + String(url));
    }
  }, () => {}, undefined, undefined, undefined, undefined, "session-test");
  const fields = Object.fromEntries(Object.keys(record).filter(k => k !== "id").map(k => [k,
    { type: k === "allowed_models" ? "text" : k === "model_limit" ? "integer" : k === "provider_id" ? "many2one" : "char",
      label: k, required: true, readonly: false, relation: k === "provider_id" ? "ai.provider" : null, relation_field: null, selection: null }]));
  const nodes = Object.keys(fields).map(name => ({ kind: "field", field: { model, name }, widget: name === key
    ? multi ? "ai_base.model_list" : "ai_base.provider_model" : fields[name]!.type, label: name, force_save: false,
    options: {}, modifiers: { readonly: null, required: null, invisible: null } }));
  const description = describeViews({ wire_major: 1, registry_version: "r1", description_version: "d1", model, notices: [],
    fields: { [model]: fields }, views: [{ identity: { kind: "stored", id: 1 }, type: "form", schema_major: 1, renderer: "web.form", root: 0,
      nodes: [{ kind: "form", record_mode: "record", children: nodes.map((_, ix) => ix+1) }, ...nodes] }] }, model, "r1");
  const view = description.views.get("form")!;
  const state = new RecordState(rpc, model, view.fields, {});
  await state.load(1);
  const form = document.createElement("form"); document.body.append(form);
  const messages = new MessageServices(document.body.appendChild(document.createElement("div")), error => { throw error; });
  const surface = new RecordForm({ form, state, view, rpc, messages, context: {}, run: job => { void job(); }, report: error => { throw error; },
    openRecord: async () => {}, button: () => {}, stage: (name, value) => state.change(name, value),
    commit: async name => { await state.onchange(name); surface.render(); },
    change: (name, value) => { state.change(name, value); surface.render(); } });
  surface.render(); stops.push(() => surface.dispose());
  const select = form.querySelector<HTMLSelectElement>('select[name="' + key + '"]')!;
  const pick = (id: string) => { select.value = id; select.dispatchEvent(new Event("change", { bubbles: true })); };
  return { form, state, surface, select, pick, writes };
}

test.each(["ai.route", "ai.budget"] as const)("%s exposes only available, allowed models for its saved provider", async model => {
  const fetcher = vi.fn(async (_url, init) => {
    expect(JSON.parse(init.body)).toEqual({ provider_id: 1 });
    expect(init.headers["X-CSRF-Token"]).toBe("session-test");
    return catalog(["old", "other", "blocked"], ["old", "other", "retired"]);
  });
  vi.stubGlobal("fetch", fetcher);
  const { state, surface, select, pick, writes } = await setup(model);
  await vi.waitFor(() => expect([...select.options].map(o => o.value)).toEqual(["", "old", "other"]));
  expect(select.value).toBe("old"); expect(state.dirty).toBe(false);
  surface.render(); expect(fetcher).toHaveBeenCalledTimes(1);
  pick("other"); await state.save(); expect(writes).toEqual([{ model: "other" }]);
});

test("provider change discards stale network responses and validates the model before saving", async () => {
  let finish!: (response: Response) => void;
  vi.stubGlobal("fetch", (_url: string, init: RequestInit) => JSON.parse(String(init.body)).provider_id === 1
    ? new Promise<Response>(resolve => { finish = resolve; }) : Promise.resolve(catalog(["second"])));
  const { state, surface, select, pick } = await setup("ai.route");
  state.change("provider_id", { id: 2, display_name: "Second" }); surface.render();
  await vi.waitFor(() => expect(select.disabled).toBe(false));
  finish(catalog(["wrong"])); await Promise.resolve();
  expect([...select.options].some(option => option.value === "wrong")).toBe(false);
  expect(surface.valid(false)).toBe(false);
  pick("second"); expect(state.values["model"]).toBe("second"); expect(surface.valid(false)).toBe(true);
});

test("provider form manages allowed models from the remote draft endpoint and saves exact IDs", async () => {
  vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
    expect(JSON.parse(String(init.body))).toEqual({ name: "first", family: "anthropic", base_url: "https://provider.example/v1" });
    return catalog(["old", "new"]);
  });
  const { form, state, surface, select, pick, writes } = await setup("ai.provider");
  await vi.waitFor(() => expect(select.disabled).toBe(false));
  expect(form.querySelector("textarea")).toBeNull();
  form.querySelector<HTMLButtonElement>('button[aria-label="Remove old"]')!.click();
  expect(surface.valid(false)).toBe(false);
  pick("new"); await state.save(); expect(writes).toEqual([{ allowed_models: ["new"] }]);
});

test("a catalog outage retains a saved route and Retry reloads the provider", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(new Response("", { status: 503 })).mockResolvedValueOnce(catalog(["old", "restored"])));
  const { form, select, surface, state } = await setup("ai.route");
  const retry = form.querySelector<HTMLButtonElement>(".ai-model-picker button.link")!;
  await vi.waitFor(() => expect(retry.textContent).toBe("Retry"));
  expect(select.value).toBe("old"); expect(surface.valid(false)).toBe(true); expect(state.dirty).toBe(false);
  retry.click(); await vi.waitFor(() => expect([...select.options].map(o => o.value)).toContain("restored"));
});
