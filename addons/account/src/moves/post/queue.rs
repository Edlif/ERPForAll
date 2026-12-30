// SPDX-License-Identifier: MIT OR Apache-2.0
//! Deferred posting uses the caller's durable job principal. Each transaction
//! owns one journal/period singleton and at most one bounded batch.
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use erp_addon_base::{
    ir_actions::IrActionsServer,
    server_action::{ActionResult, RunnerCtx},
};
use erp_sdk::BoxFuture;
use erp_sdk::jobs::{
    EnqueueRequest, HandlerRef, JobKey, JobKindDecl, JobKindRequirement, OnDuplicate, StepArgs,
    StepOutcome,
};
use erp_sdk::prelude::*;
use erp_sdk::sequence::{SequenceReset, resolve_period_key};
use erp_sdk::serde_json::{self, json};

use super::{
    AccountMove, FiscalCalendar, accounting_dates, authorize, db, read_headers, sorted_ids,
};

const KIND: &str = "account.post_invoices";
const BATCH: usize = 5;
const MAX_SELECTION: usize = 250;

erp_sdk::jobs::register_job_kind!(
    POST_INVOICES,
    JobKindDecl::new(
        "account",
        KIND,
        HandlerRef::Step {
            model: "account.move",
            method: "_post_queued_invoices"
        }
    )
    .max_attempts(4)
    .max_concurrency(NonZeroU32::MIN.saturating_add(1))
);

/// Require the posting handler in every server that can accept queued work.
pub fn posting_job_kinds() -> &'static [JobKindRequirement] {
    std::hint::black_box(&POST_INVOICES);
    const REQUIRED: [JobKindRequirement; 1] = [JobKindRequirement::new(KIND, "erp-addon-account")];
    &REQUIRED
}

#[extend(IrActionsServer, addon = "account")]
struct PostingActions {
    #[field(
        selection,
        selection_add = [("account_queue_post", "Queue invoice posting")],
        ondelete = [("account_queue_post", "cascade")]
    )]
    state: Option<Arc<str>>,
}

erp_addon_base::server_action_runner!(
    /// Queue the selected draft invoices from the Actions menu.
    QUEUE_POST = { state: "account_queue_post", multi: true, run: queue_selected }
);

fn queue_selected(mut ctx: RunnerCtx<'_>) -> BoxFuture<'_, Result<Option<ActionResult>>> {
    Box::pin(async move {
        let moves = ctx.records();
        if moves.model_name() != "account.move" {
            return Err(Error::validation("Select invoices or bills to queue."));
        }
        Ok(Some(ActionResult::new(enqueue(ctx.tx(), moves).await?)?))
    })
}

async fn enqueue(tx: &mut Transaction, moves: &Records) -> Result<serde_json::Value> {
    let ids = sorted_ids(moves);
    if ids.is_empty() || ids.len() > MAX_SELECTION {
        return Err(Error::validation(format!(
            "Select between 1 and {MAX_SELECTION} draft invoices or bills."
        )));
    }
    authorize(tx, moves, "queue posting of").await?;
    tx.flush().await?;
    let headers = read_headers(tx, &ids).await?;
    if headers
        .iter()
        .any(|h| h.state != "draft" || !crate::invoice::is_invoice(&h.move_type))
    {
        return Err(Error::validation(
            "Only draft invoice documents can be queued.",
        ));
    }
    // Draft line mutations also touch the header through hold_draft_entries.
    // A later edit, cancellation or reset must invalidate the original request.
    let mut revisions = BTreeMap::new();
    let mut taxed = BTreeSet::new();
    for row in tx.query(
        "SELECT m.id, m.xmin::text::int8, EXISTS (
            SELECT FROM account_move_line l WHERE l.move_id=m.id AND
              (l.tax_line_id IS NOT NULL OR l.tax_repartition_line_id IS NOT NULL OR
               EXISTS (SELECT FROM account_move_line_account_tax_rel t WHERE t.account_move_line_id=l.id)))
         FROM account_move m WHERE m.id=ANY($1::int8[])",
        &[&ids],
    ).await? {
        let id: i64 = row.try_get(0).map_err(db)?;
        revisions.insert(id, row.try_get::<_, i64>(1).map_err(db)?);
        if row.try_get::<_, bool>(2).map_err(db)? {
            taxed.insert(id);
        }
    }
    let dates = accounting_dates(tx, moves.env(), &headers, &taxed).await?;
    let mut calendars = BTreeMap::new();
    let mut groups = BTreeMap::<String, Vec<(i64, i64)>>::new();
    for (header, date) in headers.iter().zip(dates) {
        let calendar = match calendars.entry(header.root_company) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(FiscalCalendar::read(tx, header.root_company).await?)
            }
            std::collections::btree_map::Entry::Occupied(slot) => slot.into_mut(),
        };
        let year = calendar.year_end().fiscal_year_of(date)?;
        let period = resolve_period_key(
            SequenceReset::parse(&header.journal_reset)?,
            date,
            Some(&year),
        )?;
        let key = format!("{KIND}:{}:{}", header.journal, period.as_str());
        let revision = revisions
            .get(&header.id)
            .ok_or_else(|| Error::missing("Invoice no longer exists."))?;
        groups.entry(key).or_default().push((header.id, *revision));
    }
    // The approval service can submit just one document at a time.
    let limit = if tx
        .exposure()
        .get(moves.model_id(), "_review_posting")
        .is_some()
    {
        1
    } else {
        BATCH
    };
    let mut requests = Vec::new();
    for (key, documents) in groups {
        for batch in documents.chunks(limit) {
            let mut dedup = moves.env().uid().to_string();
            for (id, revision) in batch {
                use std::fmt::Write;
                write!(dedup, ":{id}:{revision}")
                    .map_err(|_| Error::internal("Cannot build posting key."))?;
            }
            requests.push(
                EnqueueRequest::new(KIND)
                    .singleton(JobKey::new(&key)?)
                    .dedup(JobKey::new(&dedup)?, OnDuplicate::Keep)
                    .payload(&json!(batch))?,
            );
        }
    }
    let jobs = tx.enqueue_many(moves.env(), requests).await?;
    let added = jobs.iter().filter(|j| j.is_new()).count();
    Ok(json!({
        "type": "ir.actions.client",
        "tag": "display_notification",
        "params": {
            "type": "info",
            "message": format!("Posting requested for {} documents. New batches: {added}. Already queued: {}. Refresh to check posting or approval.", ids.len(), jobs.len() - added)
        }
    }))
}

#[methods(AccountMove, addon = "account")]
impl AccountMove {
    /// Schedule posting without making the interactive request wait for numbering.
    #[method]
    #[rpc(effect = write)]
    pub async fn action_queue_post(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        Ok(Value::Json(Arc::new(enqueue(tx, this.as_records()).await?)))
    }

    #[method]
    async fn _post_queued_invoices(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
        args: StepArgs,
    ) -> Result<StepOutcome> {
        let batch: Vec<(i64, i64)> = serde_json::from_value(args.payload)
            .map_err(|_| Error::validation("Invalid invoice posting job."))?;
        if batch.is_empty() || batch.len() > BATCH || batch.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err(Error::validation("Invalid invoice posting batch."));
        }
        let ids: Vec<_> = batch.iter().map(|row| row.0).collect();
        let moves = this.as_records().browse(ids.iter().copied())?;
        authorize(tx, &moves, "post").await?;
        let rows = tx
            .query(
                "SELECT id, xmin::text::int8, state, move_type FROM account_move
             WHERE id=ANY($1::int8[]) ORDER BY id",
                &[&ids],
            )
            .await?;
        if rows.len() != ids.len() {
            return Err(Error::missing("A queued invoice no longer exists."));
        }
        let mut pending = Vec::new();
        for ((id, revision), row) in batch.iter().zip(rows) {
            let state: String = row.try_get(2).map_err(db)?;
            if state == "posted" {
                continue;
            }
            if state != "draft"
                || row.try_get::<_, i64>(1).map_err(db)? != *revision
                || !crate::invoice::is_invoice(row.try_get::<_, &str>(3).map_err(db)?)
            {
                return Err(Error::validation(format!(
                    "Invoice {id} changed after queueing. Review and queue the batch again."
                )));
            }
            pending.push(*id);
        }
        if !pending.is_empty() {
            // Re-enter the complete override chain under the original principal.
            moves
                .browse(pending.iter().copied())?
                .call::<_, ()>(tx, "action_post", ())
                .await?;
        }
        Ok(StepOutcome::done(
            json!({"processed": pending.len(), "already_posted": ids.len()-pending.len()}),
            ids.len() as u64,
        ))
    }
}
