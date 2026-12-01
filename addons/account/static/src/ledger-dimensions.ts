/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import {
  el,
  registerFieldWidget,
  registerListHeaderExtension,
  t,
  type ListHeaderEnvironment,
  type ListHeaderHandle,
} from "@erpforall/client";

import { relationLabel } from "./bill-summary.js";

export function postedDimensionLabel(value: unknown): string {
  return relationLabel(value) || t("No ledger dimensions");
}

// Sort on the stored relation using the combination's name. Historical entries have no set.
registerFieldWidget("account.ledger_dimension_set", {
  kinds: ["many2one"],
  render: ({ value }) => ({ node: el("span", postedDimensionLabel(value)), dispose() {} }),
});

interface Group {
  id: number;
  label: string;
  count: number;
  debit: string;
  credit: string;
}
interface Summary {
  groups: Group[];
  domain: unknown[];
  currency: string;
  digits: number;
}

/** The absent-value bucket includes both historical GL items and sets omitting this plan. */
export function ledgerDrillDomain(
  domain: unknown[],
  plan: number,
  group: number,
): unknown[] {
  if (plan === 0) return [...domain, ["dimension_set_id", "=", group || false]];
  const membership: unknown[] = [["plan_id", "=", plan]];
  if (group) membership.push(["account_id", "=", group]);
  return [
    ...domain,
    [
      "dimension_set_id",
      group ? "any" : "not any",
      [["member_ids", "any", membership]],
    ],
  ];
}

function option(value: number, label: string): HTMLOptionElement {
  const node = el("option", label);
  node.value = String(value);
  return node;
}

export function createLedgerHeader(
  env: ListHeaderEnvironment,
): ListHeaderHandle {
  const element = el("details", undefined, "ledger-dimension-analysis");
  const trigger = el("summary", t("Group posted journal items by dimension"));
  const label = el("label", t("Group by"));
  const plans = el("select");
  plans.append(option(0, t("Full combination")));
  label.append(plans);
  const status = el("p");
  status.setAttribute("role", "status");
  const result = el("div", undefined, "ledger-dimension-results");
  element.append(trigger, label, status, result);
  let domain: unknown[] = [];
  let loadedPlans = false;
  let request: AbortController | undefined;
  let disposed = false;
  const company = env.currentCompanyId;
  const context: Record<string, unknown> = {
    ...env.context,
    allowed_company_ids: [company],
  };
  async function render(): Promise<void> {
    request?.abort();
    result.replaceChildren();
    status.textContent = "";
    if (!element.open || disposed || !company) return;
    const current = new AbortController();
    request = current;
    const signal = current.signal;
    status.textContent = t("Loading posted journal items…");
    try {
      if (!loadedPlans) {
        const choices: HTMLOptionElement[] = [];
        for (let offset = 0; ; offset += 100) {
          const page = (await env.rpc.call(
            "account.analytic.plan",
            "search_read",
            {
              domain: [
                "|",
                ["company_id", "=", false],
                ["company_id", "=", company],
              ],
              fields: ["name"],
              order: "name, id",
              limit: 100,
              offset,
              context: { ...context, active_test: false },
            },
            { signal },
          )) as { id: number; name: string }[];
          if (signal.aborted) return;
          choices.push(...page.map((p) => option(p.id, p.name)));
          if (page.length < 100) break;
        }
        plans.append(...choices);
        loadedPlans = true;
      }
      const plan = Number(plans.value);
      const data = (await env.rpc.call(
        "account.move.line",
        "ledger_dimension_groups",
        {
          domain_json: JSON.stringify(domain),
          plan_id: plan,
          context,
        },
        { signal },
      )) as Summary;
      if (signal.aborted) return;
      status.textContent = data.groups.length
        ? ""
        : t("No posted journal items match this search.");
      if (!data.groups.length) return;
      const table = el("table");
      const header = table.createTHead().insertRow();
      for (const title of [
        plans.selectedOptions[0]?.textContent ?? t("Dimension"),
        t("Journal items"),
        t("Debit") + " · " + data.currency,
        t("Credit") + " · " + data.currency,
      ]) {
        const th = el("th", title);
        th.scope = "col";
        header.append(th);
      }
      const body = table.createTBody();
      const formatted = new Intl.NumberFormat(
        String(context["lang"] ?? "en").replaceAll("_", "-"),
        {
          minimumFractionDigits: data.digits,
          maximumFractionDigits: data.digits,
        },
      );
      const digits = (raw: string) => {
        // Intl accepts decimal strings as exact mathematical values, avoiding binary-float conversion.
        return (formatted.format as (value: string) => string)(raw);
      };
      for (const group of data.groups.sort((a, b) =>
        a.label.localeCompare(b.label),
      )) {
        const tr = body.insertRow();
        const th = el("th");
        th.scope = "row";
        const button = el(
          "button",
          group.id
            ? group.label
            : plan
              ? t("Unassigned for this dimension")
              : t("No ledger dimensions"),
          "ledger-dimension-drill",
        );
        button.type = "button";
        button.addEventListener("click", () => {
          void env
            .openAction?.({
              xmlId: "account.action_account_moves_all",
              viewMode: "list",
              domain: ledgerDrillDomain(data.domain, plan, group.id),
              context: {},
            })
            .catch((error) => {
              if (!disposed)
                status.textContent =
                  error instanceof Error
                    ? error.message
                    : t("Could not open journal items.");
            });
        });
        th.append(button);
        tr.append(th);
        tr.insertCell().textContent = String(group.count);
        tr.insertCell().textContent = digits(group.debit);
        tr.insertCell().textContent = digits(group.credit);
      }
      result.append(table);
    } catch (error) {
      if (!signal.aborted)
        status.textContent =
          error instanceof Error
            ? error.message
            : t("Could not group journal items.");
    }
  }
  plans.addEventListener("change", () => void render());
  element.addEventListener("toggle", () => void render());
  return {
    element,
    async refresh(search, { signal }) {
      domain = [...search];
      signal.addEventListener("abort", () => request?.abort(), { once: true });
      await render();
    },
    dispose() {
      disposed = true;
      request?.abort();
      element.remove();
    },
  };
}

registerListHeaderExtension("account.ledger_dimensions", {
  model: "account.move.line",
  create: createLedgerHeader,
});
