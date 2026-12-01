/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, test } from "vitest";
import { addressSlug, addressUrl, isAddressSizeRefusal, parseRoute, RELATED_PAGE, routeUrl, type Route, decimalId } from "../src/client/route.js";

interface ContractCase {
  name: string;
  input: string;
  canonical: string | null;
  error_key: string | null;
  browser: boolean;
  /** The whole route (`routeUrl`) of a short address, whose own canonical form keeps its path. */
  route?: string;
}
// Like the other source-contract suites, Vitest runs with the web workspace as cwd.
const corpus = JSON.parse(readFileSync(resolve(process.cwd(), "../testdata/shell-url-contract.json"), "utf8")) as { schema: number; cases: ContractCase[] };
const invalid = (key: string) => expect.objectContaining({ kind: "validation", message: `Invalid navigation parameter: ${key}.` });

/// (partial: browser transport canonicalization from the shared corpus)
/// (partial: browser admission and stable refusal from the shared corpus)
test("browser consumes every applicable shared shell URL contract case", () => {
  expect(corpus.schema).toBe(1);
  for (const entry of corpus.cases.filter(entry => entry.browser)) {
    const roundTrip = () => routeUrl(parseRoute(new URL(entry.input, "https://erp.example.test")));
    if (entry.error_key !== null) {
      expect(roundTrip, entry.name).toThrowError(invalid(entry.error_key));
    } else {
      const canonical = roundTrip();
      expect(canonical, entry.name).toBe(entry.route ?? entry.canonical);
      expect(routeUrl(parseRoute(new URL(canonical, "https://erp.example.test"))), entry.name).toBe(canonical);
    }
  }
});

/// (partial: serializer validates identifiers, state consistency and company bounds)
test("serializer refuses invalid route objects before publishing a URL", () => {
  const cases: { route: Route; key: string }[] = [
    { route: { action: "01" }, key: "action" },
    { route: { action: "42", menu: "0" }, key: "menu" },
    { route: { action: "42", active_id: "9223372036854775808" }, key: "active_id" },
    { route: { action: "42", id: "7" }, key: "view_type" },
    { route: { action: "42", id: "01", view_type: "form" }, key: "id" },
    { route: { search: "book" }, key: "action" },
    { route: { action: "42", model: "Res.Users" }, key: "model" },
    { route: { action: "42", model: "a".repeat(129) }, key: "model" },
    { route: { action: "42", method_action: "1" }, key: "method_action" },
    { route: { cids: [] }, key: "cids" },
    { route: { cids: ["1", "1"] }, key: "cids" },
    { route: { cids: ["0"] }, key: "cids" },
    { route: { cids: Array.from({ length: 65 }, (_, index) => String(index + 1)) }, key: "cids" },
  ];
  for (const { route, key } of cases) expect(() => routeUrl(route)).toThrowError(invalid(key));
});

/// (partial: serializer refuses wrong runtime types at its transport boundary)
test("serializer refuses runtime values outside the Route type", () => {
  // Addon JavaScript can call this API without TypeScript; these casts deliberately exercise that boundary.
  const cases: { route: unknown; key: string }[] = [
    { route: { action: 42 }, key: "action" },
    { route: { action: "42", search: 7 }, key: "search" },
    { route: { action: "42", model: null }, key: "model" },
    { route: { action: "42", view_type: "not-a-view" }, key: "view_type" },
    { route: { debug: "2" }, key: "debug" },
    { route: { cids: "1,2" }, key: "cids" },
    { route: { cids: [1] }, key: "cids" },
    { route: { action: "42", domain: "[]" }, key: "url" },
  ];
  for (const { route, key } of cases) expect(() => routeUrl(route as Route)).toThrowError(invalid(key));
});

/// (partial: serializer rejects empty and unsafe decoded transport values)
test("serializer applies closed string admission to every opaque state parameter", () => {
  for (const key of ["search", "search_facets", "search_filters", "search_groupby", "list_tab"] as const) {
    for (const value of ["", "line\nfeed", "back\\slash", "//example", "\u007f", "\ud800"]) {
      expect(() => routeUrl({ action: "42", [key]: value })).toThrowError(invalid(key));
    }
  }
});

/// (partial: serializer exact encoded URI safety cap and expansion)
test("serializer counts the complete canonical encoded URI at the 2048 byte boundary", () => {
  const prefix = "/erp/action-42?search=";
  const room = 2048 - prefix.length;
  const boundary = { action: "42", search: "a".repeat(room) };
  expect(routeUrl(boundary)).toBe(prefix + boundary.search);
  expect(() => routeUrl({ ...boundary, search: boundary.search + "a" })).toThrowError(invalid("url"));
  const expanded = { action: "42", search: ",".repeat(Math.floor(room / 3)) + "a".repeat(room % 3) };
  expect(routeUrl(expanded)).toBe(prefix + "%2C".repeat(Math.floor(room / 3)) + "a".repeat(room % 3));
  expect(() => routeUrl({ ...expanded, search: expanded.search + "書" })).toThrowError(invalid("url"));
});

/// (partial: an empty fragment is still outside the closed URL grammar)
test("browser rejects a fragment delimiter even when its value is empty", () => {
  expect(() => parseRoute(new URL("/erp#", "https://erp.example.test"))).toThrowError(invalid("hash"));
});

/// (partial: unknown parameter names and values never enter browser diagnostics)
test("browser diagnostics name only closed navigation parameters", () => {
  const marker = "shell_url_private_marker";
  const hostileKeys = [marker, `<${marker}>`, `line\n${marker}`, "__proto__", "constructor"];
  for (const key of hostileKeys) {
    const attempts = [
      () => parseRoute(new URL(`/erp/action-42?${encodeURIComponent(key)}=${marker}`, "https://erp.example.test")),
      () => routeUrl({ action: "42", [key]: marker } as Route),
      () => decimalId("0", key),
    ];
    for (const attempt of attempts) {
      expect(attempt).toThrowError(invalid("url"));
      try { attempt(); } catch (error) {
        expect((error as Error).message).not.toContain(marker);
        expect((error as Error).message).not.toContain(key);
      }
    }
  }
  expect(() => parseRoute(new URL(`/erp?debug=${marker}`, "https://erp.example.test")))
    .toThrowError(invalid("debug"));
});

/// (partial: browser refuses a renderer that only the server registry admits)
test("browser refuses registered-server-only renderers explicitly", () => {
  expect(() => parseRoute(new URL("/erp/action-42?view_type=addon_view", "https://erp.example.test")))
    .toThrowError(invalid("view_type"));
});


/// (partial: the address tells a state that is too large for it from a malformed parameter, so a caller can word the first as size)
test("a value or an address past its length is a size refusal, and a malformed pivot parameter is not", () => {
  const base = parseRoute(new URL("/erp/action-20?view_type=pivot", "https://erp.example.test"));
  const refusal = (extra: Partial<Route>): unknown => { try { routeUrl({ ...base, ...extra }); } catch (error) { return error; } throw new Error(`admitted: ${JSON.stringify(extra).slice(0, 80)}`); };
  const open = (count: number): string => JSON.stringify({ r: Array.from({ length: count }, (_, index) => [`k${index}`]) });
  expect(open(400).length).toBeGreaterThan(2048);
  expect(isAddressSizeRefusal(refusal({ pivot_open: open(400) }))).toBe(true); // one value past 2,048 characters
  expect(open(150).length).toBeLessThan(2048);
  expect(isAddressSizeRefusal(refusal({ pivot_open: open(150) }))).toBe(true); // each value fits, the encoded address does not
  expect(isAddressSizeRefusal(refusal({ pivot_open: JSON.stringify({ r: [["x".repeat(300)]] }) }))).toBe(true); // one header value past 256 characters
  expect(isAddressSizeRefusal(refusal({ pivot_open: JSON.stringify({ c: [Array.from({ length: 17 }, () => 1)] }) }))).toBe(true); // a header deeper than 16
  expect(isAddressSizeRefusal(refusal({ pivot_sort: JSON.stringify(["__count", "asc", ["x".repeat(300)]]) }))).toBe(true); // a sort under such a header
  expect(isAddressSizeRefusal(refusal({ pivot_sort: '["__count","sideways",[]]' }))).toBe(false);
  for (const extra of [{ pivot_open: '{"x":[]}' }, { pivot_open: "not json" }, { pivot_rows: "priority,priority" }, { pivot_rows: "Bad Field" }] as Partial<Route>[]) {
    const error = refusal(extra);
    expect(error, JSON.stringify(extra)).toEqual(expect.objectContaining({ kind: "validation" }));
    expect(isAddressSizeRefusal(error), JSON.stringify(extra)).toBe(false);
  }
  expect(isAddressSizeRefusal(new Error("Invalid navigation parameter: url."))).toBe(false); // the text is not the signal
});

/// The address bar shows the action, then the record or the view, each a number with a readable name in front; the rest
/// of the route stays out of it. What it writes, the parser reads back as the same page.
test("the short address names the action and the record and reads back as the same page", () => {
  const read = (address: string): Route => parseRoute(new URL(address, "https://erp.example.test"));
  expect(addressUrl({})).toBe("/erp");
  expect(addressUrl({ cids: ["1", "2"], debug: "1" })).toBe("/erp?debug=1&cids=1,2");
  expect(addressUrl({ action: "26" })).toBe("/erp/action-26");
  expect(addressUrl({ action: "26", view_type: "kanban", menu: "12", model: "res.partner", search: "azure" }, { action: "Contacts" })).toBe("/erp/contacts-26/kanban");
  expect(addressUrl({ action: "26", view_type: "form" }, { action: "Contacts" })).toBe("/erp/contacts-26/new");
  const record: Route = { action: "26", id: "44", view_type: "form", menu: "12", cids: ["1", "2"] };
  expect(addressUrl(record, { action: "Contacts", record: "Azure Interior" })).toBe("/erp/contacts-26/azure-interior-44?cids=1,2");
  expect(addressUrl(record, { action: "Contacts" })).toBe("/erp/contacts-26/44?cids=1,2");
  for (const [route, names] of [
    [{ action: "26" }, { action: "Contacts" }],
    [{ action: "26", view_type: "pivot" }, {}],
    [{ action: "26", view_type: "form" }, { action: "Sales Orders 2024" }],
    [{ action: "26", id: "44", view_type: "form", cids: ["3"], debug: "1" }, { action: "Contacts", record: "Order 12" }],
  ] as [Route, { action?: string; record?: string }][]) {
    expect(read(addressUrl(route, names)), addressUrl(route, names)).toEqual(route);
  }
  // A page the path names is not named again by the query, and a view is never mistaken for a record.
  expect(read("/erp/list-9/list")).toEqual({ action: "9", view_type: "list" });
  expect(read("/erp/contacts-26/list-5")).toEqual({ action: "26", id: "5", view_type: "form" });
  expect(() => read("/erp/contacts-26/44?view_type=form")).toThrowError(invalid("view_type"));
  expect(() => addressUrl({ id: "44", view_type: "form" })).toThrowError(invalid("action"));
});

/// A name is decoration: only its ASCII letters and digits are kept, so any title gives a safe, short segment.
test("an address name keeps lower-case ASCII letters and digits, joined by dashes, within 48 characters", () => {
  expect(addressSlug("Azure Interior")).toBe("azure-interior");
  expect(addressSlug("  Crème brûlée / N°5 ")).toBe("creme-brulee-n-5");
  expect(addressSlug("書籍")).toBe("");
  expect(addressSlug("../../etc?x=1#y")).toBe("etc-x-1-y");
  expect(addressSlug("a".repeat(60))).toBe("a".repeat(48));
  expect(addressSlug(`${"word ".repeat(12)}`)).toBe("word-word-word-word-word-word-word-word-word");
  expect(addressUrl({ action: "7" }, { action: "書籍" })).toBe("/erp/action-7");
});

/// A page a button opened (a related list, a record opened from one) may be of another model than its action: its
/// address names only the action, so opening it without the tab's entry never shows some other list or record.
test("a related page's short address names no record or view, and reads back as a related page this tab does not hold", () => {
  const related: Route = { action: "26", method_action: "0194f5a0-7b1c-4d2e-8f3a-123456789abc:3", model: "res.partner.bank", id: "7", view_type: "form" };
  expect(addressUrl(related, { action: "Contacts", record: "Some Bank Account" })).toBe("/erp/contacts-26/related");
  expect(parseRoute(new URL("/erp/contacts-26/related", "https://erp.example.test"))).toEqual({ action: "26", method_action: RELATED_PAGE });
});
