/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import type { ClientActionEnvironment } from "@erpforall/client";
import { capabilities } from "../src/capabilities";

function settings(kind: "skill" | "tool") {
  const host = document.createElement("div");
  const panel = document.createElement("header");
  panel.innerHTML = "<div data-control-actions></div><div data-control-search></div><div data-control-tools></div>";
  host.append(panel);
  const controls = panel.querySelector<HTMLElement>("[data-control-actions]")!;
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
      host, panel, controls,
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
  button("Product lookup").click();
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
  expect(host.querySelector(".ai-cap-settings,button,input")).toBeNull();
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

test("catalog navigation uses the shell slots and restores the filtered list", async () => {
  const {host, view, button} = settings("tool");
  await view;
  const search = host.querySelector<HTMLInputElement>("[data-control-search] input")!;
  expect(host.querySelector("[data-control-actions]")?.contains(button("Import tool"))).toBe(true);
  search.value = "nonexistent";
  search.dispatchEvent(new Event("input"));
  expect(host.querySelector(".list-table tbody")?.textContent).toBe("No matching tools.");
  search.value = "lookup";
  search.dispatchEvent(new Event("input"));
  button("Product lookup").click();
  expect(host.querySelector<HTMLElement>(".list-results")?.hidden).toBe(true);
  expect(host.querySelector(".content-sheet h2")?.textContent).toBe("Product lookup");
  button("Back to tools").click();
  expect(search.value).toBe("lookup");
  expect(host.querySelector<HTMLElement>(".list-results")?.hidden).toBe(false);
});
