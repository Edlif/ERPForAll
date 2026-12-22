// SPDX-License-Identifier: MIT OR Apache-2.0
//! Hourly checkpoints catch the start of each company's local day and retry shortages.
use std::time::Duration;

use erp_sdk::jobs::{HandlerRef, JobKindDecl, JobKindRequirement, Schedule, StepArgs, StepOutcome};
use erp_sdk::prelude::*;

use crate::StockMove;

const WORKER: &str = "stock.user_reservation";
const KIND: &str = "stock.reserve_due";
const BATCH: usize = 100;
const REQUIRED: [JobKindRequirement; 1] = [JobKindRequirement::new(KIND, "erp-addon-stock")];

erp_sdk::jobs::register_job_kind!(
    RESERVE_DUE,
    JobKindDecl::new(
        "stock",
        KIND,
        HandlerRef::Step {
            model: "stock.move",
            method: "_reserve_due"
        }
    )
    .schedule(Schedule::every(Duration::from_secs(3600), WORKER))
);

/// Keep the stock scheduler linked in every server binary.
pub fn job_kinds() -> &'static [JobKindRequirement] {
    std::hint::black_box(&RESERVE_DUE);
    &REQUIRED
}

fn decode(error: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::db("Could not read moves due for reservation.").with_source(error)
}

#[methods(StockMove, addon = "stock")]
impl StockMove {
    /// A step handles one company, in the normal transfer, move and quant lock order.
    /// Advance even on zero free stock. A shortage must never loop or starve later moves.
    #[method]
    async fn _reserve_due(
        this: &RecordSet<StockMove>,
        tx: &mut Transaction,
        args: StepArgs,
    ) -> Result<StepOutcome> {
        if !this.env().su() {
            let worker = erp_sdk::script::XmlId::parse(WORKER)
                .map_err(|e| Error::invariant(e.to_string()))?;
            let actor = erp_sdk::script::env_ref(tx, this.env(), &worker, true)
                .await?
                .ok_or_else(|| Error::invariant("Missing stock reservation scheduler."))?;
            if actor.model_name() != "res.users" || actor.int()? != this.env().uid() {
                return Err(Error::access(
                    "Only the stock reservation scheduler may run this job.",
                ));
            }
        }
        let seen = |key: &str| {
            args.progress
                .as_ref()
                .and_then(|progress| progress[key].as_i64())
                .unwrap_or(0)
        };
        let (company, last) = (seen("company"), seen("move"));
        tx.flush().await?;
        // The private worker needs all opted-in operation types across companies. It accepts
        // no target ids or effective date, and cannot assign manual or blocked moves.
        let limit = (BATCH + 1) as i64;
        let rows = tx
            .query(
                "SELECT m.company_id, m.id FROM stock_move m
                 JOIN res_company c ON c.id=m.company_id
                 LEFT JOIN stock_picking p ON p.id=m.picking_id
                 JOIN stock_picking_type t ON t.id=COALESCE(m.picking_type_id,p.picking_type_id)
                 WHERE (m.company_id,m.id)>($1::bigint,$2::bigint)
                   AND t.reservation_method='by_date'
                   AND m.state IN ('confirmed','partially_available')
                   AND m.reservation_date <= (transaction_timestamp() AT TIME ZONE c.tz)::date
                 ORDER BY m.company_id,m.id LIMIT $3",
                &[&company, &last, &limit],
            )
            .await?;
        let Some(first) = rows.first() else {
            return Ok(StepOutcome::done(erp_sdk::serde_json::json!({}), 0));
        };
        let company: i64 = first.try_get(0).map_err(decode)?;
        let mut moves = Vec::new();
        for row in &rows {
            if moves.len() == BATCH || row.try_get::<_, i64>(0).map_err(decode)? != company {
                break;
            }
            moves.push(row.try_get::<_, i64>(1).map_err(decode)?);
        }
        let env = this
            .env()
            .with_context_replaced(erp_sdk::Context::new())
            .without_default_overrides()
            .sudo(true)
            .with_company(company)?;
        let roots = crate::move_counters::lock_move_roots(tx, &moves, &[]).await?;
        let transfers = env.records("stock.picking")?.browse(roots)?;
        let before = crate::state_history::before(tx, &transfers).await?;
        crate::reservation::assign_moves(&transfers, tx, &moves).await?;
        crate::state_history::report(tx, &transfers, before).await?;
        let progress = erp_sdk::serde_json::json!({"company":company,"move":moves.last()});
        let processed = moves.len() as u64;
        Ok(if rows.len() > moves.len() {
            StepOutcome::more(progress, processed, None)
        } else {
            StepOutcome::done(progress, processed)
        })
    }
}
