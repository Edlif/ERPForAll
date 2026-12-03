/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import { setClientLanguage } from "../../../web/static/src/client/translate.js";
import { overviewToolbarButtons } from "../../../web/static/src/client/overview-toolbar.js";
import "../src/client.js";

function toolbar(model = "mrp.forecast", view = "grid") {
  const open = vi.fn(async () => {});
  const filters: unknown[] = [];
  const buttons = overviewToolbarButtons(model, view, () => filters, open, job => { void job(); });
  return { buttons, open, filters };
}

test("only the MPS grid receives the two coordinator shortcuts", () => {
  expect(toolbar().buttons.map(button => button.textContent)).toEqual(["Warehouse plans", "Supply proposals"]);
  expect(toolbar("mrp.forecast", "list").buttons).toEqual([]);
  expect(toolbar("mrp.plan", "grid").buttons).toEqual([]);
});

test("opens the installed actions with the warehouse at click time and preserves the caller's company context", () => {
  const { buttons, open, filters } = toolbar();
  filters.push(["warehouse_id", "=", 17], ["product_id", "=", 48], ["company_id", "=", 15]);
  buttons[0]!.click();
  expect(open).toHaveBeenLastCalledWith({ xmlId: "mrp_planning.plan_action", viewMode: "list",
    domain: [["warehouse_id", "=", 17], ["company_id", "=", 15]], context: { default_warehouse_id: 17 } });
  filters.splice(0, filters.length, ["warehouse_id", "in", [17, 22]]);
  buttons[1]!.click();
  expect(open).toHaveBeenLastCalledWith({ xmlId: "mrp_planning.proposal_action", viewMode: "list",
    domain: [["plan_id.warehouse_id", "in", [17, 22]]], context: {} });
});

test("combined search conditions keep the warehouse scope valid on the destination model", () => {
  const { buttons, filters, open } = toolbar();
  filters.push("|", "&", ["warehouse_id", "=", 1], ["product_id", "=", 8], ["warehouse_id", "=", 2]);
  buttons[1]!.click();
  expect(open).toHaveBeenLastCalledWith(expect.objectContaining({
    domain: ["|", ["plan_id.warehouse_id", "=", 1], ["plan_id.warehouse_id", "=", 2]], context: {},
  }));
  filters.splice(0, filters.length, "!", "&", ["warehouse_id", "=", 5], ["product_id", "=", 8]);
  buttons[0]!.click();
  expect(open).toHaveBeenLastCalledWith(expect.objectContaining({ domain: [], context: {} }));
  filters.splice(0, filters.length, "!", ["warehouse_id", "in", [5]]);
  buttons[0]!.click();
  expect(open).toHaveBeenLastCalledWith(expect.objectContaining({ domain: ["!", ["warehouse_id", "in", [5]]] }));
  filters.splice(0);
  buttons[1]!.click();
  expect(open).toHaveBeenLastCalledWith(expect.objectContaining({ domain: [], context: {} }));
});

test("the action labels follow the active user language", () => {
  try {
    setClientLanguage("id_ID");
    expect(toolbar().buttons.map(button => button.textContent)).toEqual(["Rencana gudang", "Usulan pasokan"]);
  } finally {
    setClientLanguage("en_US");
  }
});
