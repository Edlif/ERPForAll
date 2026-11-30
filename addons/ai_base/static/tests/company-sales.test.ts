/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import { companySales, orderDrill } from "../src/company-sales.js";
import { createCanvasStage } from "../src/canvas/canvas-stage.js";

const bounds = {from:"2026-10-31 17:00:00",until:"2026-11-30 17:00:00"};
const data = {from_date:"2026-11-01",through_date:"2026-11-30",from_utc:bounds.from,until_utc:bounds.until,
  companies:[
    {id:2,name:"Retail",order_count:0,totals_by_currency:[]},
    {id:1,name:"Niaga",order_count:2,totals_by_currency:[
      {currency:"IDR",order_count:1,amount_total:"38697700.00"},{currency:"USD",order_count:1,amount_total:"-1.25"}]},
  ]};

test("company charts keep currencies separate, zero companies clickable and order amounts exact", () => {
  const open = vi.fn(), chart = companySales(data,open);
  const measure = chart.querySelector("select")!;
  expect(measure.value).toBe("");
  measure.value = "IDR"; measure.dispatchEvent(new Event("change"));
  expect(chart.querySelector("button strong")?.textContent).toBe("38.697.700");
  chart.querySelectorAll("button")[1]!.click(); expect(open).toHaveBeenCalledWith(2,bounds);
  measure.value = "USD"; measure.dispatchEvent(new Event("change"));
  expect(chart.querySelectorAll("button strong")[1]?.textContent).toBe("−1,25");
  expect(chart.querySelectorAll("rect")[1]!.getAttribute("width")).toBe("100");
  expect(() => companySales({...data,companies:[{...data.companies[0],order_count:3}]})).toThrow("Format laporan");
  expect(companySales({...data,companies:[]}).textContent).toContain("Tidak ada perusahaan");
});

test("Canvas and chat use the same source and ordinary text cannot supply a company artifact", () => {
  const drill = vi.fn(), stage = createCanvasStage(undefined,undefined,undefined,drill);
  const artifact = {canvas_type:"company_sales",title:"Sales per perusahaan",data};
  expect(stage.detectAndRender("```json\n"+JSON.stringify(artifact)+"\n```")).toBe(false);
  stage.renderArtifact(artifact);
  stage.node.querySelector<HTMLButtonElement>(".ai-company-sales button")!.click();
  expect(drill).toHaveBeenCalledWith(1,bounds);
  stage.dispose();
});

test("drill resolves the current user's native action in the selected company with exact UTC filters", async () => {
  const call = vi.fn().mockResolvedValue({wire_major:1,id:24,model:"sale.order",target:"current"});
  const navigate = vi.fn(), run = vi.fn((job:()=>Promise<void>)=>job());
  const drill = orderDrill({rpc:{call},navigate,run})!;
  drill(2,bounds); await run.mock.results[0]!.value;
  expect(call).toHaveBeenCalledWith("ir.actions.act_window","erp_load_web_action_ref",{xml_id:"sale.action_orders",context:{allowed_company_ids:[2]}});
  const route = navigate.mock.calls[0]![0];
  expect(route).toMatchObject({action:"24",view_type:"list",cids:["2"]});
  expect(JSON.parse(route.search_filters)).toEqual([
    {field:"company_id",operator:"=",value:2},{field:"state",operator:"=",value:"sale"},
    {field:"date_order",operator:">=",value:bounds.from},{field:"date_order",operator:"<",value:bounds.until},
  ]);
  call.mockRejectedValueOnce(new Error("Access denied"));
  drill(12,bounds); await expect(run.mock.results[1]!.value).rejects.toThrow("Access denied");
  expect(navigate).toHaveBeenCalledTimes(1);
});
