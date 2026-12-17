/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { renderBarChart, renderLineChart } from "../canvas/canvas-chart.js";
import { renderRichTable } from "../canvas/canvas-table.js";
import { dashboardMetrics } from "../canvas/dashboard-metrics.js";
import { display, object } from "../surface-data.js";
import type { SurfaceHost } from "../surface.js";
import type { Layout, SurfaceNode } from "./catalog.js";

export function element<K extends keyof HTMLElementTagNameMap>(tag: K, text?: string) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
}
export function button(label: string, click: () => void) {
  const control = element("button", label);
  control.type = "button"; control.className = "erp-button"; control.onclick = click;
  return control;
}

/** Use the ERP query's exact values for metrics and detail. No totals are recomputed in the browser. */
export function renderPanel(node: SurfaceNode<"Table" | "Chart" | "Metric">, layout: Layout, host: SurfaceHost) {
  const spec = layout.surface.panels[node.panel]!;
  const title = node.title ?? spec.title;
  const data = layout.data()[node.panel]!;
  const records = (data["records"] as unknown[]).map(object);
  const group = element("section");
  group.className = "ai-surface-panel";
  group.append(element("h4", title));
  const source = element("div");
  source.className = "ai-surface-source";
  source.append(element("span", "ERP · " + spec.model));
  if (data["truncated"] === true) source.append(element("span", "Partial results"));
  if (host.openSource) {
    const domain = data["source_domain"] as unknown[];
    const choices = element("select");
    choices.setAttribute("aria-label", "Source group for " + title);
    if (spec.groupby.length && records.length && records.every(row => Array.isArray(row["__extra_domain"]))) {
      choices.append(element("option", "All matching records"));
      for (const row of records) choices.append(element("option", spec.groupby.map(key => display(row[key])).join(" · ")));
      source.append(choices);
    }
    const open = button("Open source records", () => {
      const extra = records[choices.selectedIndex - 1]?.["__extra_domain"];
      host.openSource!(title, spec.model, Array.isArray(extra) ? [...domain, ...extra] : domain);
    });
    open.className = "ai-workspace-reference";
    source.append(open);
  }
  group.append(source);
  if (!records.length) {
    group.append(element("p", "No matching records."));
  } else if (node.component === "Chart") {
    const raw = data["series"];
    if (!Array.isArray(raw) || !raw.length) throw new Error("This chart needs a numeric measure.");
    const series = raw.map(item => {
      const {label, value} = object(item);
      if (typeof label !== "string" || typeof value !== "number" || !Number.isFinite(value)) throw new Error("Invalid chart point.");
      return {label, value};
    });
    const chart = (node.variant ?? spec.visualization) === "line" ? renderLineChart : renderBarChart;
    const unit = typeof data["unit"] === "string" ? data["unit"] : undefined;
    group.append(chart({title, series, unit}));
  } else if (node.component === "Metric") {
    const metrics = dashboardMetrics(data);
    if (!metrics) throw new Error("This metric needs an ungrouped result.");
    group.append(metrics);
  } else {
    const columns = [...spec.groupby, ...spec.aggregates];
    const rows = records.map(row => columns.map(key => {
      if (!Object.hasOwn(row, key)) throw new Error("A report column is missing.");
      return Array.isArray(row[key]) ? display(row[key]) : row[key];
    }));
    const labels: Record<string, unknown> = data["labels"] ? object(data["labels"]) : {};
    const headers = columns.map(key => ({key, label: typeof labels[key] === "string" ? labels[key] : key}));
    const table = renderRichTable({title, columns: headers, rows, allowExport: false});
    table.querySelector("table")?.setAttribute("aria-label", title);
    group.append(table);
  }
  return group;
}
