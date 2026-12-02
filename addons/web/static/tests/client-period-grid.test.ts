/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import { describeViews } from "../src/client/metadata.js";
import { mountPeriodGrid } from "../src/client/period-grid.js";
import type { RpcClient } from "../src/client/transport.js";

function view(edit = true, model = "budget.forecast") {
  const column = (type: string, label: string) => ({
    type, label, required: true, readonly: false, relation: null, relation_field: null, selection: null,
  });
  const field = (name: string) => ({model, name});
  const node = {kind:"grid", row:field("product"), scope:field("site"), period:field("week"), measure:field("qty"), edit};
  return describeViews({wire_major:1, registry_version:"r", description_version:"d", model, notices:[],
    fields:{[model]:{product:column("char","Product"),site:column("char","Site"),week:column("date","Week"),qty:column("float","Units")}},
    views:[{identity:{kind:"stored",id:45},type:"grid",renderer:"web.grid",schema_major:1,root:0,nodes:[node]}],
  }, model, "r").views.get("grid")!;
}
const first = {id:2, product:"Gasket", site:"Jakarta", week:"2026-12-07", qty:"1.375"};
function mount(records: unknown[], edit = true, model = "budget.forecast") {
  const call = vi.fn<RpcClient["call"]>().mockResolvedValueOnce({records,length:records.length});
  let pending: Promise<void> = Promise.resolve();
  const grid = mountPeriodGrid({rpc:{call},view:view(edit, model),model,domain:()=>[],context:{},
    run:task=>{pending=task();}});
  return {grid,call,done:()=>pending};
}

test("each site has an independent cell and decimal changes carry the original value", async () => {
  const {grid,call,done} = mount([first, {...first,id:3,site:"Bandung",qty:"2.5"}]);
  await grid.reload();
  const inputs = grid.element.querySelectorAll("input");
  expect(inputs).toHaveLength(2);
  expect(inputs[0]!.getAttribute("aria-label")).toContain("Jakarta");
  call.mockResolvedValueOnce([{id:2,qty:"2.125"}]);
  inputs[0]!.value="2.125";
  inputs[0]!.dispatchEvent(new Event("change"));
  await done();
  expect(call).toHaveBeenLastCalledWith("budget.forecast","web_save",{
    ids:[2],vals:{qty:"2.125"},expected:{qty:"1.375"},specification:{qty:{}},context:{},
  },{write:true});
  expect(inputs[1]!.value).toBe("2.5");
});

test("read-only models retain their values and duplicates fail visibly", async () => {
  const {grid} = mount([first],false,"mrp.forecast");
  await grid.reload();
  expect(grid.element.querySelector("input")).toBeNull();
  expect(grid.element.textContent).toContain("1.375");
  await expect(mount([first,{...first,id:9}]).grid.reload()).rejects.toThrow(/Multiple records/);
});

test("a rejected write retains the original comparison and refresh retrieves the winning edit", async () => {
  const {grid,call,done}=mount([first]);
  await grid.reload();
  const input=grid.element.querySelector("input")!;
  input.value="8";
  call.mockRejectedValueOnce(new Error("Changed by another planner"));
  input.dispatchEvent(new Event("change"));
  await expect(done()).rejects.toThrow(/another planner/);
  expect(input.getAttribute("aria-invalid")).toBe("true");
  call.mockResolvedValueOnce({records:[{...first,qty:7}],length:1});
  await grid.reload();
  expect(grid.element.querySelector("input")?.value).toBe("7");
});
