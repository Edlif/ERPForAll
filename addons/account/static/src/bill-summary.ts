/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { type WidgetEnvironment } from "@erpforall/client";
import { relationId } from "../../../analytic/static/src/distribution.js";

export function relationLabel(value: unknown): string {
  if (Array.isArray(value) && typeof value[1] === "string") return value[1];
  if (
    value &&
    typeof value === "object" &&
    "display_name" in value &&
    typeof value.display_name === "string"
  )
    return value.display_name;
  return "";
}

export interface DimensionLabel {
  name: string;
  plan: string;
}
interface LabelBatch {
  ids: Set<number>;
  result: Promise<Map<number, DimensionLabel>>;
}
// Coalesce the visible cells of one render, with no names retained across refreshes, login
// changes or company switches. Opening an editor still loads the permitted options on demand.
const pending = new WeakMap<
  WidgetEnvironment["rpc"],
  Map<string, LabelBatch>
>();

export function billDimensionNames(env: WidgetEnvironment, ids: number[]) {
  const company =
    relationId(env.values?.["company_id"]) ??
    relationId(env.parentValues?.["company_id"]);
  const key = JSON.stringify([env.context, company]);
  let group = pending.get(env.rpc);
  if (!group) {
    group = new Map();
    pending.set(env.rpc, group);
  }
  let batch = group.get(key);
  if (!batch) {
    const wanted = new Set<number>();
    const result = Promise.resolve().then(async () => {
      group.delete(key);
      const all = [...wanted],
        names = new Map<number, DimensionLabel>();
      for (let i = 0; i < all.length; i += 200) {
        const domain: unknown[] = [["id", "in", all.slice(i, i + 200)]];
        if (company)
          domain.push(
            "|",
            ["company_id", "=", false],
            ["company_id", "=", company],
          );
        const rows = await env.rpc.call(
          "account.analytic.account",
          "search_read",
          {
            fields: ["id", "name", "plan_id"],
            domain,
            limit: 200,
            context: { ...env.context, active_test: false },
          },
        );
        if (!Array.isArray(rows))
          throw new Error("Invalid analytic dimension records.");
        for (const row of rows) {
          if (
            !row ||
            !Number.isSafeInteger(row.id) ||
            typeof row.name !== "string"
          )
            throw new Error("Invalid analytic dimension label.");
          const planName = Array.isArray(row.plan_id)
            ? row.plan_id[1]
            : row.plan_id?.display_name;
          names.set(row.id, {
            name: row.name,
            plan: typeof planName === "string" ? planName : "",
          });
        }
      }
      return names;
    });
    batch = { ids: wanted, result };
    group.set(key, batch);
  }
  for (const id of ids) batch.ids.add(id);
  return batch.result;
}
