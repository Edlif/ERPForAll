/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { readAddressKey } from "./pivot-address.js";
import { KANBAN_FOLD_BOUNDS, validKanbanFold } from "./kanban-fold.js";
import { ClientError } from "./transport.js";
export interface Route {
  action?: string;
  /** Presentation-only detailed button tooltips; never an authorization flag. */
  debug?: "1";
  menu?: string;
  model?: string;
  id?: string;
  view_type?: "list" | "form" | "pivot" | "calendar" | "gantt" | "graph" | "kanban" | "hierarchy" | "activity" | "map" | "grid";
  active_id?: string;
  cids?: string[];
  search?: string;
  search_facets?: string;
  search_filters?: string;
  search_groupby?: string;
  /** Page-lifetime method-action identity; its payload never travels in the URL. */
  method_action?: string;
  list_tab?: string;
  /** Search panel selection: `{"<section id>": [value, ...]}`; when present it replaces the panel's default selection. */
  search_panel?: string;
  /** Pivot state: groupings by axis, measures, expanded headers, sorted column. */
  pivot_rows?: string;
  pivot_cols?: string;
  pivot_measures?: string;
  pivot_open?: string;
  pivot_sort?: string;
  /** Calendar state: the scale and the day it shows (`YYYY-MM-DD`). */
  calendar_scale?: "day" | "week" | "month" | "year";
  calendar_date?: string;
  gantt_scale?: "day" | "week" | "month" | "quarter";
  gantt_date?: string;
  gantt_offset?: string;
  gantt_query?: string;
  /** Graph state: what differs from the arch (chart type, measure, groupings, order, stacking, cumulation). */
  graph_mode?: string;
  graph_measure?: string;
  graph_groupby?: string;
  graph_order?: string;
  graph_stacked?: string;
  graph_cumulated?: string;
  /** Kanban board state (M4.KANBAN-CLIENT-COLUMNS): the columns the user folded or opened, for one grouping (kanban-fold.ts). */
  kanban_fold?: string;
  /** Selected scope of a declaratively scoped board. */
  kanban_scope?: string;
}
// Refusals that mean "this state is too large for an address" (one value or the whole address past 2,048, an expanded
// pivot header deeper or longer than its bound), as opposed to a malformed parameter. (1,024 expanded pivot headers
// never fit in 2,048 characters, so that count is reached as length.) A caller that words its own message asks `isAddressSizeRefusal`, never the text.
const sizeRefusals = new WeakSet<object>();
export const isAddressSizeRefusal = (error: unknown): boolean => typeof error === "object" && error !== null && sizeRefusals.has(error);
const fail = (key: string, size = false): never => {
  // A caller may supply an unknown query/property name or decimalId label.
  // Only closed contract labels may enter a displayed diagnostic.
  const label = diagnosticKeys.has(key) ? key : "url";
  const error = new ClientError("validation", `Invalid navigation parameter: ${label}.`);
  if (size) sizeRefusals.add(error);
  throw error;
};
export function decimalId(value: string, key = "id"): string {
  if (typeof value !== "string" || !/^[1-9][0-9]{0,18}$/.test(value) || BigInt(value) > 9223372036854775807n) return fail(key);
  return value;
}
export function rpcId(value: string): number {
  decimalId(value);
  const id = Number(value);
  if (!Number.isSafeInteger(id)) throw new ClientError("unsupported", "This record identifier exceeds the browser's safe integer range.");
  return id;
}
/** The view types a route may name (the `view_type` union above), as the query value and as the page of a short address. */
const VIEW_TYPES: readonly string[] = ["list", "form", "pivot", "calendar", "gantt", "graph", "kanban", "hierarchy", "activity", "map", "grid"] satisfies NonNullable<Route["view_type"]>[];
const queryKeys = ["debug", "menu", "model", "id", "view_type", "active_id", "search", "search_facets", "search_filters", "search_groupby", "method_action", "list_tab", "search_panel", "pivot_rows", "pivot_cols", "pivot_measures", "pivot_open", "pivot_sort", "calendar_scale", "calendar_date", "gantt_scale", "gantt_date", "gantt_offset", "gantt_query", "graph_mode", "graph_measure", "graph_groupby", "graph_order", "graph_stacked", "graph_cumulated", "kanban_fold", "kanban_scope"] as const;
const routeKeys = new Set<string>(["action", ...queryKeys, "cids"]);
const diagnosticKeys = new Set<string>([...routeKeys, "url", "path", "hash"]);
const byteLength = (value: string): number => new TextEncoder().encode(value).length;

/** Reject lossy encoding and transport hazards before URLSearchParams can replace invalid UTF-8. */
function decode(value: string, key: string): string {
  try { return decodeURIComponent(value); }
  catch { return fail(key); }
}
function transportString(value: unknown, key: string): asserts value is string {
  if (typeof value === "string" && value.length > 2048) return fail(key, true);
  if (typeof value !== "string" || !value.length || value.length > 2048
      || /[\u0000-\u001f\u007f-\u009f\\]/u.test(value) || value.includes("//")) return fail(key);
  // encodeURIComponent refuses unpaired surrogates instead of replacing them with U+FFFD.
  try { encodeURIComponent(value); } catch { return fail(key); }
}
// The pivot parameters have closed, bounded shapes (the server admits the same: crates/erp-server/src/redirect.rs).
const pivotField = (value: string): boolean => value.length <= 128 && /^[a-z_][a-z0-9_]*$/.test(value);
function pivotSpecs(value: string, measures: boolean): boolean {
  const parts = value.split(",");
  return parts.length <= (measures ? 16 : 6) && new Set(parts).size === parts.length && parts.every(part => {
    const [name, interval, ...rest] = part.split(":");
    if (rest.length) return false;
    if (interval === undefined) return pivotField(name!);
    return !measures && pivotField(name!) && ["day", "week", "month", "quarter", "year"].includes(interval);
  });
}
const pivotPath = (value: unknown): boolean => Array.isArray(value) && value.length <= 16
  && value.map(readAddressKey).every(key => typeof key === "string" ? key.length <= 256 : typeof key === "boolean" || Number.isSafeInteger(key));
/** A real calendar day as `YYYY-MM-DD` (years 1000 to 9999). */
function calendarDate(value: string): boolean {
  const match = /^([1-9]\d{3})-(\d{2})-(\d{2})$/.exec(value);
  if (!match) return false;
  const day = new Date(Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3])));
  return day.toISOString().slice(0, 10) === value;
}
function pivotJson(value: string): unknown { try { return JSON.parse(value); } catch { return undefined; } }
function pivotOpen(value: string): boolean {
  const parsed = pivotJson(value);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return false;
  let paths = 0;
  return Object.entries(parsed).every(([axis, list]) => (axis === "r" || axis === "c") && Array.isArray(list) && (paths += list.length) <= 1024 && list.every(pivotPath));
}
/** A `pivot_open` value past a bound of its paths (depth 16, a header key of 256 characters): that state is too large for an address, not malformed. */
const pathOversize = (path: unknown): boolean => Array.isArray(path) && (path.length > 16 || path.map(readAddressKey).some(key => typeof key === "string" && key.length > 256));
function pivotOpenOversize(value: string): boolean {
  const parsed = pivotJson(value);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return false;
  return Object.values(parsed).some(list => Array.isArray(list) && list.some(pathOversize));
}
/** The same bound for the column a sort names (`pivot_sort` is `[measure, direction, path]`). */
function pivotSortOversize(value: string): boolean {
  const parsed = pivotJson(value);
  return Array.isArray(parsed) && pathOversize(parsed[2]);
}
function pivotSort(value: string): boolean {
  const parsed = pivotJson(value);
  return Array.isArray(parsed) && (parsed.length === 0 || parsed.length === 3 && typeof parsed[0] === "string" && (parsed[0] === "__count" || pivotField(parsed[0]))
    && (parsed[1] === "asc" || parsed[1] === "desc") && pivotPath(parsed[2]));
}
/** At most 64 sections (ids 1 to 4294967295), each at most 256 distinct values: a record id or a selection key of 1 to 256 characters (the server admits the same: crates/erp-server/src/redirect.rs). */
function searchPanel(value: string): boolean {
  const parsed = pivotJson(value);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return false;
  const entries = Object.entries(parsed);
  return entries.length <= 64 && entries.every(([id, values]) => /^[1-9][0-9]{0,9}$/.test(id) && Number(id) <= 4294967295
    && Array.isArray(values) && values.length <= 256 && new Set(values.map(item => JSON.stringify(item))).size === values.length
    && values.every(item => typeof item === "string" ? item.length > 0 && item.length <= 256 : Number.isSafeInteger(item) && item > 0));
}
function validate(route: Route): void {
  if (typeof route !== "object" || route === null || Array.isArray(route)) return fail("url");
  for (const key of Object.keys(route)) if (!routeKeys.has(key)) return fail("url");
  if (route.action !== undefined) decimalId(route.action, "action");
  for (const key of queryKeys) {
    const value = route[key];
    if (value === undefined) continue;
    transportString(value, key);
    switch (key) {
      case "debug": if (value !== "1") return fail(key); break;
      case "menu": case "id": case "active_id": case "kanban_scope": decimalId(value, key); break;
      case "model":
        if (value.length > 128 || !/^[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*)*$/.test(value)) return fail(key);
        break;
      case "view_type": if (!VIEW_TYPES.includes(value)) return fail(key); break;
      case "calendar_scale": if (value !== "day" && value !== "week" && value !== "month" && value !== "year") return fail(key); break;
      case "gantt_scale": if (value !== "day" && value !== "week" && value !== "month" && value !== "quarter") return fail(key); break;
      case "gantt_offset": if (!/^(0|[1-9][0-9]{0,9})$/.test(value) || Number(value) > 2147483647) return fail(key); break;
      case "gantt_query": if (Array.from(value).length > 120) return fail(key); break;
      case "gantt_date": case "calendar_date": if (!calendarDate(value)) return fail(key); break;
      case "graph_mode": if (value !== "bar" && value !== "line" && value !== "pie") return fail(key); break;
      case "graph_measure": if (!pivotField(value)) return fail(key); break;
      case "graph_groupby": if (!pivotSpecs(value, false) || value.split(",").length > 2) return fail(key); break;
      case "graph_order": if (value !== "asc" && value !== "desc" && value !== "none") return fail(key); break;
      case "graph_stacked": case "graph_cumulated": if (value !== "0" && value !== "1") return fail(key); break;
      case "kanban_fold": if (!validKanbanFold(value)) return fail(key, value.length > KANBAN_FOLD_BOUNDS.length); break;
      case "pivot_rows": case "pivot_cols": if (!pivotSpecs(value, false)) return fail(key); break;
      case "pivot_measures": if (!pivotSpecs(value, true)) return fail(key); break;
      case "search_panel": if (!searchPanel(value)) return fail(key); break;
      case "pivot_open": if (!pivotOpen(value)) return fail(key, pivotOpenOversize(value)); break;
      case "pivot_sort": if (!pivotSort(value)) return fail(key, pivotSortOversize(value)); break;
      case "method_action": {
        const match = /^([0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}):([1-9][0-9]{0,15})$/.exec(value);
        if (!match || BigInt(match[2]!) > BigInt(Number.MAX_SAFE_INTEGER)) return fail(key);
        break;
      }
    }
  }
  if (route.cids !== undefined) {
    if (!Array.isArray(route.cids) || !route.cids.length || route.cids.length > 64) return fail("cids");
    for (const id of route.cids) decimalId(id, "cids");
    if (new Set(route.cids).size !== route.cids.length) return fail("cids");
  }
  if (route.action === undefined && Object.keys(route).some(key => key !== "cids" && key !== "debug" && route[key as keyof Route] !== undefined)) return fail("action");
  if (route.id !== undefined && route.view_type !== "form") return fail("view_type");
}
/** What `/related` in a short address stands for: a related list (a page a button opened), whose identity the tab keeps
 *  with its history entry and no address spells out. Opened without that entry (a pasted link, another tab) it is a
 *  related list this tab does not hold, which the application reports instead of showing some other list. */
export const RELATED_PAGE = "00000000-0000-4000-8000-000000000000:1";
/** A name as an address shows it: its ASCII letters and digits in lower case, in runs joined by `-`, at most 48
 *  characters; empty when the name has none. Decoration only: the number after it is what the address means. */
export function addressSlug(name: string): string {
  const words = name.normalize("NFKD").replace(/\p{M}+/gu, "").toLowerCase().match(/[a-z0-9]+/g) ?? [];
  let slug = "";
  for (const word of words) {
    const next = slug ? `${slug}-${word}` : word.slice(0, 48);
    if (next.length > 48) break;
    slug = next;
  }
  return slug;
}
/** `name-<number>` (or the bare number, where `bare` admits it): the number. The name is not read. */
function named(segment: string, key: "action" | "id", bare: boolean): string {
  const match = /^(?:[a-z0-9]+-)*([^-]*)$/.exec(segment);
  if (!match || !bare && match[1] === segment) return fail("path");
  return decimalId(match[1]!, key);
}
export function parseRoute(url: URL): Route {
  if (url.href.includes("#")) return fail("hash");
  if (byteLength(url.pathname + url.search) > 2048) return fail("url");
  const route: Route = {};
  const pathKey = /^\/(?:erp|odoo)\/action-/.test(url.pathname) ? "action" : "path";
  const path = decode(url.pathname, pathKey);
  if (path !== "/erp" && path !== "/odoo" && path !== "/web") {
    const legacy = /^\/(?:erp|odoo)\/action-([^/]*)$/.exec(path);
    if (legacy) route.action = decimalId(legacy[1]!, "action");
    else {
      // The short address (`addressUrl`): the action, then at most one of a view, `new`, `related`, or a record.
      const [action, page, ...rest] = /^\/erp\/(.+)$/.exec(path)?.[1]!.split("/") ?? [];
      if (action === undefined || rest.length) return fail("path");
      route.action = named(action, "action", false);
      if (page === "related") route.method_action = RELATED_PAGE;
      else if (page === "new") route.view_type = "form";
      else if (page !== undefined && VIEW_TYPES.includes(page)) route.view_type = page as Route["view_type"];
      else if (page !== undefined) { route.id = named(page, "id", true); route.view_type = "form"; }
    }
  }
  const seen = new Set<string>();
  if (url.search) for (const pair of url.search.slice(1).split("&")) {
    const equal = pair.indexOf("=");
    const key = decode((equal < 0 ? pair : pair.slice(0, equal)).replace(/\+/g, " "), "url");
    if (!routeKeys.has(key)) return fail("url");
    if (equal < 0 || seen.has(key)) return fail(key);
    seen.add(key);
    const value = decode(pair.slice(equal + 1).replace(/\+/g, " "), key);
    transportString(value, key);
    switch (key) {
      case "action": if (route.action !== undefined) return fail(key); route.action = decimalId(value, key); break;
      case "cids": route.cids = value.split(","); break;
      default:
        // What the path already says (a view, a record) is not said again in the query.
        if (route[key as keyof Route] !== undefined) return fail(key);
        // The closed key set above admits only declared scalar parameters here; validate narrows values.
        Object.assign(route, { [key]: value });
    }
  }
  validate(route);
  // Parsing must not admit an input that exceeds the bound after canonical encoding expansion.
  routeUrl(route);
  return route;
}
/** The whole route as one address: what a history entry keeps, what the tab's store keeps, and a link that opens the
 *  page with its search and view state. The address bar shows `addressUrl` instead. */
export function routeUrl(route: Route): string {
  validate(route);
  const query = new URLSearchParams();
  for (const key of queryKeys) if (route[key] !== undefined) query.set(key, route[key]!);
  // company ids are digits: the commas between them need no escape
  const pairs = [...(query.size ? [String(query)] : []), ...(route.cids !== undefined ? [`cids=${route.cids.join(",")}`] : [])];
  const result = (route.action !== undefined ? `/erp/action-${route.action}` : "/erp") + (pairs.length ? `?${pairs.join("&")}` : "");
  if (byteLength(result) > 2048) return fail("url", true);
  return result;
}
/** The address the bar shows: the action, then the record or the view, each a number with a readable name in front
 *  (`/erp/contacts-26/azure-interior-44`, `/erp/contacts-26/kanban`, `/erp/contacts-26/new`; a page a button opened is
 *  `/erp/contacts-26/related`, see `RELATED_PAGE`). The names are decoration
 *  (`addressSlug`); without one the action reads `action-26` and the record is its bare number. Only the company choice
 *  and the debug switch stay in the query, since the server reads them when the page loads. Everything else of the route
 *  (menu, search, view state, a related list) is kept with the history entry, not shown. */
export function addressUrl(route: Route, names: { action?: string; record?: string } = {}): string {
  validate(route);
  let path = "/erp";
  if (route.action !== undefined) {
    path += `/${addressSlug(names.action ?? "") || "action"}-${route.action}`;
    const record = addressSlug(names.record ?? "");
    // A related list or a record opened from one may be of another model than the action: its address never names a
    // record or a view the action alone would open as something else.
    if (route.method_action !== undefined) path += "/related";
    else if (route.id !== undefined) path += `/${record ? `${record}-` : ""}${route.id}`;
    else if (route.view_type !== undefined) path += `/${route.view_type === "form" ? "new" : route.view_type}`;
  }
  const pairs = [...(route.debug !== undefined ? ["debug=1"] : []), ...(route.cids !== undefined ? [`cids=${route.cids.join(",")}`] : [])];
  return path + (pairs.length ? `?${pairs.join("&")}` : "");
}
