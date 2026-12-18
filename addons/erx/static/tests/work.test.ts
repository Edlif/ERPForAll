/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import type { ClientActionEnvironment } from "@erpforall/client";
import { work } from "../src/work.js";

const snapshot = {
  activity_counter: 3,
  groups: [
    { model: "project.task", name: "Tasks", addon: "project",
      overdue_count: 0, today_count: 0, planned_count: 1, total_count: 0, activity_ids: [73] },
    { model: "stock.picking", name: "Transfers", addon: "stock",
      overdue_count: 2, today_count: 1, planned_count: 0, total_count: 3, activity_ids: [41, 51, 61] },
  ],
};
const reviews = { total: 7, items: [] };
const action = {
  type: "ir.actions.act_window", target: "current", name: "Transfers", res_model: "stock.picking",
  views: [[false, "list"], [false, "form"]], context: {}, domain: [["id", "in", [11, 12]]],
};
const context = { allowed_company_ids: [3], lang: "en_US", tz: "Asia/Jakarta" };

async function scene(initial: unknown = snapshot, approvals: unknown = reviews, restored: unknown = null, lang = context.lang) {
  const host = document.createElement("div");
  const open = vi.fn(), openApprovals = vi.fn(), openActivities = vi.fn();
  const call = vi.fn().mockResolvedValueOnce(initial);
  if (approvals !== null) call.mockResolvedValueOnce(approvals);
  const pending: Promise<void>[] = [];
  const handle = await work({
    host, restored, open, openActivities, ...(approvals === null ? {} : { openApprovals }), rpc: { call },
    currentCompanyId: 3, activeCompanyIds: [3, 5], companies: [{ id: 3, name: "Contoh" }],
    editorLocale: { lang, tz: context.tz }, run: (job: () => Promise<void>) => { pending.push(job()); },
  } as unknown as ClientActionEnvironment);
  const find = (selector: string) => host.querySelector<HTMLButtonElement>(selector)!;
  return { host, handle, open, openApprovals, openActivities, call, find, settled: () => Promise.all(pending.splice(0)) };
}

test("reads two independent native queues for the current company and keeps planned work separate", async () => {
  const { call, find, host, openActivities, openApprovals } = await scene();
  expect(call).toHaveBeenCalledWith("mail.activity", "erp_activity_groups", { context }, { signal: expect.any(AbortSignal) });
  expect(call).toHaveBeenCalledWith("ir.approval.request", "erp_queue",
    { scope: "activity", offset: 0, limit: 0, context }, { background: true });
  expect(Array.from(host.querySelectorAll(".erx-work-summary strong"), node => node.textContent)).toEqual(["3", "7"]);
  expect(find("li:first-child strong").textContent).toBe("Transfers");
  expect(find("li:first-child [data-state=planned]").tagName).toBe("SPAN");
  expect(find("li:last-child button").getAttribute("aria-label")).toBe("Tasks, Later, 1");
  expect(host.textContent).toContain("Recent open activities only");
  find(".erx-work-summary section:first-child button").click();
  find(".erx-work-summary section:last-child button").click();
  expect(openActivities).toHaveBeenCalledOnce();
  expect(openApprovals).toHaveBeenCalledOnce();
  expect(call).toHaveBeenCalledTimes(2);
});

test("only the server's validated list action opens and a double click starts one read", async () => {
  const { call, find, open, settled } = await scene(snapshot, null);
  call.mockResolvedValueOnce(action);
  const overdue = find("button[data-state=overdue]");
  overdue.click();
  overdue.click();
  await settled();
  expect(call).toHaveBeenCalledTimes(2);
  expect(call).toHaveBeenLastCalledWith("mail.activity", "erp_activity_group_action",
    { context, model: "stock.picking", state: "overdue" }, { signal: expect.any(AbortSignal) });
  expect(open).toHaveBeenCalledWith(action, { sourceCompanyId: 3 });
  call.mockResolvedValueOnce({ ...action, res_model: "project.task" });
  overdue.click();
  await settled();
  expect(open).toHaveBeenCalledOnce();
  expect(find("[role=alert]").textContent).toContain("stock.picking");
});

test("without Approvals, filters restore in Indonesian and never fetch sales or approvals", async () => {
  const { host, call, find, handle } = await scene(snapshot, null, "upcoming", "id_ID");
  expect(host.querySelectorAll(".erx-work-summary section")).toHaveLength(1);
  expect(find("h1").textContent).toBe("Pekerjaan saya");
  expect(find(".erx-work-choice [aria-pressed=true]").textContent).toBe("Mendatang");
  expect(host.querySelectorAll("li")).toHaveLength(1);
  expect(find("li strong").textContent).toBe("Tasks");
  find(".erx-work-choice button:nth-child(2)").click();
  expect(find("li strong").textContent).toBe("Transfers");
  expect(handle.captureState?.()).toBe("due");
  expect(call).toHaveBeenCalledTimes(1);
});

test("a broken source never looks empty and the other source remains usable", async () => {
  const { host, call, find, settled } = await scene({ ...snapshot, activity_counter: 4 });
  expect(find("[role=alert]").textContent).toContain("Inconsistent activity counts");
  expect(find(".erx-work-summary section:last-child strong").textContent).toBe("7");
  expect(host.querySelector(".erx-work-empty")).toBeNull();
  call.mockResolvedValueOnce({ activity_counter: 0, groups: [] }).mockResolvedValueOnce({ total: -1, items: [] });
  find("header button").click();
  await settled();
  expect(find(".erx-work-empty").textContent).toContain("No open activities in this snapshot");
  expect(find("[role=alert]").textContent).toContain("Invalid approval queue count");
});

test("a group action arriving after disposal never navigates", async () => {
  const { call, handle, host, find, open, settled } = await scene();
  call.mockResolvedValueOnce(action);
  find("button[data-state=overdue]").click();
  handle.dispose();
  await settled();
  expect(host.childElementCount).toBe(0);
  expect(open).not.toHaveBeenCalled();
});
