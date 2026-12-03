/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { ClientError, registerOverviewToolbarAction, registerTranslations, t, type ActionRequest } from "@erpforall/client";

registerTranslations("id", { "Warehouse plans": "Rencana gudang", "Supply proposals": "Usulan pasokan" });

interface Scope { tokens: unknown[]; scopeOnly: boolean }
const unrestricted: Scope = { tokens: [], scopeOnly: false };

/** Keep company and warehouse constraints when navigating between planning models. An OR with
 * an unrestricted branch admits every scope; negation requires a branch containing only scope filters. */
function planningScope(domain: readonly unknown[], target: string): unknown[] {
  const terms: Scope[] = [];
  for (let index = domain.length - 1; index >= 0; index--) {
    const item = domain[index];
    if (item === "&" || item === "|") {
      const left = terms.pop(), right = terms.pop();
      if (!left || !right) throw new ClientError("validation", "Invalid planning search domain.");
      const pure = left.scopeOnly && right.scopeOnly;
      if (left.tokens.length && right.tokens.length) terms.push({ tokens: [item, ...left.tokens, ...right.tokens], scopeOnly: pure });
      else terms.push({ tokens: item === "&" ? [...left.tokens, ...right.tokens] : [], scopeOnly: false });
    } else if (item === "!") {
      const term = terms.pop();
      if (!term) throw new ClientError("validation", "Invalid planning search domain.");
      terms.push(term.scopeOnly ? { tokens: ["!", ...term.tokens], scopeOnly: true } : unrestricted);
    } else if (Array.isArray(item) && item.length === 3 && (item[0] === "warehouse_id" || item[0] === "company_id")) {
      terms.push({ tokens: [[item[0] === "warehouse_id" ? target : "company_id", item[1], item[2]]], scopeOnly: true });
    } else if (Array.isArray(item) && item.length === 3) {
      terms.push(unrestricted);
    } else throw new ClientError("validation", "Invalid planning search domain.");
  }
  // Separate top-level expressions are an implicit conjunction.
  return terms.reverse().flatMap(term => term.tokens);
}

for (const [action, label, warehouseField] of [
  ["plan_action", () => t("Warehouse plans"), "warehouse_id"],
  ["proposal_action", () => t("Supply proposals"), "plan_id.warehouse_id"],
] as const) {
  registerOverviewToolbarAction("mrp_planning.forecast_" + action, {
    model: "mrp.forecast", viewType: "grid", get label() { return label(); },
    request(activeDomain): ActionRequest {
      const domain = planningScope(activeDomain, warehouseField);
      const warehouses = domain.filter(term => Array.isArray(term) && term[0] === warehouseField);
      const single = warehouses.length === 1 && domain.every(term => Array.isArray(term) || term === "&") ? warehouses[0] : undefined;
      const candidate: unknown = Array.isArray(single) && single[1] === "=" ? single[2] : undefined;
      const warehouse = typeof candidate === "number" && Number.isSafeInteger(candidate) && candidate > 0 ? candidate : undefined;
      const context = warehouse && action === "plan_action" ? { default_warehouse_id: warehouse } : {};
      return { xmlId: "mrp_planning." + action, viewMode: "list", domain, context };
    },
  });
}
