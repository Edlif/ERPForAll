/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { it, expect } from "vitest";
import { drillDomain, numberText } from "../src/client.js";
it("keeps the report period, company and filters while drilling an unassigned axis", () => {
  const summary = {
    company_id: 2,
    currency: "IDR",
    currency_digits: 0,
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

it("retains the accounting currency precision without rounding large integers to binary floats", () => {
  expect(numberText("-40", "en_US", 2)).toBe("-40.00");
  expect(numberText("12345678901234567891.120000", "en_US", 2)).toBe("12,345,678,901,234,567,891.12");
  expect(numberText("400", "id_ID", 0)).toBe("400");
});
