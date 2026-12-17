/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import { setClientLanguage } from "../../../web/static/src/client/translate.js";
import {
  disposeSurfaceTree, registerSurfaceComponent, renderSurface, surfaceComponentKeys,
  updateSurface, validateSurface, type SurfaceArtifact,
} from "../src/surface.js";

const spec = {title: "Orders", model: "sale.order", domain: [["active","=",true]],
  groupby: ["currency_id"], aggregates: ["amount_total:sum"], order: "", limit: 10};
const row = {currency_id: [2, "USD"], "amount_total:sum": "1234567890123456.90", __extra_domain: [["currency_id","=",2]]};
const grouped = {source_model: spec.model, source_domain: spec.domain, dimensions: spec.groupby,
  records: [row], series: [{label: "USD", value: 1234567890123456.9}], truncated: true};
const table = {id: "root", component: "Table", panel: 0};

function answer(components: unknown[], panels: unknown[] = [], data: SurfaceArtifact["data"] = []): SurfaceArtifact {
  return {title: "Analysis", data, definition: JSON.stringify({surface: {
    version: "1.0", catalogId: "urn:erpforall:assistant:1", components, panels,
  }})};
}

test("rejects unsupported versions, types, properties, broken trees, embedded code and unbound sources", () => {
  const good = answer([table], [spec], [grouped]);
  const invalid = [
    {...good, definition: good.definition.replace("1.0", "2.0")},
    {...good, definition: good.definition.replace("assistant:1", "external:1")},
    {...good, data: [{...grouped, source_model: "purchase.order"}]},
    answer([table]), answer([{id: "root", component: "Iframe"}]),
    answer([{id: "root", component: "Divider", "@metadata": {key: "extra"}}]),
    answer([{id: "root", component: "Divider"}, {id: "root", component: "Divider"}]),
    answer([{id: "root", component: "Text", text: "<b>unsafe</b>"}]),
    answer([{id: "root", component: "Text", text: {"@path": "/properties"}}]),
    answer([{id: "root", component: "ActionForm", name: "sale.confirm", args: {ids: [1]}}]),
    answer([{id: "root", component: "Column", children: ["absent"]}]),
    answer([{id: "root", component: "Row", children: ["root"]}]),
    answer([{id: "root", component: "Tabs", children: ["a"], labels: []}, {id: "a", component: "Divider"}]),
    answer([{id: "root", component: "Row", children: ["a", "a"]}, {id: "a", component: "Divider"}]),
    answer([{id: "root", component: "Badge", text: "ok"}, {id: "unused", component: "Divider"}]),
    answer([{id: "root", component: "Addon", key: "unknown.card"}]),
    answer([{id: "root", component: "Artifact", index: 0}]),
  ];
  for (const item of invalid) expect(() => validateSurface(item)).toThrow("Invalid or unsupported");
});

test("the eight-level layout budget includes the root", () => {
  const chain = (depth: number) => answer(Array.from({length: depth}, (_, index) => {
    const id = index === 0 ? "root" : "part" + index;
    return index + 1 === depth ? {id, component:"Divider"} :
      {id, component:"Column", children:["part" + (index + 1)]};
  }));
  expect(() => validateSurface(chain(8))).not.toThrow();
  expect(() => validateSurface(chain(9))).toThrow("Invalid or unsupported");
});

test("chat and Canvas share tabs, stepper and revision state but retain unique ARIA references", () => {
  const tree = [
    {id:"root", component:"Card", children:["step"]},
    {id:"step", component:"Stepper", children:["intro","details"], labels:["Scope","Details"]},
    {id:"intro", component:"Text", text:"Draft"},
    {id:"details", component:"Tabs", children:["warning","badge"], labels:["Caution","Stage"]},
    {id:"warning", component:"Alert", text:"Review"},
    {id:"badge", component:"Badge", text:"Open"},
  ];
  const artifact = {...answer(tree), revision: 1};
  const first = renderSurface(artifact, {company:1}), second = renderSurface(artifact, {company:1});
  expect(() => renderSurface(artifact, {company:2})).toThrow("company");
  const progress = second.querySelector<HTMLElement>(".ai-surface-progress")!;
  expect(progress.style.getPropertyValue("--step-progress")).toBe("50%");
  first.querySelector<HTMLButtonElement>(".ai-surface-progress button:last-child")!.click();
  expect(progress.style.getPropertyValue("--step-progress")).toBe("100%");
  expect(second.querySelector(".ai-surface-progress")!.textContent).toContain("Step 2 of 2");
  const tab = first.querySelector<HTMLElement>("[role=tab]")!;
  expect(tab.id).not.toEqual(second.querySelector("[role=tab]")!.id);
  tab.dispatchEvent(new KeyboardEvent("keydown", {key: "ArrowRight", bubbles: true}));
  expect(second.querySelector("[aria-selected=true]")!.textContent).toBe("Stage");
  const next = {...answer([...tree.slice(0, -1), {id:"badge", component:"Badge", text:"Closed"}]), revision: 2};
  updateSurface(artifact, next);
  for (const mount of [first, second]) {
    expect(mount.querySelector("[aria-selected=true]")!.textContent).toBe("Stage");
    expect(mount.querySelector(".ai-surface-badge")!.textContent).toBe("Closed");
  }
  expect(() => updateSurface(artifact, next)).toThrow("out of date");
  expect(() => updateSurface(artifact, answer([{id:"root",component:"ActionForm",name:"sale.confirm"}]))).toThrow("action form");
  first.dispose(); second.dispose();
});

test("displays server figures exactly, preserves group domains and keeps output data out of reusable templates", () => {
  const artifact = answer([
    {id:"root", component:"Column", children:["note","grid"]}, {id:"note", component:"Text", text:"Transient note"},
    {id:"grid", component:"Grid", children:["total","trend","items"]}, {id:"total", component:"Metric", panel:1},
    {id:"trend", component:"Chart", variant:"line", panel:0}, {...table, id:"items"},
  ], [spec, {...spec, groupby:[]}], [
    {...grouped, labels:{currency_id:"Currency", "amount_total:sum":"Total"}},
    {...grouped, dimensions:[], measures:[{key:"amount_total:sum"}]},
  ]);
  artifact.prefill = {form: {code: "ephemeral"}};
  const openSource = vi.fn(), save = vi.fn();
  const root = renderSurface(artifact, {company:1, openSource, save});
  expect(root.querySelector("dd")!.textContent).toBe(row["amount_total:sum"]);
  expect([...root.querySelectorAll("th > span:first-child")].map(el => el.textContent)).toEqual(["Currency","Total"]);
  expect(root.querySelector("tbody")!.textContent).toBe("USD" + row["amount_total:sum"]);
  expect(root.querySelector(".ai-surface-chart svg[role=img]")).not.toBeNull();
  expect(root.querySelector(".canvas-table-export")).toBeNull();
  expect(root.textContent).toContain("Partial results");
  const report = root.querySelector(".ai-surface-table .ai-surface-panel")!;
  expect(report.firstElementChild?.textContent).toBe("Orders");
  expect(report.lastElementChild?.className).toBe("ai-surface-source");
  expect(report.querySelector("button.ai-workspace-reference")?.getAttribute("title")).toContain(spec.model);
  const choice = root.querySelector<HTMLSelectElement>(".ai-surface-table select")!;
  choice.selectedIndex = 1;
  root.querySelector<HTMLButtonElement>(".ai-surface-table .ai-workspace-reference")!.click();
  expect(openSource).toHaveBeenCalledWith("Orders", spec.model, [...spec.domain,...row.__extra_domain]);
  root.querySelector<HTMLButtonElement>(".ai-surface-toolbar button")!.click();
  expect(save).toHaveBeenCalledOnce();
  const saved = save.mock.calls[0]![1];
  expect(saved).not.toMatch(/ephemeral|Transient note|123456789|USD/);
  expect(JSON.parse(saved).surface.panels[0]).toEqual(spec);
  root.dispose();
});

test("tables and metrics use readable query keys only when a display label is unavailable", () => {
  const aggregates = ["id:count", "amount_total:sum", "amount_total:avg"];
  const records = [{city:"Contoh", "id:count":2, "amount_total:sum":"2300.0400", "amount_total:avg":"1150.0200"}];
  const measures = aggregates.map(key => ({key, label:key === "amount_total:avg" ? "Average order" : key}));
  const panel = {...spec, groupby:["city"], aggregates};
  const data = {...grouped, dimensions:panel.groupby, records, measures};
  const root = renderSurface(answer([
    {id:"root", component:"Column", children:["rows","totals"]},
    {...table, id:"rows"}, {id:"totals", component:"Metric", panel:1},
  ], [panel, {...panel, groupby:[]}], [data, {...data, dimensions:[]}]), {company:1});
  const texts = (selector: string) => [...root.querySelectorAll(selector)].map(el => el.textContent);
  expect(texts("th > span:first-child")).toEqual(["City","Count","Amount total · Sum","Average order"]);
  expect(texts("dt")).toEqual(["Count","Amount total · Sum","Average order"]);
  expect(texts("dd")).toEqual(["2","2300.0400","1150.0200"]);
  root.dispose();
});

test("compact comparisons keep full labels, preserve zero and leave signed scales to the chart", () => {
  function bars(value: number) {
    const series = [{label:"Full category name", value}];
    return renderSurface(answer([{id:"root", component:"Chart", variant:"bar", panel:0}],
      [spec], [{...grouped, series, unit:"items"}]), {company:1});
  }
  const zero = bars(0), negative = bars(-1);
  expect(zero.querySelector(".ai-surface-bars dt")?.textContent).toBe("Full category name");
  expect(zero.querySelector(".ai-surface-bars dd")?.textContent).toBe("0 items");
  expect(zero.querySelector<HTMLElement>(".ai-surface-bars div")?.style.getPropertyValue("--bar-width")).toBe("0%");
  expect(negative.querySelector(".ai-surface-bars")).toBeNull();
  expect(negative.querySelector("svg[role=img]")).not.toBeNull();
  zero.dispose(); negative.dispose();
});

function filtered() {
  return answer([
    {id:"root", component:"Column", children:["currency","dates","rows"]},
    {id:"currency", component:"Filter", panels:[0], kind:"choice", field:"currency_id", label:"Currency"},
    {id:"dates", component:"Filter", panels:[0], kind:"date", field:"date_order", label:"Period"},
    {...table, id:"rows"},
  ], [spec], [grouped]);
}

test("linked mounts run one refresh, preserve base filters and discard late or denied responses", async () => {
  const artifact = filtered();
  const call = vi.fn().mockImplementationOnce(() => new Promise(() => {}))
    .mockResolvedValueOnce({panels:[{...spec, method:"web_read_group",
      labels:{currency_id:"Currency", "amount_total:sum":"Total"},
      args:{...spec, context:{allowed_company_ids:[4]}}}]})
    .mockResolvedValueOnce({groups:[{...row,"amount_total:sum":"81.30"}], length:1})
    .mockRejectedValueOnce(new Error("Access denied"));
  const host = {company:4, rpc:{call}};
  const first = renderSurface(artifact, host), second = renderSurface(artifact, host);
  const select = first.querySelector<HTMLSelectElement>(".ai-surface-filter select")!;
  select.selectedIndex = 1; select.dispatchEvent(new Event("change"));
  expect(call).toHaveBeenCalledTimes(1);
  expect(second.querySelector<HTMLSelectElement>(".ai-surface-filter select")!.selectedIndex).toBe(1);
  const through = second.querySelector<HTMLInputElement>("[aria-label='Period through']")!;
  through.value = "2026-12-31"; through.dispatchEvent(new Event("change"));
  expect(call.mock.calls[0]![3].signal.aborted).toBe(true);
  const args = call.mock.calls[1]![2];
  expect(args.context).toEqual({allowed_company_ids:[4]});
  expect(JSON.parse(args.definition).surface.panels[0].domain).toEqual([
    ...spec.domain, ["currency_id","=",2], ["date_order","<","2027-01-01"],
  ]);
  await vi.waitFor(() => expect(first.querySelector("tbody")?.textContent).toContain("81.30"));
  expect(second.querySelector("tbody")?.textContent).toContain("81.30");
  second.querySelector<HTMLButtonElement>(".ai-surface-toolbar button")!.click();
  expect(JSON.parse(call.mock.calls[3]![2].definition).surface.panels[0].domain).toEqual(spec.domain);
  await vi.waitFor(() => expect(first.querySelector("[role=alert]")?.textContent).toContain("Access denied"));
  expect(second.querySelector("tbody")).toBeNull();
  first.dispose(); second.dispose();
});

test("rejects inverted date ranges and aborts ongoing reads after the last mount is disposed", () => {
  const call = vi.fn().mockImplementation(() => new Promise(() => {}));
  const root = renderSurface(filtered(), {company:1, rpc:{call}});
  const [from, through] = root.querySelectorAll<HTMLInputElement>("input[type=date]");
  from!.value = "2026-03-01"; from!.dispatchEvent(new Event("change"));
  through!.value = "2026-02-01"; through!.dispatchEvent(new Event("change"));
  expect(root.querySelector("[role=alert]")?.textContent).toContain("end date");
  expect(call).toHaveBeenCalledTimes(1);
  through!.value = "2026-03-01"; through!.dispatchEvent(new Event("change"));
  const host = document.createElement("main"); host.append(root);
  disposeSurfaceTree(host);
  expect(call.mock.calls.at(-1)![3].signal.aborted).toBe(true);
  root.dispose();
});

test("a compatible revision re-applies filters once across mounts and cancels obsolete reads", () => {
  const call = vi.fn().mockImplementation(() => new Promise(() => {}));
  const artifact = filtered(), host = {company:1, rpc:{call}};
  const first = renderSurface(artifact, host), second = renderSurface(artifact, host);
  const select = first.querySelector<HTMLSelectElement>(".ai-surface-filter select")!;
  select.selectedIndex = 1; select.dispatchEvent(new Event("change"));
  updateSurface(artifact, {...filtered(), title:"New report"});
  expect(call).toHaveBeenCalledTimes(2);
  expect(call.mock.calls[0]![3].signal.aborted).toBe(true);
  expect(JSON.parse(call.mock.calls[1]![2].definition).surface.panels[0].domain).toEqual([...spec.domain, ["currency_id","=",2]]);
  expect(second.querySelector<HTMLSelectElement>(".ai-surface-filter select")!.selectedIndex).toBe(1);
  expect(first.querySelector("tbody")).toBeNull();
  first.dispose();
  expect(call.mock.calls[1]![3].signal.aborted).toBe(false);
  second.dispose();
  expect(call.mock.calls[1]![3].signal.aborted).toBe(true);
});

test("only a registered addon gets a panel copy and embedded artifacts stay transient", () => {
  const render = vi.fn().mockImplementation(() => document.createElement("output"));
  const renderArtifact = vi.fn(() => document.createElement("aside"));
  registerSurfaceComponent("example.amount", render);
  expect(surfaceComponentKeys()).toContain("example.amount");
  expect(() => registerSurfaceComponent("example.amount", render)).toThrow("Duplicate");
  expect(() => registerSurfaceComponent("https://example.org", render)).toThrow("qualified");
  const artifact = answer([
    {id:"root", component:"Row", children:["extension","doc"]},
    {id:"extension", component:"Addon", key:"example.amount", panel:0},
    {id:"doc", component:"Artifact", index:0},
  ], [spec], [grouped]);
  artifact.artifacts = [{canvas_type:"brief"}];
  const root = renderSurface(artifact, {company:1, save:vi.fn(), renderArtifact});
  expect(render).toHaveBeenCalledWith(grouped);
  expect(render.mock.calls[0]![0]).not.toBe(grouped);
  expect(renderArtifact).toHaveBeenCalledWith(artifact.artifacts[0]);
  expect(root.querySelector(".ai-surface-toolbar button")).toBeNull();
  root.dispose();
});

test("Indonesian controls translate known headings, preserve ERP labels, exact values and source filters", () => {
  const panel = {...spec,title:"Contoh {grup}",groupby:["city"],aggregates:["id:count","amount_total:sum"]};
  const extra = [["city","=","Count"]];
  const data = {...grouped,dimensions:panel.groupby,labels:{city:"City","id:count":"ID (count)","amount_total:sum":"Omzet {lokal}"},
    records:[{city:"Count","id:count":2314,"amount_total:sum":"12345.67890",__extra_domain:extra}]};
  const artifact = answer([
    {id:"root",component:"Column",children:["city","list"]},
    {id:"city",component:"Filter",kind:"choice",field:"city",label:"City",panels:[0]},
    {...table,id:"list"},
  ],[panel],[data]);
  const openSource = vi.fn(), save = vi.fn();
  try {
    setClientLanguage("id_ID");
    const root = renderSurface(artifact,{company:4,rpc:{call:vi.fn()},openSource,save});
    const texts = (selector:string) => [...root.querySelectorAll(selector)].map(el => el.textContent);
    expect(texts("th > span:first-child")).toEqual(["Kota","Jumlah","Omzet {lokal}"]);
    expect(texts("td")).toEqual(["Count","2.314","12345.67890"]);
    expect(texts(".ai-surface-filter option")).toEqual(["Semua","Count"]);
    expect(root.querySelector('[aria-label="Atur ulang filter"]')).not.toBeNull();
    expect(root.querySelector(".canvas-table-count")?.textContent).toBe("1 baris");
    expect(root.querySelector(".canvas-table-search")?.getAttribute("placeholder")).toBe("Cari di tabel…");
    const choices = root.querySelector<HTMLSelectElement>(".ai-surface-source select")!;
    expect(choices.getAttribute("aria-label")).toBe("Grup data sumber untuk Contoh {grup}");
    expect(choices.options[0]?.textContent).toBe("Semua grup");
    choices.selectedIndex = 1;
    const open = root.querySelector<HTMLButtonElement>(".ai-surface-source button")!;
    expect(open.textContent).toContain("Buka data sumber");
    open.click();
    expect(openSource).toHaveBeenCalledWith(panel.title,panel.model,[...panel.domain,...extra]);
    root.querySelector<HTMLButtonElement>('[aria-label="Simpan wawasan"]')!.click();
    expect(JSON.parse(save.mock.calls[0]![1]).surface.panels[0]).toEqual(panel);
    root.dispose();
    const counted = {...panel, title:"Record count by city"};
    const header = renderSurface(answer([table],[counted],[data]),{company:4});
    expect(header.querySelector(".ai-surface-heading-auto")?.textContent).toBe("Jumlah data per Kota");
    header.dispose();
    const custom = renderSurface(answer([{...table, title:"Count"}],[counted],[data]),{company:4});
    expect(custom.querySelector("h4")?.textContent).toBe("Count");
    custom.dispose();
    setClientLanguage("fr_FR");
    const fallback = renderSurface(artifact,{company:4, save});
    expect(fallback.querySelector('[aria-label="Save insight"]')).not.toBeNull();
    expect(fallback.querySelector("th")?.textContent).toBe("City");
    fallback.dispose();
  } finally { setClientLanguage("en_US"); }
});
