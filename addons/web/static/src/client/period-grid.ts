/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { DateTime } from "luxon";
import { button, el } from "./dom.js";
import { icon } from "./icons.js";
import { noContentHelp } from "./message-widgets.js";
import { array, integer, object, type Field, type View } from "./metadata.js";
import { Pager } from "./pager.js";
import { specification } from "./record.js";
import "./period-grid-i18n.js";
import { t } from "./translate.js";
import { ClientError, type RpcClient } from "./transport.js";

interface GridOptions {
  rpc: Pick<RpcClient, "call">;
  model: string;
  view: View;
  context: Record<string, unknown>;
  domain: () => unknown[];
  filtered?: () => boolean;
  emptyHelp?: string;
  locale?: string;
  run: (task: () => Promise<void>) => void;
  open?: (id: number) => void;
}

interface Dimension { key: number | string; label: string }
type Cell = Record<string, unknown>;
interface GridRow { label: string; unit?: Dimension; cells: Map<string, Cell> }
interface Section { label?: string; rows: Map<Dimension["key"], GridRow> }

function dimension(field: Field, value: unknown): Dimension {
  if (value === false || value == null) return { key: "", label: "—" };
  if (field.kind === "many2one") {
    const record = object(value, field.label);
    const id = integer(record["id"], field.label);
    return { key: id, label: String(record["display_name"] || ("#" + id)) };
  }
  if (typeof value !== "string") throw new ClientError("server", t("Invalid grid row."));
  return { key: value, label: field.selection?.find(([key]) => key === value)?.[1] ?? value };
}

const PAGE = 96;
let nextGrid = 0;
function numericInput(text: string, field: Field): string | number {
  if (field.kind === "integer" && /^-?\d+$/.test(text) && Number.isSafeInteger(Number(text))) return Number(text);
  if (field.kind === "float" && /^-?(?:\d+(?:\.\d*)?|\.\d+)$/.test(text)) return text;
  throw new ClientError("validation", t("Enter a numeric value."));
}

const valueText = (value: unknown): string => value == null || value === false ? "" : String(value);

function valueCell(opts: GridOptions, field: Field, record: Cell, editable: boolean, label: string, date: string, afterSave: () => Promise<void>): HTMLElement {
  const id = integer(record["id"], "grid cell id");
  let previous = record[field.name];
  if (!editable) {
    if (!opts.open) return el("span", valueText(previous));
    const link = button(valueText(previous), () => opts.open?.(id), "btn-link");
    link.setAttribute("aria-label", t("{cell}: {value}", {cell: label, value: valueText(previous)}));
    return link;
  }
  const input = el("input");
  input.type = "text";
  input.inputMode = field.kind === "integer" ? "numeric" : "decimal";
  input.autocomplete = "off";
  input.dataset["period"] = date;
  input.setAttribute("aria-label", label);
  input.value = valueText(previous);
  input.addEventListener("change", () => {
    if (input.readOnly || input.value === valueText(previous)) return;
    input.readOnly = true;
    opts.run(async () => {
      try {
        const value = numericInput(input.value.trim(), field);
        const result = array(await opts.rpc.call(opts.model, "web_save", {
          ids: [id], vals: { [field.name]: value }, expected: { [field.name]: previous },
          specification: { [field.name]: {} }, context: opts.context,
        }, { write: true }), "saved grid record");
        if (result.length !== 1) throw new ClientError("server", t("Missing saved grid value."));
        previous = object(result[0])[field.name];
        input.value = valueText(previous);
        input.removeAttribute("aria-invalid");
      } catch (error) {
        input.setAttribute("aria-invalid", "true");
        throw error;
      } finally { input.readOnly = false; }
      await afterSave();
    });
  });
  input.addEventListener("keydown", e => {
    if (e.key === "Escape") {
      input.value = valueText(previous);
      input.removeAttribute("aria-invalid");
      input.blur();
    } else if (e.key === "Enter") {
      e.preventDefault();
      input.blur();
    } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      const cell = input.closest("td");
      const table = cell?.closest("table");
      if (!cell || !table || !(cell.parentElement instanceof HTMLTableRowElement)) return;
      const delta = e.key === "ArrowUp" ? -1 : 1;
      for (let index = cell.parentElement.rowIndex + delta; index >= 0 && index < table.rows.length; index += delta) {
        const target = table.rows[index]?.querySelector<HTMLInputElement>('input[data-period="' + date + '"]');
        if (target) { e.preventDefault(); target.focus(); break; }
      }
    }
  });
  return input;
}

/** One row per dimension tuple and one column per date. Paging counts underlying records. */
export function mountPeriodGrid(opts: GridOptions) {
  const grid = opts.view.nodes[0];
  if (grid?.kind !== "grid") throw new ClientError("server", t("Missing period grid definition."));
  const {row, scope, period, measure, edit, unit, available} = grid;
  const prefix = "period-grid-" + ++nextGrid;
  const metrics = grid.lines?.length ? grid.lines : [measure];
  const derived = metrics.filter(field => field.name !== measure.name);
  const multiple = metrics.length > 1;
  const weekly = grid.interval === "week";
  const locale = opts.locale ?? "en-US";
  const formatter = (fields: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(locale, {timeZone: "UTC", ...fields});
  const month = formatter({month: "long", year: "numeric"});
  const day = formatter({day: "numeric", weekday: "short"});
  const fullDate = formatter({dateStyle: "long"});
  const shortDate = formatter({day: "numeric", month: "short"});
  const element = el("section", undefined, "period-grid");
  element.setAttribute("aria-label", measure.label);
  const toolbar = el("header", undefined, "period-grid-toolbar");
  const title = el("h2", measure.label);
  const details = el("span", undefined, "period-grid-dates");
  const refresh = button("", () => opts.run(() => page(offset)), "period-grid-refresh");
  refresh.title = t("Refresh");
  refresh.setAttribute("aria-label", refresh.title);
  refresh.append(icon("refresh-cw"), el("span", refresh.title));
  const actions = el("div", undefined, "period-grid-actions");
  actions.append(refresh);
  const identity = el("div", undefined, "period-grid-title");
  identity.append(title, details);
  toolbar.append(identity, actions);
  const content = el("div", undefined, "period-grid-content");
  element.append(toolbar, content);
  const spec = specification(opts.view.fields);
  const order = [scope?.name, row.name, period.name, "id"].filter(Boolean).join(",");
  let offset = 0, generation = 0, activePage = 0, projectionRequest = 0, pager: Pager | undefined;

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

    // A month heading spans its date columns. Distinct row groups retain scope identity
    // even if two warehouses or products happen to have the same display name.
    const sections = new Map<Dimension["key"], Section>();
    const periods = new Set<string>();
    for (const record of records) {
      const group = scope ? dimension(scope, record[scope.name]) : undefined;
      const key = group?.key ?? "";
      const section = sections.get(key) ?? { label: group?.label, rows: new Map<Dimension["key"], GridRow>() };
      const rowDimension = dimension(row, record[row.name]);
      const rowUnit = unit ? dimension(unit, record[unit.name]) : undefined;
      const item = section.rows.get(rowDimension.key) ?? { label: rowDimension.label, unit: rowUnit, cells: new Map<string, Cell>() };
      const date = record[period.name];
      if (typeof date !== "string" || !/^\d{4}-\d\d-\d\d$/.test(date)) throw new ClientError("validation", t("Each grid record needs a period date."));
      if (item.cells.has(date)) throw new ClientError("validation", t("Multiple records match one grid cell. Narrow the search or add a scope dimension."));
      if (item.unit?.key !== rowUnit?.key) throw new ClientError("validation", t("One grid row contains different units."));
      item.cells.set(date, record);
      section.rows.set(rowDimension.key, item);
      sections.set(key, section);
      periods.add(date);
    }

    offset = start;
    pager?.dispose();
    pager = undefined;
    if (total > PAGE) {
      pager = new Pager({offset, limit: PAGE, total, isEditable: false, run: opts.run, onUpdate: bounds => page(bounds.offset)});
      actions.prepend(pager.render());
    }

    if (!records.length) {
      details.textContent = "";
      const filtered = opts.filtered?.() ?? false;
      const empty = noContentHelp(filtered ? t("No matching records") : t("No periods yet"),
        filtered ? t("Try another search or clear the filter.")
          : opts.emptyHelp || t("Records appear here once they have a period and a value."));
      empty.classList.replace("empty-state", "period-grid-empty");
      empty.setAttribute("role", "status");
      const symbol = el("span", undefined, "period-grid-empty-icon");
      symbol.append(icon(filtered ? "search" : "calendar-days"));
      empty.prepend(symbol);
      activePage = token;
      content.replaceChildren(empty);
      return;
    }

    const dates = [...periods].sort().map(iso => {
      const start = DateTime.fromISO(iso, {zone: "UTC"});
      if (!start.isValid) throw new ClientError("validation", t("Each grid record needs a period date."));
      const date = start.toJSDate();
      const end = weekly ? start.plus({days: 6}).toJSDate() : date;
      return {iso, date, end, week: start.weekNumber, label: fullDate.formatRange(date, end)};
    });
    const first = dates[0]!.date, last = dates[dates.length - 1]!.end;
    details.textContent = t("{period} · {range}", { period: period.label, range: fullDate.formatRange(first, last) });
    const table = el("table", undefined, "period-grid-table");
    table.setAttribute("aria-label", t("{measure} by {row} and {period}", {measure: measure.label, row: row.label, period: period.label}));
    table.classList.toggle("period-grid-metrics", multiple);
    const dimensions = el("colgroup");
    dimensions.span = multiple ? 2 : 1;
    table.append(dimensions);
    const head = table.createTHead(), months = head.insertRow(), days = head.insertRow();
    const corner = el("th", undefined, "period-grid-corner");
    corner.scope = "col";
    corner.rowSpan = 2;
    corner.append(el("span", row.label));
    months.append(corner);
    if (multiple) {
      const lineHeading = el("th", t("Measure"), "period-grid-line-heading");
      lineHeading.scope = "col";
      lineHeading.rowSpan = 2;
      months.append(lineHeading);
    }
    let monthKey: string | undefined, lastMonth: HTMLTableCellElement | undefined, columns: HTMLTableColElement | undefined;
    for (const entry of dates) {
      const key = entry.iso.slice(0, 7);
      if (key !== monthKey || !lastMonth || !columns) {
        monthKey = key;
        lastMonth = el("th");
        lastMonth.append(el("span", month.format(entry.date), "period-grid-month"));
        lastMonth.scope = "colgroup";
        columns = el("colgroup");
        table.insertBefore(columns, head);
        months.append(lastMonth);
      } else {
        lastMonth.colSpan++;
        columns.span++;
      }
      const heading = el("th");
      heading.id = prefix + "-date-" + entry.iso;
      heading.scope = "col";
      const time = el("time", weekly ? t("Week {number}", {number: entry.week}) : day.format(entry.date));
      time.dateTime = entry.iso;
      time.title = t("{period}: {date}", {period: period.label, date: entry.label});
      heading.append(time);
      if (weekly) heading.append(el("small", shortDate.formatRange(entry.date, entry.end), "period-grid-week-range"));
      days.append(heading);
    }
    const projections = new Map<number, Map<string, HTMLTableCellElement>>();
    const showMetric = (cell: HTMLTableCellElement, field: Field, record: Cell): void => {
      if (available && record[available.name] !== true) {
        const hint = t("Projection unavailable for this period");
        const missing = el("span", "—", "period-grid-missing");
        missing.setAttribute("role", "img");
        missing.setAttribute("aria-label", hint);
        missing.title = hint;
        cell.classList.remove("period-grid-negative");
        cell.replaceChildren(missing);
        return;
      }
      const value = valueText(record[field.name]);
      cell.textContent = value || "—";
      cell.classList.toggle("period-grid-negative", /^-/.test(value) && Number(value) < 0);
    };
    // An edit can change every following period. Refresh the visible calculated cells in place
    // so a planner tabbing into another input keeps its focus, pending edit and scroll position.
    const afterSave = async (): Promise<void> => {
      if (!derived.length || token !== activePage) return;
      const request = ++projectionRequest;
      const result = await opts.rpc.call(opts.model, "web_read", {
        ids: [...projections.keys()], specification: specification(available ? [...derived, available] : derived), context: opts.context,
      });
      if (request !== projectionRequest || token !== activePage) return;
      const updated = array(result, "grid records").map(raw => object(raw));
      if (updated.length !== projections.size) throw new ClientError("server", t("Refresh the grid to update calculated rows."));
      for (const record of updated) {
        const cells = projections.get(integer(record["id"], "grid cell id"));
        if (!cells) throw new ClientError("server", t("Refresh the grid to update calculated rows."));
        for (const field of derived) showMetric(cells.get(field.name)!, field, record);
      }
    };

    let sectionIndex = 0, rowIndex = 0;
    for (const section of sections.values()) {
      const sectionId = prefix + "-scope-" + ++sectionIndex;
      const body = table.createTBody();
      if (scope && section.label) {
        const group = el("th", undefined, "period-grid-section");
        group.scope = "rowgroup";
        group.id = sectionId;
        group.colSpan = dates.length + (multiple ? 2 : 1);
        const label = el("span", undefined, "period-grid-scope");
        label.append(icon("layers"), el("span", scope.label, "period-grid-scope-field"), el("strong", section.label));
        group.append(label);
        body.insertRow().append(group);
      }
      for (const item of section.rows.values()) {
        const rowId = prefix + "-row-" + ++rowIndex;
        for (const [index, field] of metrics.entries()) {
          const tr = body.insertRow();
          const isMeasure = field.name === measure.name;
          if (multiple) {
            tr.classList.toggle("period-grid-input-row", isMeasure && edit);
            tr.classList.toggle("period-grid-closing", index === metrics.length - 1);
          }
          if (index === 0) {
            const heading = el("th", undefined, "period-grid-row");
            heading.scope = "row";
            heading.id = rowId;
            heading.rowSpan = metrics.length;
            heading.append(el("span", item.label));
            if (item.unit?.key) heading.append(el("small", item.unit.label, "period-grid-unit"));
            tr.append(heading);
          }
          if (multiple) {
            const line = el("th", field.label, "period-grid-line-heading");
            line.scope = "row";
            line.id = rowId + "-metric-" + index;
            tr.append(line);
          }
          for (const entry of dates) {
            const td = tr.insertCell(), record = item.cells.get(entry.iso);
            td.headers = [scope && section.label ? sectionId : "", rowId, multiple ? rowId + "-metric-" + index : "",
              prefix + "-date-" + entry.iso].filter(Boolean).join(" ");
            if (!record) {
              const missing = el("span", "—", "period-grid-missing");
              missing.setAttribute("aria-label", t("No record for this period"));
              td.append(missing);
            } else if (isMeasure) {
              const label = [item.label, section.label, entry.label, field.label, item.unit?.key ? item.unit.label : undefined].filter(Boolean).join(", ");
              td.append(valueCell(opts, field, record, edit && opts.view.canEdit !== false, label, entry.iso, afterSave));
            } else {
              const id = integer(record["id"], "grid cell id");
              const cells = projections.get(id) ?? new Map<string, HTMLTableCellElement>();
              cells.set(field.name, td);
              projections.set(id, cells);
              showMetric(td, field, record);
            }
          }
        }
      }
    }
    const scroll = el("div", undefined, "period-grid-scroll");
    scroll.tabIndex = 0;
    scroll.setAttribute("role", "region");
    scroll.setAttribute("aria-label", table.getAttribute("aria-label")!);
    scroll.append(table);
    activePage = token;
    content.replaceChildren(scroll);
  }
  return { element, reload: () => page(0), dispose: () => { generation++; activePage = 0; pager?.dispose(); } };
}
