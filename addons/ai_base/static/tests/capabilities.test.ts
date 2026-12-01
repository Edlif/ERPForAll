/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import type { ClientActionEnvironment } from "@erpforall/client";
import { capabilities } from "../src/capabilities";

function settings(kind: "skill" | "tool") {
  const host = document.createElement("div");
  const item = {
    key: "lookup",
    name: "Product lookup",
    description: "Read product information",
    target: "describe_model",
    source: "builtin",
    version: 1,
    effect: "read",
    enabled: true,
    default_enabled: true,
    override_mode: "inherit",
  };
  const call = vi.fn(async (_model: string, method: string) => {
    if (method === "catalog") return { company_id: 12, items: [item] };
    if (method === "history") return { events: [] };
    return item;
  });
  const view = capabilities(
    {
      host,
      currentCompanyId: 12,
      companies: [{ id: 12, name: "Company A" }],
      rpc: { call },
    } as unknown as ClientActionEnvironment,
    kind,
  );
  const button = (label: string) =>
    [...host.querySelectorAll("button")].find((b) => b.textContent === label)!;
  return { host, call, view, button };
}

test("saves the company override in the selected company and shows its audit history", async () => {
  const { host, call, view, button } = settings("tool");
  const handle = await view;
  const select = host.querySelector("select")!;
  select.value = "disabled";
  button("Save settings").click();
  await vi.waitFor(() => expect(host.textContent).toContain("Settings saved."));
  expect(call).toHaveBeenCalledWith("ai.capability", "configure", {
    kind: "tool",
    key: "lookup",
    default_enabled: true,
    override_mode: "disabled",
    context: { allowed_company_ids: [12] },
  });
  button("View history").click();
  await vi.waitFor(() =>
    expect(host.textContent).toContain("No changes recorded."),
  );
  handle.dispose();
  expect(host.childElementCount).toBe(0);
});

test("changing a skill after preview requires a new preview before saving", async () => {
  const { host, call, view, button } = settings("skill");
  await view;
  button("Import skill").click();
  const input = host.querySelector("textarea")!;
  const save = button("Save draft");
  expect(save.disabled).toBe(true);
  input.value = "first";
  button("Preview").click();
  await vi.waitFor(() => expect(save.disabled).toBe(false));
  input.value = "changed";
  input.dispatchEvent(new Event("input"));
  expect(save.disabled).toBe(true);
  button("Preview").click();
  await vi.waitFor(() => expect(save.disabled).toBe(false));
  save.click();
  await vi.waitFor(() =>
    expect(call).toHaveBeenCalledWith("ai.capability", "save_draft", {
      kind: "skill",
      content: "changed",
      context: { allowed_company_ids: [12] },
    }),
  );
});
