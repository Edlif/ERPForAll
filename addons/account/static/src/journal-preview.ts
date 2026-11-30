/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { registerClientAction, t, type ClientActionEnvironment } from "@erpforall/client";
import { tag } from "../../../analytic/static/src/dimension-controls.js";
import { relationId } from "../../../analytic/static/src/distribution.js";
import { decimalFormatter } from "./bill-dimensions.js";

function text(record: Record<string, unknown>, key: string): string {
  const value = record[key];
  if (typeof value !== "string") throw new Error(t("Invalid journal preview."));
  return value;
}

export async function journalPreview(env: ClientActionEnvironment) {
  const id = relationId(env.action.params["move_id"]);
  if (!id) throw new Error(t("Select a saved bill to preview its journal."));
  const response = await env.rpc.call("account.move", "preview_bill_journal", { ids: [id] });
  if (!response || typeof response !== "object" || !("rows" in response) || !Array.isArray(response.rows))
    throw new Error(t("Invalid journal preview."));
  const summary = response as Record<string, unknown>;
  const locale = env.editorLocale?.lang?.replaceAll("_", "-");
  const decimalText = decimalFormatter(locale);
  const money = (amount: string, currency: string) => decimalText(amount) + " " + currency;
  const home = text(summary, "company_currency");
  const difference = text(summary, "difference");
  const balanced = /^-?0(?:\.0+)?$/.test(difference);
  const section = tag("section");
  section.className = "bill-journal-preview";
  const header = tag("header");
  const heading = tag("h2", t("Journal Preview"));
  const date = text(summary, "accounting_date");
  const day = tag("time", new Intl.DateTimeFormat(locale, {dateStyle: "medium", timeZone: "UTC"})
    .format(new Date(date + "T00:00:00Z")));
  day.dateTime = date;
  const details = tag("p");
  const reference = text(summary, "reference");
  if (reference) details.append(reference, " · ");
  details.append(t("Accounting date"), " ", day);
  const title = tag("div");
  title.append(heading, details);
  header.append(title);
  section.append(header);
  const table = tag("table");
  table.createCaption().textContent = t("Projected journal items");
  const head = table.createTHead().insertRow();
  for (const label of ["Account", "Dimensions", "Document amount", "Debit", "Credit"]) {
    const column = tag("th", t(label));
    column.scope = "col";
    head.append(column);
  }
  const body = table.createTBody();
  for (const row of response.rows as unknown[]) {
    if (!row || typeof row !== "object") throw new Error(t("Invalid journal preview row."));
    const r = row as Record<string, unknown>;
    const tr = body.insertRow();
    const account = tag("th", text(r, "account"));
    account.scope = "row";
    tr.append(account);
    const labels = text(r, "dimensions");
    const dim = tr.insertCell();
    dim.textContent = labels || (r["kind"] === "product" ? t("No ledger dimensions") : "—");
    const currency = text(r, "currency");
    tr.insertCell().textContent = money(text(r, "amount_currency"), currency);
    for (const side of ["debit", "credit"]) tr.insertCell().textContent = money(text(r, side), home);
  }
  if (response.rows.length) {
    const state = tag("span", balanced ? t("Balanced") : t("Difference") + " " + money(difference, home));
    state.className = "bill-preview-balance" + (balanced ? "" : " has-difference");
    header.append(state);
    const totals = table.createTFoot().insertRow();
    const label = tag("th", t("Total"));
    label.scope = "row";
    label.colSpan = 3;
    totals.append(label);
    for (const side of ["total_debit", "total_credit"])
      totals.insertCell().textContent = money(text(summary, side), home);
    const scroll = tag("div");
    scroll.className = "bill-preview-scroll";
    scroll.setAttribute("role", "region");
    scroll.setAttribute("aria-label", t("Projected journal items"));
    scroll.tabIndex = 0;
    scroll.append(table);
    section.append(scroll);
  } else {
    section.append(tag("p", t("Add a bill item to preview the journal.")));
  }
  env.host.replaceChildren(section);
  return { dispose: () => section.remove() };
}

registerClientAction("account.bill_journal_preview", { create: journalPreview });
