/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
export function dashboardMetrics(data: Record<string, unknown>): HTMLElement | null {
  const { dimensions, records, measures } = data;
  if (!Array.isArray(dimensions) || dimensions.length || !Array.isArray(records) || records.length !== 1
    || !Array.isArray(measures) || !measures.length) return null;
  const row: unknown = records[0];
  if (!row || typeof row !== "object") throw new Error("A dashboard needs one aggregate result.");
  const metrics = document.createElement("dl");
  metrics.className = "studio-metrics";
  for (const measure of measures) {
    if (!measure || typeof measure.key !== "string" || !Object.hasOwn(row, measure.key)) {
      throw new Error("The ERP result is missing a dashboard measure.");
    }
    const value = (row as Record<string, unknown>)[measure.key];
    if (value !== null && typeof value !== "number" && typeof value !== "string" && value !== false) {
      throw new Error("The ERP result contains an invalid dashboard value.");
    }
    const name = document.createElement("dt"), amount = document.createElement("dd");
    name.textContent = typeof measure.label === "string" && measure.label !== measure.key ? measure.label
      : measure.key.split(":").map((part: string) => part === "id" ? "ID" : part.replaceAll("_"," ").replace(/^./,c=>c.toUpperCase())).join(" · ");
    amount.textContent = value === null || value === false ? "—" : String(value);
    const metric = document.createElement("div");
    metric.append(name,amount); metrics.append(metric);
  }
  return metrics;
}
