/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import type { ClientActionRedirectEnvironment } from "@erpforall/client";
import catalogXml from "../../views/capabilities.xml?raw";
import { catalogBookmark } from "../src/capabilities";

const xml = new DOMParser().parseFromString(catalogXml, "application/xml");
function field(record: Element, name: string) {
  const value = record.querySelector(`field[name="${name}"]`);
  if (!value) throw new Error(`Missing ${name} on ${record.id}`);
  return value;
}

test.each(["tool", "skill"] as const)("both %s menus use the standard list, search and record form", kind => {
  expect(xml.querySelector("parsererror")).toBeNull();
  const target = `${kind}_catalog_action`;
  for (const id of [`${kind}s_menu`, `workspace_${kind}s_menu`]) {
    expect(xml.getElementById(id)?.getAttribute("action")).toBe(target);
  }
  const action = xml.getElementById(target)!;
  expect(action.getAttribute("model")).toBe("ir.actions.act_window");
  expect(field(action, "res_model").textContent).toBe("ai.capability");
  expect(field(action, "view_mode").textContent).toBe("list,form");
  expect(field(action, "domain").textContent).toBe(`[('kind', '=', '${kind}'), ('catalog_visible', '=', True)]`);
  for (const [ref, view] of [["view_id", "list"], ["search_view_id", "search"]]) {
    const viewId = field(action, ref).getAttribute("ref")!;
    expect(xml.getElementById(viewId)?.querySelector(`field[name="arch"] > ${view}`)).toBeTruthy();
  }
  const form = xml.querySelector("#capability_form form");
  expect(form?.getAttribute("edit")).toBe("false");
  expect(form?.querySelector('header button[name="action_open_configure"]')).toBeTruthy();
});

function bookmark(result: unknown) {
  const call = vi.fn().mockResolvedValue(result);
  const env = {
    route: { action: "603", menu: "699", cids: "1,12", debug: "1" },
    rpc: { call }, context: { allowed_company_ids: [1, 12] }, signal: new AbortController().signal,
  } as unknown as ClientActionRedirectEnvironment;
  return { env, call };
}
test.each(["tool", "skill"] as const)("legacy %s bookmarks open the authorized window in the same companies", async kind => {
  const { env, call } = bookmark({ wire_major: 1, target: "current", model: "ai.capability", id: 106 });
  await expect(catalogBookmark(env, kind)).resolves.toEqual({ ...env.route, action: "106" });
  expect(call).toHaveBeenCalledWith("ir.actions.act_window", "erp_load_web_action_ref",
    { xml_id: `ai_base.${kind}_catalog_action`, context: env.context }, { signal: env.signal });
});
test("refuses an unexpected bookmark destination", async () => {
  const { env } = bookmark({ wire_major: 1, target: "current", model: "ai.route", id: 2 });
  await expect(catalogBookmark(env, "tool")).rejects.toThrow("catalog action");
});
