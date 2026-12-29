// SPDX-License-Identifier: MIT OR Apache-2.0
//! List actions keep the approval, posting and history of each product on its own document.
use erp_addon_base::{
    ir_actions::IrActionsServer,
    server_action::{ActionResult, RunnerCtx},
};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::json;
use erp_sdk::{BoxFuture, ErrorKind, Operation};

#[extend(IrActionsServer, addon = "valuation")]
struct InventoryActions {
    #[field(
        selection,
        selection_add = [
            ("valuation_prepare_closes", "Prepare inventory period closes"),
            ("valuation_submit", "Submit inventory openings and closes"),
            ("valuation_approve", "Approve inventory openings and closes"),
        ],
        ondelete = [("valuation_prepare_closes", "cascade"), ("valuation_submit", "cascade"), ("valuation_approve", "cascade")]
    )]
    state: Option<Arc<str>>,
}

erp_addon_base::server_action_runner!(
    /// Submit each selected draft under the caller's identity.
    SUBMIT = { state: "valuation_submit", multi: true, run: submit }
);
erp_addon_base::server_action_runner!(
    /// Submit an independent decision for each selected adjustment.
    APPROVE = { state: "valuation_approve", multi: true, run: approve }
);

fn submit(ctx: RunnerCtx<'_>) -> BoxFuture<'_, Result<Option<ActionResult>>> {
    Box::pin(review(ctx, "action_submit"))
}

fn approve(ctx: RunnerCtx<'_>) -> BoxFuture<'_, Result<Option<ActionResult>>> {
    Box::pin(review(ctx, "action_approve"))
}

fn db(err: impl std::fmt::Display) -> Error {
    Error::db(format!("Reading selected inventory adjustments: {err}"))
}

/// The first ten failures and the count of the rest. Each line is cut at 380 bytes, because the web
/// client's result check refuses a message over 4096 bytes after the other records were processed.
fn report(processed: usize, failures: &[String]) -> String {
    let mut lines: Vec<String> = failures
        .iter()
        .take(10)
        .map(|line| match line.floor_char_boundary(380) {
            cut if cut < line.len() => format!("{}...", &line[..cut]),
            _ => line.clone(),
        })
        .collect();
    if failures.len() > 10 {
        lines.push(format!("and {} more", failures.len() - 10));
    }
    format!(
        "Processed {processed}. Failed {}. {}",
        failures.len(),
        lines.join("\n")
    )
}

async fn review(mut ctx: RunnerCtx<'_>, method: &'static str) -> Result<Option<ActionResult>> {
    let selected = ctx.records();
    if selected.model_name() != "stock.cost.adjustment" || selected.ids().is_empty() {
        return Err(Error::validation(
            "Choose inventory openings or closes first.",
        ));
    }
    let tx = ctx.tx();
    selected.check_access(tx, Operation::Write).await?;
    let rows = tx
        .query(
            "SELECT a.id,a.kind,concat(t.name->>'en_US',' (#',a.product_id,', ',a.name,')')
         FROM stock_cost_adjustment a JOIN product_product p ON p.id=a.product_id
         JOIN product_template t ON t.id=p.product_tmpl_id
         WHERE a.id=ANY($1) ORDER BY a.company_id,a.product_id,a.date,a.id",
            &[&selected.ids()],
        )
        .await?;
    if rows.len() != selected.ids().len() {
        return Err(Error::validation(
            "Refresh the list of inventory adjustments.",
        ));
    }
    let mut failures = Vec::new();
    let mut processed = 0;
    for row in rows {
        let id: i64 = row.try_get(0).map_err(db)?;
        let kind: &str = row.try_get(1).map_err(db)?;
        let name: &str = row.try_get(2).map_err(db)?;
        if !matches!(kind, "opening" | "opening_import" | "period_close") {
            failures.push(format!("{name}: choose an opening or a period close."));
            continue;
        }
        let record = selected.browse([id])?;
        match tx
            .savepoint(async |tx| record.call::<_, ()>(tx, method, ()).await)
            .await
        {
            Ok(()) => processed += 1,
            Err(e) if matches!(e.kind(), ErrorKind::Validation | ErrorKind::UserError) => {
                failures.push(format!("{name}: {}", e.message()));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(Some(ActionResult::new(json!({
        "type":"ir.actions.client","tag":"display_notification","params":{
            "title":"Inventory openings and closes",
            "message":report(processed, &failures),
            "type":if failures.is_empty() {"success"} else {"warning"},
            "sticky":!failures.is_empty()
        }
    }))?))
}

erp_addon_base::server_action_runner!(
    /// Prepare drafts for primary periodic averages outstanding at the fiscal close.
    PREPARE = { state: "valuation_prepare_closes", multi: true, run: prepare }
);

fn prepare(mut ctx: RunnerCtx<'_>) -> BoxFuture<'_, Result<Option<ActionResult>>> {
    Box::pin(async move {
        let periods = ctx.records();
        if periods.model_name() != "account.fiscal.period" || periods.ids().is_empty() {
            return Err(Error::validation("Choose regular fiscal periods first."));
        }
        let tx = ctx.tx();
        periods.check_access(tx, Operation::Read).await?;
        let open = tx
            .query(
                "SELECT company_id FROM account_fiscal_period
             WHERE id=ANY($1) AND kind='regular' AND status='open' AND stock_lock_status='open'
             ORDER BY company_id,date_to FOR UPDATE",
                &[&periods.ids()],
            )
            .await?;
        if open.len() != periods.ids().len() {
            return Err(Error::validation(
                "Choose open regular periods with stock still open.",
            ));
        }
        // Fence concurrent preparations and physical movements under repeatable read.
        for period in open {
            crate::profile::lock_policy_epoch(tx, period.try_get(0).map_err(db)?, true).await?;
        }
        let pools = tx
            .query(include_str!("prepare_closes.sql"), &[&periods.ids()])
            .await?;
        let mut drafts = Vec::with_capacity(pools.len());
        for pool in pools {
            let (company, book, product, site, end): (i64, i64, i64, Option<i64>, Date) = (
                pool.try_get(0).map_err(db)?,
                pool.try_get(1).map_err(db)?,
                pool.try_get(2).map_err(db)?,
                pool.try_get(3).map_err(db)?,
                pool.try_get(4).map_err(db)?,
            );
            drafts.push(
                RawVals::new()
                    .set_cell("company_id", Cell::Id(company))
                    .set_cell("product_id", Cell::Id(product))
                    .set_cell("site_id", site.map_or(Cell::Null, Cell::Id))
                    .set_cell("target_book_id", Cell::Id(book))
                    .set_cell("date", Cell::Date(end))
                    .set_cell("kind", Cell::Str("period_close".into()))
                    .set_cell(
                        "name",
                        Cell::Str(format!("Period close {end} / #{product}").into()),
                    )
                    .set_cell(
                        "reason",
                        Cell::Str("Periodic weighted average for the fiscal period".into()),
                    ),
            );
        }
        let count = drafts.len();
        if !drafts.is_empty() {
            periods
                .env()
                .records("stock.cost.adjustment")?
                .create(tx, drafts)
                .await?;
        }
        Ok(Some(ActionResult::new(json!({
            "type":"ir.actions.client","tag":"display_notification","params":{
                "title":"Inventory period closes",
                "message":format!("Created {count} drafts. Review them in Inventory Cost Adjustments.")
            }
        }))?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_of_failures_fits_the_notification() {
        let lines = |count: usize, reason: &str| -> Vec<String> {
            (1..=count).map(|n| format!("P{n}: {reason}")).collect()
        };
        assert_eq!(report(3, &[]), "Processed 3. Failed 0. ");
        assert_eq!(
            report(1, &lines(2, "no.")),
            "Processed 1. Failed 2. P1: no.\nP2: no."
        );
        let ten = report(0, &lines(10, "no."));
        assert!(ten.ends_with("\nP10: no."), "{ten}");

        let many = report(
            4,
            &lines(
                60,
                "Choose an open fiscal period and a stock account before you submit.",
            ),
        );
        assert!(many.starts_with("Processed 4. Failed 60. P1: "), "{many}");
        assert!(many.ends_with("submit.\nand 50 more"), "{many}");
        assert!(
            many.contains("\nP10: ") && !many.contains("P11: "),
            "{many}"
        );
        assert!(many.len() <= 4096, "{} bytes", many.len());

        // Names and reasons have no length limit of their own; a cut never splits a character.
        let long = report(4, &lines(1000, &"\u{e9}".repeat(3000)));
        assert!(long.len() <= 4096, "{} bytes", long.len());
        assert!(long.contains("\u{e9}...\nP10: ") && long.ends_with("\nand 990 more"));
    }
}
