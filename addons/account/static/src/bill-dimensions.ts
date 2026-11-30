/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import {
  allocations,
  relationId,
} from "../../../analytic/static/src/distribution.js";

export type AllocationMode = "percent" | "amount";
export interface BillAssignment {
  accounts: number[];
  value: string;
}
export interface BillAllocation {
  mode: AllocationMode;
  rows: BillAssignment[];
}

function decimal(text: string): { digits: bigint; scale: number } {
  if (!/^\d{1,29}(?:\.\d{1,28})?$/.test(text))
    throw new Error("Enter a decimal amount.");
  return {
    digits: BigInt(text.replace(".", "")),
    scale: text.split(".")[1]?.length ?? 0,
  };
}
function format(units: bigint, scale: number): string {
  const digits = (units < 0n ? -units : units)
    .toString()
    .padStart(scale + 1, "0");
  const text = scale
    ? (digits.slice(0, -scale) + "." + digits.slice(-scale)).replace(
        /\.?0+$/,
        "",
      )
    : digits;
  return (units < 0n ? "-" : "") + (text || "0");
}
/** Keep monetary strings exact when grouping for the operator's locale. */
export function decimalFormatter(
  language?: string,
): (amount: string) => string {
  const locale = language?.replaceAll("_", "-");
  const formatter = new Intl.NumberFormat(locale);
  const separator = formatter
    .formatToParts(1.1)
    .find((p) => p.type === "decimal")!.value;
  return (amount) => {
    const [, sign, whole, fraction] =
      /^(-?)(\d+)(?:\.(\d+))?$/.exec(amount) ?? [];
    if (whole === undefined) throw new Error("Invalid monetary value.");
    return (
      (sign ?? "") +
      formatter.format(BigInt(whole)) +
      (fraction ? separator + fraction : "")
    );
  };
}
/** Difference between two unsigned monetary amounts, retaining their full decimal precision. */
export function remainingAmount(due: string, payment: string): string {
  const a = decimal(due),
    b = decimal(payment);
  const scale = Math.max(a.scale, b.scale);
  return format(
    a.digits * 10n ** BigInt(scale - a.scale) -
      b.digits * 10n ** BigInt(scale - b.scale),
    scale,
  );
}
export function allocationTotals(draft: BillAllocation, subtotal: string) {
  const limit = decimal(
    draft.mode === "percent" ? "100" : subtotal.replace(/^-/, ""),
  );
  const entries = draft.rows.map((r) => decimal(r.value));
  const scale = entries.reduce((s, v) => Math.max(s, v.scale), limit.scale);
  const units = (v: ReturnType<typeof decimal>) =>
    v.digits * 10n ** BigInt(scale - v.scale);
  const total = entries.reduce((n, v) => n + units(v), 0n);
  return {
    allocated: format(total, scale),
    remaining: format(units(limit) - total, scale),
  };
}
/** Display the total amount assigned by a partial percentage on the document currency grid.
 * Round only the aggregate for the draft summary. The journal preview supplies final GL rows. */
export function percentageAmounts(
  subtotal: string,
  percentage: string,
  rounding: string,
) {
  const base = decimal(subtotal.replace(/^-/, ""));
  const weight = decimal(percentage);
  const grid = decimal(rounding);
  if (!grid.digits) throw new Error("Invalid currency rounding.");
  const scale = Math.max(base.scale, grid.scale);
  const absolute = base.digits * 10n ** BigInt(scale - base.scale);
  const increment = grid.digits * 10n ** BigInt(scale - grid.scale);
  const divisor = 100n * 10n ** BigInt(weight.scale) * increment;
  const numerator = absolute * weight.digits;
  const rounded = ((2n * numerator + divisor) / (2n * divisor)) * increment;
  return {
    allocated: format(rounded, scale),
    remaining: format(absolute - rounded, scale),
  };
}

/** Apportion the displayed assigned total in whole currency increments, using the same
 * canonical combination order as posting for ties. Rows still being edited may be partial. */
export function percentageShares(
  subtotal: string,
  rows: BillAssignment[],
  rounding: string,
) {
  const base = decimal(subtotal.replace(/^-/, "")),
    grid = decimal(rounding);
  if (!grid.digits) throw new Error("Invalid currency rounding.");
  const weights = rows.map((r) => decimal(r.value));
  const precision = weights.reduce((acc, v) => Math.max(acc, v.scale), 0);
  const divisor = grid.digits * 100n * 10n ** BigInt(base.scale + precision);
  const parts = weights.map((v, i) => {
    const units =
      base.digits * v.digits * 10n ** BigInt(grid.scale + precision - v.scale);
    return {
      i,
      units,
      whole: units / divisor,
      remainder: units % divisor,
      ids: [...rows[i]!.accounts].sort((a, b) => a - b),
    };
  });
  const target =
    (2n * parts.reduce((sum, p) => sum + p.units, 0n) + divisor) /
    (2n * divisor);
  const extra = Number(target - parts.reduce((sum, p) => sum + p.whole, 0n));
  const ranked = [...parts].sort((a, b) => {
    if (a.remainder !== b.remainder) return a.remainder > b.remainder ? -1 : 1;
    for (let i = 0; i < Math.min(a.ids.length, b.ids.length); i++) {
      const difference = a.ids[i]! - b.ids[i]!;
      if (difference) return difference;
    }
    return a.ids.length - b.ids.length || a.i - b.i;
  });
  for (const p of ranked.slice(0, extra)) p.whole++;
  return parts.map((p) => format(p.whole * grid.digits, grid.scale));
}
export function draftDocument(draft: BillAllocation): BillAllocation {
  const seen = new Set<string>();
  if (draft.rows.length > 1000)
    throw new Error("Use at most 1,000 assignments.");
  const rows = draft.rows.map((row) => {
    const accounts = [...row.accounts].sort((a, b) => a - b);
    if (
      !accounts.length ||
      accounts.length > 64 ||
      !accounts.every((id) => relationId(id)) ||
      new Set(accounts).size !== accounts.length
    )
      throw new Error(
        "Choose distinct saved dimension values for each assignment.",
      );
    const key = accounts.join(",");
    if (seen.has(key)) throw new Error("This combination appears twice.");
    seen.add(key);
    const value = row.value.trim();
    const n = decimal(value);
    if (n.digits === 0n) throw new Error("Enter a positive assignment value.");
    if (
      draft.mode === "percent" &&
      (n.digits > 100n * 10n ** BigInt(n.scale) ||
        (value.split(".")[1] ?? "").replace(/0+$/, "").length > 6)
    )
      throw new Error(
        "Enter a percentage up to 100 with at most six decimal places.",
      );
    return { accounts, value };
  });
  return { mode: draft.mode, rows };
}
export function allocationDraft(
  value: unknown,
  inherited: unknown,
  scalar: unknown,
): BillAllocation {
  if (value != null && value !== false) {
    if (
      typeof value !== "object" ||
      !("mode" in value) ||
      (value.mode !== "amount" && value.mode !== "percent") ||
      !("rows" in value) ||
      !Array.isArray(value.rows)
    )
      throw new Error("Invalid saved bill allocation.");
    return draftDocument({
      mode: value.mode,
      rows: value.rows.map((row: unknown) => {
        if (
          !row ||
          typeof row !== "object" ||
          !("accounts" in row) ||
          !Array.isArray(row.accounts) ||
          !("value" in row) ||
          typeof row.value !== "string"
        )
          throw new Error("Invalid saved bill assignment.");
        return { accounts: row.accounts, value: row.value };
      }),
    });
  }
  const rows = allocations(inherited).map((r) => ({
    accounts: r.accounts,
    value: r.percent,
  }));
  const id = relationId(scalar);
  return {
    mode: "percent",
    rows: rows.length || !id ? rows : [{ accounts: [id], value: "100" }],
  };
}
