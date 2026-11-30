/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
export interface Allocation {
  accounts: number[];
  percent: string;
}
export interface Dimension {
  id: number;
  name: string;
  default_applicability: string;
}
export interface DimensionValue {
  id: number;
  name: string;
  code?: string | false;
  plan_id: unknown;
}
export function relationId(value: unknown): number | undefined {
  const id = Array.isArray(value)
    ? value[0]
    : value && typeof value === "object" && "id" in value
      ? value.id
      : value;
  return typeof id === "number" && Number.isSafeInteger(id) && id > 0
    ? id
    : undefined;
}

export function allocations(value: unknown): Allocation[] {
  if (value === false || value == null || value === "") return [];
  if (typeof value !== "object" || Array.isArray(value))
    throw new Error("Invalid stored analytic distribution.");
  return Object.entries(value).map(([key, percent]) => {
    if (
      !/^[1-9]\d*(,[1-9]\d*)*$/.test(key) ||
      !(typeof percent === "number" || typeof percent === "string")
    ) {
      throw new Error("Invalid stored analytic combination.");
    }
    const accounts = key.split(",").map(Number);
    if (!accounts.every((id) => relationId(id) !== undefined))
      throw new Error("Invalid stored dimension value.");
    return { accounts, percent: String(percent) };
  });
}

/** Percentages use the same six decimal places as the posting engine. */
export function percentUnits(text: string): number | undefined {
  const match = /^(\d{1,3})(?:\.(\d{1,6}))?$/.exec(text.trim());
  return match
    ? Number(match[1]) * 1000000 + Number((match[2] ?? "").padEnd(6, "0"))
    : undefined;
}

export function distribution(
  rows: Allocation[],
  plans: Dimension[],
  values: Map<number, DimensionValue>,
): Record<string, number> {
  const output: Record<string, number> = {};
  let total = 0;
  for (const row of rows) {
    const units = percentUnits(row.percent);
    if (units === undefined || units <= 0 || units > 100000000)
      throw new Error(
        "Enter a percentage between 0 and 100 with up to six decimal places.",
      );
    if (!row.accounts.length)
      throw new Error("Choose a dimension value for each allocation.");
    const seen = new Set<number>();
    for (const id of row.accounts) {
      const plan = relationId(values.get(id)?.plan_id);
      if (
        !plan ||
        !plans.some(
          (p) => p.id === plan && p.default_applicability !== "unavailable",
        )
      )
        throw new Error("A selected value is unavailable in this company.");
      if (seen.has(plan))
        throw new Error("Choose one value per dimension in each allocation.");
      seen.add(plan);
    }
    if (
      plans.some(
        (plan) =>
          plan.default_applicability === "mandatory" && !seen.has(plan.id),
      )
    )
      throw new Error("Choose a value for each required dimension.");
    const key = [...row.accounts].sort((a, b) => a - b).join(",");
    if (Object.hasOwn(output, key))
      throw new Error(
        "This combination appears twice. Combine its percentages in one row.",
      );
    output[key] = units / 1000000;
    total += units;
  }
  // Empty is the explicit way back to the source's existing default assignment.
  if (rows.length && total !== 100000000)
    throw new Error("The allocations must total 100%.");
  return output;
}
