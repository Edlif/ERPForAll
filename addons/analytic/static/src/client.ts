/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import {
  registerFieldWidget,
  t,
  type WidgetEnvironment,
} from "@erpforall/client";
import {
  allocations,
  distribution,
  percentUnits,
  relationId,
  type Allocation,
  type Dimension,
  type DimensionValue,
} from "./distribution.js";

function tag<K extends keyof HTMLElementTagNameMap>(
  name: K,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(name);
  if (text !== undefined) node.textContent = text;
  return node;
}
function button(label: string, onClick: () => void, primary = false) {
  const result = tag("button", label);
  result.type = "button";
  result.className = primary ? "erp-button erp-button-primary" : "erp-button";
  result.addEventListener("click", onClick);
  return result;
}
function labelValue(value: DimensionValue) {
  return value.code ? value.code + " · " + value.name : value.name;
}

export function allocationWidget(env: WidgetEnvironment) {
  let saved = allocations(env.value);
  const readonly =
    env.field.readonly || env.mode === "read" || env.viewContext === "card";
  const summary = () =>
    saved.length
      ? saved.length +
        " " +
        (saved.length === 1 ? t("allocation") : t("allocations"))
      : readonly
        ? t("Default allocation")
        : t("Set dimensions");
  const trigger = button(summary(), () => env.run(open));
  trigger.classList.add("analytic-allocation-trigger");
  trigger.setAttribute("aria-haspopup", "dialog");
  const owner = new AbortController();
  let modal: HTMLDialogElement | undefined;
  let session: AbortController | undefined;
  function close() {
    session?.abort();
    session = undefined;
    modal?.close();
    modal?.remove();
    modal = undefined;
    trigger.disabled = false;
    if (trigger.isConnected) trigger.focus();
  }
  env.signal?.addEventListener("abort", close, {
    signal: owner.signal,
    once: true,
  });

  async function open() {
    if (modal || owner.signal.aborted) return;
    const dialog = (modal = tag("dialog"));
    const activity = (session = new AbortController());
    const signal = activity.signal;
    const rows = saved.map((row) => ({
      accounts: [...row.accounts],
      percent: row.percent,
    }));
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
    trigger.disabled = true;
    dialog.className = "analytic-allocation-dialog";
    dialog.setAttribute("aria-label", t("Analytic distribution"));
    const heading = tag("h2", t("Analytic distribution"));
    const body = tag("div");
    const status = tag("p");
    status.setAttribute("role", "status");
    status.textContent = t("Loading dimensions…");
    const footer = tag("footer");
    const cancel = button(readonly ? t("Close") : t("Cancel"), close);
    footer.append(cancel);
    dialog.append(heading, body, status, footer);
    dialog.addEventListener("cancel", (e) => {
      e.preventDefault();
      close();
    });
    document.body.append(dialog);
    dialog.showModal();
    try {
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
      const ids = [...new Set(rows.flatMap((row) => row.accounts))];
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
      if (signal.aborted) return;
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
      function selector(plan: Dimension, row: Allocation, index: number) {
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
        search.placeholder = t("Search values");
        search.setAttribute("aria-label", t("Search") + " " + plan.name);
        let next = 0,
          request = 0;
        const more = button(t("More values"), () =>
          env.run(() => refresh(false)),
        );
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
          const empty = tag("option", t("Choose a value"));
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
              domain.push(
                "|",
                ["name", "ilike", term],
                ["code", "ilike", term],
              );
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
          updateTotal();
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
      const total = tag("output");
      total.setAttribute("aria-label", t("Total allocated"));
      const add = button(t("Add allocation"), () => {
        const used = rows.reduce(
          (sum, r) => sum + (percentUnits(r.percent) ?? 0),
          0,
        );
        rows.push({
          accounts: [],
          percent: String(Math.max(0, 100000000 - used) / 1000000),
        });
        render();
        body
          .querySelectorAll<HTMLInputElement>('input[type="number"]')
          .item(rows.length - 1)
          ?.focus();
      });
      const apply = button(
        t("Apply"),
        () => {
          try {
            const mapped = distribution(rows, plans, values);
            env.change(mapped);
            saved = allocations(mapped);
            trigger.textContent = summary();
            close();
          } catch (error) {
            status.textContent =
              error instanceof Error
                ? t(error.message)
                : t("Invalid allocation.");
          }
        },
        true,
      );
      function updateTotal() {
        const sum = rows.reduce(
          (n, r) => n + (percentUnits(r.percent) ?? 0),
          0,
        );
        total.textContent = t("Total allocated") + " " + sum / 1000000 + "%";
        status.textContent = "";
      }
      function render() {
        body.replaceChildren();
        for (const [index, row] of rows.entries()) {
          const set = tag("fieldset"),
            legend = tag("legend", t("Allocation") + " " + (index + 1));
          set.append(legend);
          const axes = tag("div");
          axes.className = "analytic-allocation-axes";
          for (const p of plans) {
            if (
              p.default_applicability !== "unavailable" ||
              row.accounts.some(
                (id) => relationId(values.get(id)?.plan_id) === p.id,
              )
            )
              axes.append(selector(p, row, index));
          }
          const percent = tag("input");
          percent.type = "number";
          percent.min = "0.000001";
          percent.max = "100";
          percent.step = "any";
          percent.value = row.percent;
          percent.readOnly = readonly;
          percent.addEventListener("input", () => {
            row.percent = percent.value;
            updateTotal();
          });
          const label = tag("label", t("Share (%)"));
          label.append(percent);
          axes.append(label);
          set.append(axes);
          if (!readonly)
            set.append(
              button(t("Remove allocation"), () => {
                rows.splice(index, 1);
                render();
              }),
            );
          body.append(set);
        }
        if (!rows.length)
          body.append(
            tag("p", t("Uses the source document’s default allocation.")),
          );
        if (!readonly) body.append(add);
        updateTotal();
      }
      footer.prepend(total);
      if (!readonly) footer.append(apply);
      render();
    } catch (error) {
      if (!signal.aborted) {
        status.textContent = t("Could not load the analytic distribution.");
        env.report(error);
      }
    }
  }
  return {
    node: trigger,
    dispose() {
      owner.abort();
      close();
    },
  };
}
registerFieldWidget("analytic_distribution", {
  kinds: ["text"],
  render: allocationWidget,
});
