/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button, el } from "./dom.js";
import { array, integer, object, type Field, type View } from "./metadata.js";
import { specification } from "./record.js";
import { t } from "./translate.js";
import { ClientError, type RpcClient } from "./transport.js";

interface GridOptions {
  rpc: Pick<RpcClient, "call">;
  model: string;
  view: View;
  context: Record<string, unknown>;
  domain: () => unknown[];
  run: (task: () => Promise<void>) => void;
  open?: (id: number) => void;
}
interface Dimension { key: number | string; label: string }

function dimension(field: Field, value: unknown): Dimension {
  if (value === false || value == null) return { key: "", label: "—" };
  if (field.kind === "many2one") {
    const record = object(value, field.label);
    const id = integer(record["id"], field.label);
    return { key: id, label: String(record["display_name"] || ("#" + id)) };
  }
  if (typeof value !== "string") throw new ClientError("server", t("Invalid grid row."));
  const label = field.selection?.find(([key]) => key === value)?.[1] ?? value;
  return { key: value, label };
}

const PAGE = 96;
function numericInput(text: string, field: Field): string | number {
  if (field.kind === "integer" && /^-?\d+$/.test(text) && Number.isSafeInteger(Number(text))) return Number(text);
  if (field.kind === "float" && /^-?(?:\d+(?:\.\d*)?|\.\d+)$/.test(text)) return text;
  throw new ClientError("validation", t("Enter a numeric value."));
}

/** One row per dimension tuple and one column per stored period. Values remain exact on edit. */
export function mountPeriodGrid(opts: GridOptions) {
  const grid = opts.view.nodes[0];
  if (grid?.kind !== "grid") throw new ClientError("server", t("Missing period grid definition."));
  const {row, scope, period, measure, edit} = grid;
  const element = el("section", undefined, "period-grid");
  const tools = el("div", undefined, "control-panel-tools");
  const content = el("div", undefined, "period-grid-scroll");
  const status = el("span");
  status.setAttribute("role", "status");
  let offset = 0, generation = 0;
  const previous = button(t("Previous"), () => opts.run(() => page(Math.max(0, offset - PAGE))), "btn");
  const next = button(t("Next"), () => opts.run(() => page(offset + PAGE)), "btn");
  const refresh = button(t("Refresh"), () => opts.run(() => page(offset)), "btn");
  tools.append(previous, status, next, refresh);
  element.append(tools, content);
  const spec = specification(opts.view.fields);
  const order = [scope?.name, row.name, period.name, "id"].filter(Boolean).join(",");
  async function page(start: number): Promise<void> {
    const token = ++generation;
    const response = object(await opts.rpc.call(opts.model, "web_search_read", {
      domain: opts.domain(), specification: spec, offset: start, limit: PAGE,
      order, context: opts.context,
    }));
    if (token !== generation) return;
    const records = array(response["records"], "grid records").map(r => object(r));
    const total = integer(response["length"], "grid count");
    if (start && start >= total) return page(Math.max(0, Math.floor((total - 1) / PAGE) * PAGE));
    offset = start;
    previous.disabled = offset === 0;
    next.disabled = offset + records.length >= total;
    status.textContent = records.length ? `${start + 1}–${start + records.length} / ${total}` : "0";
    const groups = new Map<string, { labels: string[]; cells: Map<string, Record<string, unknown>> }>();
    const periods = new Set<string>();
    for (const record of records) {
      const dimensions = [row, ...(scope ? [scope] : [])].map(f => dimension(f, record[f.name]));
      const key = JSON.stringify(dimensions.map(d => d.key));
      const group = groups.get(key) ?? { labels: dimensions.map(d => d.label), cells: new Map() };
      const date = record[period.name];
      if (typeof date !== "string" || !/^\d{4}-\d\d-\d\d$/.test(date)) throw new ClientError("validation", t("Each grid record needs a period date."));
      if (group.cells.has(date)) throw new ClientError("validation", t("Multiple records match one grid cell. Narrow the search or add a scope dimension."));
      group.cells.set(date, record); groups.set(key, group); periods.add(date);
    }
    if (!records.length) { content.replaceChildren(el("p", t("No records match this period grid."))); return; }
    const dates = [...periods].sort();
    const table = el("table", undefined, "period-grid-table");
    table.setAttribute("aria-label", measure.label);
    const heading = table.createTHead().insertRow();
    for (const label of [row.label, ...(scope ? [scope.label] : []), ...dates]) {
      const th = el("th", label); th.scope = "col"; heading.append(th);
    }
    const body = table.createTBody();
    for (const group of groups.values()) {
      const tr = body.insertRow();
      for (const label of group.labels) { const th = el("th", label); th.scope = "row"; tr.append(th); }
      for (const date of dates) {
        const td = tr.insertCell();
        const record = group.cells.get(date);
        if (!record) { td.textContent = "—"; continue; }
        const id = integer(record["id"], "grid cell id");
        let previousValue = record[measure.name];
        const asText = (v: unknown) => v == null || v === false ? "" : String(v);
        if (!edit) {
          if (opts.open) td.append(button(asText(previousValue), () => opts.open?.(id), "btn-link"));
          else td.textContent = asText(previousValue);
          continue;
        }
        const input = el("input"); input.type = "text"; input.inputMode = "decimal";
        input.setAttribute("aria-label", [...group.labels, date, measure.label].join(", "));
        input.value = asText(previousValue);
        input.addEventListener("change", () => {
          if (input.readOnly || input.value === asText(previousValue)) return;
          input.readOnly = true;
          opts.run(async () => {
            try {
              const value = numericInput(input.value.trim(), measure);
              const result = array(await opts.rpc.call(opts.model, "web_save", {
                ids: [id], vals: { [measure.name]: value }, expected: { [measure.name]: previousValue },
                specification: { [measure.name]: {} }, context: opts.context,
              }, { write: true }), "saved grid record");
              if (result.length !== 1) throw new ClientError("server", t("Missing saved grid value."));
              previousValue = object(result[0])[measure.name];
              input.value = asText(previousValue);
              input.removeAttribute("aria-invalid");
            } catch (error) {
              input.setAttribute("aria-invalid", "true");
              throw error;
            } finally { input.readOnly = false; }
          });
        });
        input.addEventListener("keydown", e => {
          if (e.key === "Escape") { input.value = asText(previousValue); input.removeAttribute("aria-invalid"); input.blur(); }
          if (e.key === "Enter") { e.preventDefault(); input.blur(); }
          if (e.key === "ArrowUp" || e.key === "ArrowDown") {
            const delta = e.key === "ArrowUp" ? -1 : 1;
            const target = body.rows[tr.sectionRowIndex + delta]?.cells[td.cellIndex]?.querySelector("input");
            if (target) { e.preventDefault(); target.focus(); }
          }
        });
        td.append(input);
      }
    }
    content.replaceChildren(table);
  }
  return { element, reload: () => page(0), dispose: () => { generation++; } };
}
