/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import type { ClientActionEnvironment } from "@erpforall/client";
import { dashboard } from "../src/client.js";
import leaveStyles from "../src/leave.css?raw";

function scene(
  value: unknown,
  requests: unknown[] = [],
  holidays: unknown[] = [],
) {
  const host = document.createElement("main"),
    openDraft = vi.fn(async () => {});
  const call = vi.fn(async (model: string, method: string) =>
    method === "my_balances"
      ? value
      : model === "hr.leave.request"
        ? requests
        : holidays,
  );
  const env = {
    host,
    currentCompanyId: 3,
    editorLocale: { lang: "en_US", tz: "UTC" },
    openMenuAction: vi.fn(),
    openDraft,
    rpc: { call },
    run: (f: () => Promise<void>) => void f(),
  } as unknown as ClientActionEnvironment;
  return { env, host, openDraft, call };
}

test("balances and request navigation share the selected company", async () => {
  const { env, host, openDraft, call } = scene({
    employee_id: 19,
    date: "2026-11-30",
    balances: [{ id: 1, name: "Annual leave", minutes: 1440 }],
  });
  const handle = await dashboard(env);
  expect(host.querySelector("dd")?.textContent).toBe("24 hours available");
  expect(call).toHaveBeenCalledWith(
    "hr.leave.request",
    "my_balances",
    expect.objectContaining({
      context: expect.objectContaining({ allowed_company_ids: [3] }),
    }),
    expect.anything(),
  );
  host.querySelector("button")!.click();
  expect(openDraft).toHaveBeenCalledWith("hr_leave.my_requests", {});
  handle.dispose();
  expect(host.children).toHaveLength(0);
});
test("unlinked accounts get a recovery instruction", async () => {
  const { env, host } = scene({ employee_id: null, balances: [] });
  await dashboard(env);
  expect(host.querySelector('[role="status"]')?.textContent).toContain(
    "Ask HR",
  );
  expect(host.querySelector("button")?.disabled).toBe(true);
});

test("a successful load hides Retry even with shared ERP button styles", async () => {
  const { env, host } = scene({
    employee_id: 19,
    date: "2026-11-30",
    balances: [],
  });
  const css = document.createElement("style");
  css.textContent = ".erp-button { display: inline-flex; }" + leaveStyles;
  document.head.append(css);
  document.body.append(host);
  try {
    const handle = await dashboard(env);
    const retry = [...host.querySelectorAll("button")].find(
      (b) => b.textContent === "Retry",
    )!;
    expect(getComputedStyle(retry).display).toBe("none");
    expect(
      host
        .querySelector("header button")
        ?.classList.contains("erp-button-primary"),
    ).toBe(true);
    handle.dispose();
  } finally {
    host.remove();
    css.remove();
  }
});

test("recent decisions and company-wide holidays use the employee and company time frame", async () => {
  const { env, host, call } = scene(
    { employee_id: 19, date: "2026-11-30", balances: [] },
    [
      {
        name: "Annual leave",
        start_on: "2026-12-02",
        end_on: "2026-12-03",
        state: "hr",
      },
    ],
    [{ name: "Company closure", day: "2026-12-31" }],
  );
  const handle = await dashboard(env);
  expect(host.textContent).toContain("Waiting for HR");
  expect(host.textContent).toContain("Company closure");
  expect(call).toHaveBeenCalledWith(
    "hr.leave.holiday",
    "search_read",
    expect.objectContaining({
      domain: [
        ["company_id", "=", 3],
        ["location_id", "=", false],
        ["day", ">=", "2026-11-30"],
      ],
    }),
    expect.anything(),
  );
  handle.dispose();
});
