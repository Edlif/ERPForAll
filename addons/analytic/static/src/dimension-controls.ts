/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { t, type WidgetEnvironment } from "@erpforall/client";
import {
  relationId,
  type Dimension,
  type DimensionValue,
} from "./distribution.js";
export function tag<K extends keyof HTMLElementTagNameMap>(
  name: K,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(name);
  if (text !== undefined) node.textContent = text;
  return node;
}
export function button(label: string, onClick: () => void, primary = false) {
  const result = tag("button", label);
  result.type = "button";
  result.className = primary ? "erp-button erp-button-primary" : "erp-button";
  result.addEventListener("click", onClick);
  return result;
}
function labelValue(value: DimensionValue) {
  return value.code ? value.code + " · " + value.name : value.name;
}

/** Scoped, paged master-data controls for one editable allocation. */
export async function dimensionControls(
  env: WidgetEnvironment,
  signal: AbortSignal,
  ids: number[],
) {
  const company =
    relationId(env.values?.["company_id"]) ??
    relationId(env.parentValues?.["company_id"]) ??
    relationId(env.context["company_id"]) ??
    relationId(
      Array.isArray(env.context["allowed_company_ids"])
        ? env.context["allowed_company_ids"][0]
        : undefined,
    );
  const companyScope: unknown[] = company
    ? ["|", ["company_id", "=", false], ["company_id", "=", company]]
    : [];
  async function read<T>(
    model: string,
    domain: unknown[],
    fields: string[],
    limit: number,
    offset = 0,
    includeArchived = false,
  ): Promise<T[]> {
    const data = await env.rpc.call(
      model,
      "search_read",
      {
        domain,
        fields,
        limit,
        offset,
        order: "name, id",
        context: includeArchived
          ? { ...env.context, active_test: false }
          : env.context,
      },
      { signal },
    );
    if (!Array.isArray(data))
      throw new Error("Invalid analytic dimension records.");
    return data as T[];
  }
  const plans: Dimension[] = [];
  for (let offset = 0; ; offset += 100) {
    const page = await read<Dimension>(
      "account.analytic.plan",
      companyScope,
      ["id", "name", "default_applicability"],
      100,
      offset,
    );
    plans.push(...page);
    if (page.length < 100) break;
  }
  const values = new Map<number, DimensionValue>();
  for (let offset = 0; offset < ids.length; offset += 100) {
    const chosen = await read<DimensionValue>(
      "account.analytic.account",
      [["id", "in", ids.slice(offset, offset + 100)]],
      ["id", "name", "code", "plan_id"],
      100,
      0,
      true,
    );
    for (const choice of chosen) values.set(choice.id, choice);
  }
  signal.throwIfAborted();
  const invalidSelection = ids.some(
    (id) =>
      !values.has(id) ||
      !plans.some((p) => p.id === relationId(values.get(id)?.plan_id)),
  );
  if (invalidSelection)
    throw new Error(
      t(
        "One or more saved dimensions are unavailable. Check your company and access.",
      ),
    );
  const options = new Map<string, Promise<DimensionValue[]>>();
  function selector(
    plan: Dimension,
    row: { accounts: number[] },
    index: number,
    readonly: boolean,
    onChange: () => void,
  ) {
    const block = tag("div");
    const selected = row.accounts.find(
      (id) => relationId(values.get(id)?.plan_id) === plan.id,
    );
    const fieldLabel =
      plan.name + (plan.default_applicability === "mandatory" ? " *" : "");
    if (readonly || plan.default_applicability === "unavailable") {
      if (selected)
        block.append(
          tag("span", fieldLabel),
          tag("strong", labelValue(values.get(selected)!)),
        );
      return block;
    }
    const select = tag("select");
    const name = tag("label", fieldLabel);
    select.setAttribute("aria-label", fieldLabel);
    name.append(select);
    const search = tag("input");
    search.type = "search";
    search.hidden = true;
    search.placeholder = t("Search values");
    search.setAttribute("aria-label", t("Search") + " " + plan.name);
    let next = 0,
      request = 0;
    const more = button(t("More values"), () => env.run(() => refresh(false)));
    more.hidden = true;
    let pending: ReturnType<typeof setTimeout> | undefined;
    const filter = () => {
      clearTimeout(pending);
      pending = setTimeout(() => env.run(() => refresh(true)), 200);
    };
    search.addEventListener("input", filter);
    signal.addEventListener("abort", () => clearTimeout(pending), {
      once: true,
    });
    function option(v: DimensionValue) {
      const o = tag("option", labelValue(v));
      o.value = String(v.id);
      return o;
    }
    function reset() {
      const empty = tag(
        "option",
        plan.default_applicability === "optional"
          ? t("Unassigned (optional)")
          : t("Choose a value"),
      );
      empty.value = "";
      select.replaceChildren(empty);
      const current = row.accounts.find(
        (id) => relationId(values.get(id)?.plan_id) === plan.id,
      );
      if (current) {
        select.append(option(values.get(current)!));
        select.value = String(current);
      }
    }
    async function refresh(first: boolean) {
      const generation = ++request;
      const offset = first ? 0 : next;
      const term = search.value.trim();
      const key = JSON.stringify([plan.id, term, offset]);
      let result = options.get(key);
      if (!result) {
        const domain: unknown[] = [
          ["plan_id", "=", plan.id],
          ["active", "=", true],
          ...companyScope,
        ];
        if (term)
          domain.push("|", ["name", "ilike", term], ["code", "ilike", term]);
        result = read<DimensionValue>(
          "account.analytic.account",
          domain,
          ["id", "name", "code", "plan_id"],
          51,
          offset,
        );
        options.set(key, result);
      }
      try {
        const choices = await result;
        if (signal.aborted || generation !== request || !select.isConnected)
          return;
        if (first) reset();
        const existing = new Set([...select.options].map((o) => o.value));
        for (const v of choices.slice(0, 50)) {
          values.set(v.id, v);
          if (!existing.has(String(v.id))) select.append(option(v));
        }
        next = offset + 50;
        more.hidden = choices.length <= 50;
        search.hidden = !term && first && choices.length <= 50;
      } catch (error) {
        options.delete(key);
        if (!signal.aborted) throw error;
      }
    }
    select.addEventListener("change", () => {
      row.accounts = row.accounts.filter(
        (id) => relationId(values.get(id)?.plan_id) !== plan.id,
      );
      if (select.value) row.accounts.push(Number(select.value));
      onChange();
    });
    reset();
    block.append(name, search, more);
    select.setAttribute(
      "aria-label",
      plan.name + " · " + t("Allocation") + " " + (index + 1),
    );
    env.run(() => refresh(true));
    return block;
  }
  return { plans, values, selector };
}
