/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { icon, type Route, type RpcClient } from "@erpforall/client";

interface Company { id: number; name: string; orders: number; amounts: Map<string, string> }
interface Bounds { from: string; until: string }
type Drill = (company: number, period: Bounds) => void;
type Navigation = {rpc?: Pick<RpcClient, "call">; navigate?: (route: Route) => Promise<void>; run?: (job: () => Promise<void>) => void};

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}
function integer(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value);
}
export function isCompanySales(value: unknown): value is {canvas_type: "company_sales"; data: unknown} {
  return object(value) && value["canvas_type"] === "company_sales";
}

export function orderDrill({rpc, navigate, run}: Navigation): Drill | undefined {
  if (!rpc || !navigate || !run) return;
  return (company, bounds) => run(async () => {
    const action = await rpc.call("ir.actions.act_window", "erp_load_web_action_ref", {
      xml_id: "sale.action_orders", context: {allowed_company_ids: [company]},
    });
    if (!object(action) || action["wire_major"] !== 1 || action["model"] !== "sale.order"
      || action["target"] !== "current" || !integer(action["id"]) || action["id"] < 1) {
      throw new Error("Daftar Sales Order tidak tersedia untuk akun ini.");
    }
    // The standard Sales list and its form reload under the clicked company and the user's current record rules.
    await navigate({action: String(action["id"]), cids: [String(company)], view_type: "list",
      search_filters: JSON.stringify([
        {field:"company_id",operator:"=",value:company}, {field:"state",operator:"=",value:"sale"},
        {field:"date_order",operator:">=",value:bounds.from}, {field:"date_order",operator:"<",value:bounds.until},
      ]),
    });
  });
}

const day = /^\d{4}-\d{2}-\d{2}$/;
const timestamp = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/;
const formatDay = new Intl.DateTimeFormat("id-ID", {day:"numeric",month:"short",year:"numeric",timeZone:"UTC"});
const grouped = new Intl.NumberFormat("id-ID");
function amountLabel(amount: string): string {
  const [whole, fraction = ""] = amount.split(".");
  const digits = fraction.replace(/0+$/, "");
  return (amount.startsWith("-") ? "−" : "") + grouped.format(BigInt(whole!.replace("-",""))) + (digits ? "," + digits : "");
}
function parse(raw: unknown) {
  const invalid = () => new Error("Format laporan penjualan per perusahaan tidak valid.");
  if (!object(raw) || !Array.isArray(raw["companies"])) throw invalid();
  function date(key: string, re: RegExp): string {
    const value = (raw as Record<string, unknown>)[key];
    if (typeof value !== "string" || !re.test(value)) throw invalid();
    return value;
  }
  const start = date("from_date",day), end = date("through_date",day);
  const bounds = {from:date("from_utc",timestamp),until:date("until_utc",timestamp)};
  if (end < start || bounds.until <= bounds.from) throw invalid();
  const ids = new Set<number>(), currencies = new Set<string>();
  const companies: Company[] = raw["companies"].map(c => {
    if (!object(c) || !integer(c["id"]) || c["id"] <= 0 || ids.has(c["id"])
      || typeof c["name"] !== "string" || !c["name"].trim() || !integer(c["order_count"]) || c["order_count"] < 0
      || !Array.isArray(c["totals_by_currency"])) throw invalid();
    ids.add(c["id"]);
    const amounts = new Map<string,string>();
    let count = 0;
    for (const row of c["totals_by_currency"]) {
      if (!object(row) || typeof row["currency"] !== "string" || !row["currency"].trim() || amounts.has(row["currency"])
        || typeof row["amount_total"] !== "string" || !/^-?\d+(?:\.\d+)?$/.test(row["amount_total"])
        || !Number.isFinite(Number(row["amount_total"])) || !integer(row["order_count"]) || row["order_count"] < 1) throw invalid();
      count += row["order_count"];
      amounts.set(row["currency"],row["amount_total"]); currencies.add(row["currency"]);
    }
    if (count !== c["order_count"]) throw invalid();
    return {id:c["id"],name:c["name"],orders:count,amounts};
  });
  return {start,end,bounds,companies,currencies:[...currencies].sort()};
}

function bar(value: number, min: number, max: number) {
  const ns = "http://www.w3.org/2000/svg", svg = document.createElementNS(ns,"svg");
  svg.classList.add("ai-company-sales-track"); svg.setAttribute("aria-hidden","true");
  svg.setAttribute("viewBox","0 0 100 5"); svg.setAttribute("preserveAspectRatio","none");
  const range = max - min || 1, zero = 100 * (-min / range);
  const fill = document.createElementNS(ns,"rect");
  fill.setAttribute("x", String(Math.min(zero, 100*((value-min)/range))));
  fill.setAttribute("width", String(100*Math.abs(value/range))); fill.setAttribute("height","5");
  svg.append(fill);
  if (min < 0) {
    const axis = document.createElementNS(ns,"line");
    axis.setAttribute("x1",String(zero)); axis.setAttribute("x2",String(zero));
    axis.setAttribute("y1","0"); axis.setAttribute("y2","5");
    axis.setAttribute("vector-effect","non-scaling-stroke");
    svg.append(axis);
  }
  return svg;
}

/** A native-button row stays focusable and opens the company's whole period even when its value is zero. */
export function companySales(raw: unknown, drill?: Drill): HTMLElement {
  const {start,end,bounds,companies,currencies} = parse(raw);
  const figure = document.createElement("figure"); figure.className = "ai-company-sales";
  const header = document.createElement("figcaption");
  const title = document.createElement("strong"); title.textContent = "Pesanan terkonfirmasi";
  const period = document.createElement("small");
  period.textContent = formatDay.formatRange(new Date(start+"T00:00:00Z"),new Date(end+"T00:00:00Z"));
  header.append(title,period); figure.append(header);
  if (!companies.length) {
    const empty = document.createElement("p"); empty.textContent = "Tidak ada perusahaan yang dapat ditampilkan."; figure.append(empty); return figure;
  }
  const label = document.createElement("label"); label.textContent = "Ukuran";
  const metric = document.createElement("select");
  metric.add(new Option("Jumlah pesanan",""));
  for (const code of currencies) metric.add(new Option("Nilai pesanan · "+code, code));
  if (currencies.length === 1) metric.value = currencies[0]!;
  label.append(metric); figure.append(label);
  const rows = document.createElement("ul"); figure.append(rows);
  function draw() {
    const code = metric.value;
    const series = companies.map(company => {
      const amount = code ? company.amounts.get(code) ?? "0" : String(company.orders);
      return {company, amount, value:Number(amount)};
    }).sort((a,b) => b.value-a.value || a.company.name.localeCompare(b.company.name,"id"));
    let min = 0, max = 0;
    for (const {value} of series) { min = Math.min(min,value); max = Math.max(max,value); }
    rows.replaceChildren();
    for (const {company,amount,value} of series) {
      const row = document.createElement("li"), item = document.createElement(drill ? "button" : "div");
      const companyName = document.createElement("span"), displayed = document.createElement("strong");
      companyName.textContent = company.name; displayed.textContent = amountLabel(amount);
      item.className = "ai-company-sales-row";
      if (item instanceof HTMLButtonElement && drill) {
        item.type = "button";
        item.setAttribute("aria-label",company.name+" · "+displayed.textContent+" "+(code || "pesanan")+". Buka "+company.orders+" Sales Order.");
        item.onclick = () => drill(company.id,bounds);
      }
      item.append(companyName,displayed,bar(value,min,max));
      if (drill) item.append(icon("chevron-right"));
      row.append(item); rows.append(row);
    }
  }
  if (drill) {
    const hint = document.createElement("small");
    hint.textContent = "Pilih perusahaan untuk membuka Sales Order pada periode ini.";
    figure.append(hint);
  }
  metric.onchange = draw; draw(); return figure;
}
