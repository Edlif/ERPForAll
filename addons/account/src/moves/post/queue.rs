// SPDX-License-Identifier: MIT OR Apache-2.0
//! Deferred posting uses the caller's durable job principal. Each transaction
//! owns one journal/period singleton and at most one bounded batch.
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use erp_addon_base::{
    ir_actions::IrActionsServer,
    ir_approval_policy::{ApprovalCall, require_background_call},
    server_action::{ActionResult, RunnerCtx},
};
use erp_sdk::blob::{digests, to_hex};
use erp_sdk::jobs::{
    EnqueueRequest, HandlerRef, JobKey, JobKindDecl, JobKindRequirement, OnDuplicate, StepArgs,
    StepOutcome,
};
use erp_sdk::prelude::*;
use erp_sdk::sequence::{SequenceReset, resolve_period_key};
use erp_sdk::serde_json::{self, json};
use erp_sdk::{BoxFuture, CompanyId, PrincipalKind, Row};

use super::{
    AccountMove, FiscalCalendar, accounting_dates, authorize, db, read_headers, sorted_ids,
};

const KIND: &str = "account.post_invoices";
const BATCH: usize = 50;
const MAX_ITEMS: i64 = 1_000;
// JSONB text per [positive bigint, "64 hex digits"], including the outer separators.
const DOCUMENT_BYTES: usize = 19 + 64 + 8;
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
        Ok(Some(ActionResult::new(
            enqueue(ctx.tx(), moves, true).await?,
        )?))
    })
}

// The worker re-enters the model directly, outside the RPC policy check.
// Resolve the same companies at request time and again when the batch runs.
async fn check_policy(
    tx: &mut Transaction,
    env: &Env,
    companies: &[Option<CompanyId>],
    via_server_action: bool,
) -> Result<()> {
    let caller = env.principal();
    if caller.kind() == PrincipalKind::System && env.su() {
        return Ok(());
    }
    // A stored user job cannot represent a scoped key or impersonation.
    if caller.kind() != PrincipalKind::User || caller.actor().is_some() || caller.scope().is_some()
    {
        return Err(Error::access(
            "Queue invoice posting from a direct user session.",
        ));
    }
    if via_server_action {
        let call = ApprovalCall::on_records("account.move", "action_queue_post", companies)?;
        require_background_call(env, tx, &call).await?;
    }
    let call = ApprovalCall::on_records("account.move", "action_post", companies)?;
    require_background_call(env, tx, &call).await
}

// Labels and due dates can be edited without touching the draft header. Include
// line versions and tax links in a single ordered read. The command ID also
// catches a later write in the transaction that enqueued the batch.
async fn revisions(tx: &mut Transaction, ids: &[i64]) -> Result<Vec<Row>> {
    let rows = tx.query(
        "SELECT m.id, encode(sha256(convert_to(concat_ws(':', m.id, m.xmin, m.cmin, v.items), 'UTF8')), 'hex'),
                m.state, m.move_type, m.company_id, coalesce(v.taxed, false), coalesce(v.item_count, 0)
         FROM account_move m
         LEFT JOIN (
             SELECT l.move_id, count(*) AS item_count,
                    string_agg(concat_ws(':', l.id, l.xmin, l.cmin, t.account_tax_id),
                               ',' ORDER BY l.id, t.account_tax_id) AS items,
                    bool_or(l.tax_line_id IS NOT NULL OR l.tax_repartition_line_id IS NOT NULL
                            OR t.account_tax_id IS NOT NULL) AS taxed
             FROM account_move_line l
             LEFT JOIN account_move_line_account_tax_rel t ON t.account_move_line_id=l.id
             WHERE l.move_id=ANY($1::int8[]) GROUP BY l.move_id
         ) v ON v.move_id=m.id
         WHERE m.id=ANY($1::int8[]) ORDER BY m.id",
        &[&ids],
    ).await?;
    if rows.len() != ids.len() {
        return Err(Error::missing("A queued invoice no longer exists."));
    }
    Ok(rows)
}

async fn individual_posting(tx: &mut Transaction, moves: &Records) -> Result<bool> {
    if tx
        .exposure()
        .get(moves.model_id(), "_review_posting")
        .is_none()
    {
        return Ok(false);
    }
    // Review integrations without a batching decision still get one draft at a time.
    if tx
        .exposure()
        .get(moves.model_id(), "_individual_posting_required")
        .is_none()
    {
        return Ok(true);
    }
    moves.call(tx, "_individual_posting_required", ()).await
}

fn request(uid: i64, key: &JobKey, batch: &[(i64, String)]) -> Result<EnqueueRequest> {
    let mut dedup = uid.to_string();
    if batch.len() <= 5 {
        // Match jobs still live from the previous five-document worker.
        for (_, revision) in batch {
            dedup.push(':');
            dedup.extend(revision.chars().take(32));
        }
    } else {
        // Revisions include the invoice ID, are fixed width and ordered by ID.
        // Hash all of them together to keep the key under 200 bytes.
        let revisions: String = batch.iter().map(|(_, rev)| rev.as_str()).collect();
        dedup.push_str(":batch:");
        dedup.push_str(&to_hex(&digests(revisions.as_bytes()).0));
    }
    EnqueueRequest::new(KIND)
        .singleton(key.clone())
        .dedup(JobKey::new(&dedup)?, OnDuplicate::Keep)
        .payload(&batch)
}

async fn enqueue(
    tx: &mut Transaction,
    moves: &Records,
    via_server_action: bool,
) -> Result<serde_json::Value> {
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
    let companies = headers
        .iter()
        .map(|h| CompanyId::new(h.company).map(Some))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    check_policy(tx, moves.env(), &companies, via_server_action).await?;
    let rows = revisions(tx, &ids).await?;
    let mut taxed = BTreeSet::new();
    for row in &rows {
        if row.try_get::<_, bool>(5).map_err(db)? {
            taxed.insert(row.try_get::<_, i64>(0).map_err(db)?);
        }
    }
    let dates = accounting_dates(tx, moves.env(), &headers, &taxed).await?;
    let mut calendars = BTreeMap::new();
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for ((header, date), row) in headers.iter().zip(dates).zip(rows) {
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
        let revision: String = row.try_get(1).map_err(db)?;
        let items: i64 = row.try_get(6).map_err(db)?;
        groups
            .entry((header.company, key))
            .or_default()
            .push((header.id, revision, items));
    }
    // Eleven documents fit even the minimum permitted payload of 1 KiB.
    let capacity = if groups
        .values()
        .any(|group| group.len() * DOCUMENT_BYTES > 1_024)
    {
        BATCH.min(tx.job_payload_max_bytes().await? / DOCUMENT_BYTES)
    } else {
        BATCH
    };
    let mut requests = Vec::new();
    let uid = moves.env().uid();
    for ((_, key), documents) in groups {
        let key = JobKey::new(&key)?;
        let limit = if documents.len() > 1
            && individual_posting(tx, &moves.browse(documents.iter().map(|d| d.0))?).await?
        {
            1
        } else {
            capacity
        };
        let mut batch = Vec::new();
        let mut items = 0;
        for (id, revision, count) in documents {
            // Never split an invoice. An oversized invoice gets a job to itself.
            if !batch.is_empty() && (batch.len() == limit || items + count > MAX_ITEMS) {
                requests.push(request(uid, &key, &batch)?);
                batch.clear();
                items = 0;
            }
            batch.push((id, revision));
            items += count;
        }
        requests.push(request(uid, &key, &batch)?);
    }
    let jobs = tx.enqueue_many(moves.env(), requests).await?;
    let added = jobs.iter().filter(|j| j.is_new()).count();
    Ok(json!({
        "type": "ir.actions.client",
        "tag": "display_notification",
        "params": {
            "type": "info",
            "message": format!("Posting requested for {} documents. New batches: {added}. Already queued: {}. Processing requires an active invoice worker. Refresh to check posting or approval.", ids.len(), jobs.len() - added)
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
        Ok(Value::Json(Arc::new(
            enqueue(tx, this.as_records(), false).await?,
        )))
    }

    #[method]
    async fn _post_queued_invoices(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
        args: StepArgs,
    ) -> Result<StepOutcome> {
        let batch: Vec<(i64, String)> = serde_json::from_value(args.payload)
            .map_err(|_| Error::validation("Invalid invoice posting job."))?;
        if batch.is_empty() || batch.len() > BATCH || batch.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err(Error::validation("Invalid invoice posting batch."));
        }
        let ids: Vec<_> = batch.iter().map(|row| row.0).collect();
        let moves = this.as_records().browse(ids.iter().copied())?;
        authorize(tx, &moves, "post").await?;
        let rows = revisions(tx, &ids).await?;
        let mut companies = Vec::new();
        let mut pending = Vec::new();
        for ((id, revision), row) in batch.iter().zip(rows) {
            let state: String = row.try_get(2).map_err(db)?;
            if state == "posted" {
                continue;
            }
            if state != "draft"
                || row.try_get::<_, &str>(1).map_err(db)? != revision
                || !crate::invoice::is_invoice(row.try_get::<_, &str>(3).map_err(db)?)
            {
                return Err(Error::validation(format!(
                    "Invoice {id} changed after queueing. Review and queue the batch again."
                )));
            }
            companies.push(Some(CompanyId::new(row.try_get(4).map_err(db)?)?));
            pending.push(*id);
        }
        if !pending.is_empty() {
            check_policy(tx, moves.env(), &companies, false).await?;
            let drafts = moves.browse(pending.iter().copied())?;
            if pending.len() > 1 && individual_posting(tx, &drafts).await? {
                return Err(Error::validation(
                    "Posting review changed after queueing. Queue these invoices again for individual review.",
                ));
            }
            // Re-enter the complete override chain under the original principal.
            drafts.call::<_, ()>(tx, "action_post", ()).await?;
        }
        Ok(StepOutcome::done(
            json!({"processed": pending.len(), "already_posted": ids.len()-pending.len()}),
            ids.len() as u64,
        ))
    }
}
