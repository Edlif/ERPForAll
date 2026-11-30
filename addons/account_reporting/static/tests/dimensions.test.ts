/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { it, expect } from "vitest";
import { drillDomain } from "../src/client.js";
it("keeps the report period, company and filters while drilling an unassigned axis", () => {
  const summary = {
    company_id: 2,
    currency: "IDR",
    labels: {},
    cells: [],
    total: "100",
    domain: [
      ["company_id", "=", 2],
      ["date", ">=", "2026-11-01"],
      ["dimension_ids", "any", [["account_id", "=", 33]]],
    ],
  };
  expect(
    drillDomain(summary, 1, 2, { row: 11, column: 0, items: 2, amount: "100" }),
  ).toEqual([
    ...summary.domain,
    [
      "dimension_ids",
      "any",
      [
        ["plan_id", "=", 1],
        ["account_id", "=", 11],
      ],
    ],
    ["dimension_ids", "not any", [["plan_id", "=", 2]]],
  ]);
  expect(
    drillDomain(summary, 1, 0, { row: 11, column: 0, items: 2, amount: "100" }),
  ).toHaveLength(summary.domain.length + 1);
});
