/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test } from "vitest";
import type { WidgetEnvironment } from "@erpforall/client";
import { receiptWidget } from "../src/client.js";

test("a receipt offers rear-camera capture alongside ordinary file upload", () => {
  const field = receiptWidget({
    field: { name: "receipt", label: "Receipt", kind: "binary" },
    mode: "edit", viewContext: "form", value: false, context: {},
    change: () => {}, changeValues: () => {}, values: {}, fields: [],
  } as unknown as WidgetEnvironment);
  try {
    expect(field.node.querySelector('input[capture="environment"]')).toBeTruthy();
    expect(field.node.querySelector('input[name="receipt"]')).toBeTruthy();
    expect(field.node.textContent).toContain("Take photo");
  } finally { field.dispose(); }
});

test("a stored receipt retains its upload filename for preview and download", () => {
  const widget = receiptWidget({
    field: {name:"receipt",label:"Receipt",kind:"binary",readonly:true}, mode:"read", viewContext:"form",
    value:"1.20 Kb", model:"hr.expense", values:{id:2,receipt_name:"travel.pdf"}, fields:[],
    context:{}, change:()=>{}, changeValues:()=>{},
  } as unknown as WidgetEnvironment);
  try {
    expect(widget.node.querySelector(".field-binary-name")?.textContent).toBe("travel.pdf");
  } finally {widget.dispose();}
});
