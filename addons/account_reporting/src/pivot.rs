// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pivot and graph views call the grouped ORM endpoint outside the dynamic report runtime.
use erp_sdk::domain::{DomainKind, Operator, Value as Operand};
use erp_sdk::{prelude::*, web::FormattedReadGroupingSets};

erp_sdk::model_ref!(Invoice = "account.move");

// Only the posted invoice pivot and graph are covered by htap_invoice_groups.
// Leave other account.move groupings and custom filters on the ordinary route.
fn covered(args: &FormattedReadGroupingSets) -> bool {
    let DomainKind::And(terms) = args.domain.kind() else {
        return false;
    };
    if terms.len() != 2 {
        return false;
    }
    let mut posted = false;
    let mut invoices = false;
    for term in terms {
        let DomainKind::Condition(c) = term.kind() else {
            return false;
        };
        match (c.field_expr(), c.operator(), c.value()) {
            ("state", Operator::Eq, Operand::Str(state)) => posted = state == "posted",
            ("move_type", Operator::In, Operand::List(types)) => {
                invoices = !types.is_empty() && types.iter().all(|t| {
                    matches!(t, Operand::Str(name) if erp_addon_account::invoice::is_invoice(name))
                });
            }
            _ => return false,
        }
    }
    posted
        && invoices
        && args
            .grouping_sets
            .iter()
            .flatten()
            .all(|column| matches!(column.as_str(), "move_type" | "partner_id"))
        && args.aggregates.iter().all(|measure| {
            matches!(
                measure.as_str(),
                "amount_untaxed:sum"
                    | "amount_tax:sum"
                    | "amount_total:sum"
                    | "amount_residual:sum"
                    | "__count"
            )
        })
}

#[methods(Invoice, addon = "account_reporting")]
impl Invoice {
    #[method(override)]
    async fn formatted_read_grouping_sets(
        this: &RecordSet<Invoice>,
        tx: &mut Transaction,
        args: FormattedReadGroupingSets,
        sup: Super,
    ) -> Result<Vec<Vec<Value>>> {
        if !covered(&args) {
            return sup.call(tx, this.as_records(), (args,)).await;
        }
        erp_addon_reporting::storage::read(this.env(), tx, async |tx| {
            sup.call(tx, this.as_records(), (args,)).await
        })
        .await
    }
}
