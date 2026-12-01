/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, it } from "vitest";
import { ledgerDrillDomain, postedDimensionLabel } from "../src/ledger-dimensions.js";

it("keeps the search, posted/company scope and exact dimension when drilling", () => {
  const base = [
    ["company_id", "=", 8],
    ["parent_state", "=", "posted"],
  ];
  expect(ledgerDrillDomain(base, 0, 15)).toEqual([
    ...base,
    ["dimension_set_id", "=", 15],
  ]);
  expect(ledgerDrillDomain(base, 0, 0)).toEqual([
    ...base,
    ["dimension_set_id", "=", false],
  ]);
  expect(ledgerDrillDomain(base, 2, 17)).toEqual([
    ...base,
    [
      "dimension_set_id",
      "any",
      [
        [
          "member_ids",
          "any",
          [
            ["plan_id", "=", 2],
            ["account_id", "=", 17],
          ],
        ],
      ],
    ],
  ]);
  expect(ledgerDrillDomain(base, 2, 0)).toEqual([
    ...base,
    [
      "dimension_set_id",
      "not any",
      [["member_ids", "any", [["plan_id", "=", 2]]]],
    ],
  ]);
  expect(base).toHaveLength(2);
});

it("summarizes only an expanded view and opens the same posted/filtered records", async () => {
  const { createLedgerHeader } = await import("../src/ledger-dimensions.js");
  const { vi } = await import("vitest");
  const { waitFor } = vi;
  const openAction = vi.fn().mockResolvedValue(undefined);
  const filter = [["account_id", "=", 19]];
  const scoped = [
    ...filter,
    ["company_id", "=", 3],
    ["parent_state", "=", "posted"],
  ];
  const call = vi.fn(
    async (model: string, method: string, params: Record<string, unknown>) => {
      expect(params["context"]).toMatchObject({ allowed_company_ids: [3] });
      if (model === "account.analytic.plan")
        return [{ id: 7, name: "Department" }];
      expect([model, method]).toEqual([
        "account.move.line",
        "ledger_dimension_groups",
      ]);
      expect(JSON.parse(String(params["domain_json"]))).toEqual(filter);
      return {
        groups: [
          {
            id: 17,
            label: "Ops",
            debit: "9007199254740993.25",
            credit: "0",
            count: 3,
          },
        ],
        currency: "USD",
        digits: 2,
        domain: scoped,
      };
    },
  );
  const handle = createLedgerHeader({
    model: "account.move.line",
    title: "Journal Items",
    context: { lang: "en_US", allowed_company_ids: [3, 9] },
    currentCompanyId: 3,
    openAction,
    rpc: {
      call,
    } as unknown as import("@erpforall/client").ListHeaderEnvironment["rpc"],
  });
  const details = handle.element as HTMLDetailsElement;
  document.body.append(details);
  try {
    await handle.refresh(filter, { signal: new AbortController().signal });
    expect(call).not.toHaveBeenCalled();
    details.open = true;
    details.dispatchEvent(new Event("toggle"));
    await waitFor(() =>
      expect(details.textContent).toContain("9,007,199,254,740,993.25"),
    );
    const choices = details.querySelector("select")!;
    choices.value = "7";
    choices.dispatchEvent(new Event("change"));
    await waitFor(() =>
      expect(details.querySelector("tbody button")).not.toBeNull(),
    );
    (details.querySelector("tbody button") as HTMLButtonElement).click();
    expect(openAction).toHaveBeenCalledWith({
      xmlId: "account.action_account_moves_all",
      viewMode: "list",
      context: {},
      domain: ledgerDrillDomain(scoped, 7, 17),
    });
  } finally {
    handle.dispose();
  }
});


it("labels stored dimension sets and explicitly identifies historical items without a set", () => {
  expect(postedDimensionLabel([8, "Ops / Alpha"])).toBe("Ops / Alpha");
  expect(postedDimensionLabel({ id: 8, display_name: "Ops / Alpha" })).toBe("Ops / Alpha");
  expect(postedDimensionLabel(false)).toBe("No ledger dimensions");
});
