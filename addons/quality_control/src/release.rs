// SPDX-License-Identifier: MIT OR Apache-2.0
//! Optional, fixed-stage review of failed transfer inspections. The receipt is the
//! only pending state. The stock gate continues to require a real release.
use super::{QualityCheck, db_err, validate_disposition, write_inspection_fields};
use erp_sdk::{
    Operation, PrincipalKind, UserId,
    prelude::*,
    serde_json::json,
    settings::{PanelItemDecl, PanelItemValue, SettingsScope},
};
use std::collections::BTreeMap;

const MODEL: &str = "quality.check";
const MANAGER: &str = "stock.group_stock_manager";

fn settings() -> Result<Vec<PanelItemDecl>> {
    Ok(vec![
        PanelItemDecl::module_toggle(
            "quality_control.module_approvals",
            "Install My approvals",
            "approvals",
        )?
        .app("stock")?
        .block("Quality hold reviews")?
        .access(&["base.group_system"])?,
    ])
}

fn resolve<'a>(
    _: &'a Env,
    _: &'a mut Transaction,
    _: &'a SettingsScope,
    key: &'a str,
) -> erp_sdk::BoxFuture<'a, Result<PanelItemValue>> {
    Box::pin(async move {
        Err(Error::programming(format!(
            "Unknown quality setting: {key}."
        )))
    })
}
erp_sdk::settings_panel_items!(settings, resolve);

fn inbox(env: &Env) -> Result<Option<Records>> {
    env.registry()
        .model("approval.workflow")
        .map(|_| env.records("approval.request.view"))
        .transpose()
}

async fn lock_manager(records: &Records, tx: &mut Transaction) -> Result<i64> {
    let id = records.ensure_one()?.int()?;
    records.check_access(tx, Operation::Write).await?;
    if !tx.has_group(records.env(), MANAGER).await? {
        return Err(Error::access(
            "Only inventory managers can release a quality hold.",
        ));
    }
    tx.flush().await?;
    records.lock_for_update(tx, true).await?;
    tx.invalidate_records(records, None).await?;
    records.check_access(tx, Operation::Write).await?;
    Ok(id)
}

async fn check_failure(records: &Records, tx: &mut Transaction) -> Result<()> {
    let state = records.cell(tx, "quality_state").await?;
    let reason = records.cell(tx, "release_note").await?;
    validate_disposition(&state, &reason)
}

async fn release(records: &Records, tx: &mut Transaction, id: i64) -> Result<()> {
    let mut vals = RawVals::new();
    vals.insert("released_by".into(), Cell::Id(records.env().uid()));
    vals.insert("released_at".into(), Cell::DateTime(DateTime::now()));
    write_inspection_fields(records, tx, id, vals).await
}

pub(super) fn changes_evidence(vals: &RawVals) -> bool {
    [
        "name",
        "title",
        "test_type",
        "measure",
        "norm",
        "tolerance_min",
        "tolerance_max",
        "worksheet_notes",
        "team_id",
        "release_note",
    ]
    .iter()
    .any(|field| vals.contains(field))
}

pub(super) async fn ensure_editable(tx: &mut Transaction, ids: &[i64]) -> Result<()> {
    if !tx
        .query(
            "SELECT 1 FROM ir_approval_request WHERE target_model='quality.check'
          AND document_id=ANY($1) AND state='pending' LIMIT 1",
            &[&ids],
        )
        .await?
        .is_empty()
    {
        return Err(Error::validation(
            "Withdraw the pending quality review before changing this inspection.",
        ));
    }
    Ok(())
}

// Bind the failed check and the proposed correction to the fixed policy revision.
// Compare the same fields again under the source lock at decision time.
async fn facts(tx: &mut Transaction, id: i64) -> Result<(i64, String)> {
    let rows = tx
        .query(
            "SELECT user_id, encode(sha256(convert_to(jsonb_build_array(
            'approvals.quality_releases:v1', id, company_id, name, title, picking_id,
            product_id, lot_id, point_id, team_id, quality_state, test_type, measure, norm,
            tolerance_min, tolerance_max, worksheet_notes, user_id, control_date, release_note
         )::text, 'UTF8')), 'hex') FROM quality_check WHERE id=$1 AND picking_id IS NOT NULL",
            &[&id],
        )
        .await?;
    let row = rows
        .first()
        .ok_or_else(|| Error::validation("A quality release review requires a transfer."))?;
    Ok((
        row.try_get::<_, Option<i64>>(0)
            .map_err(db_err)?
            .unwrap_or(0),
        row.try_get(1).map_err(db_err)?,
    ))
}

pub(super) async fn request(records: &Records, tx: &mut Transaction) -> Result<()> {
    let id = lock_manager(records, tx).await?;
    check_failure(records, tx).await?;
    if records.cell(tx, "released_at").await? != Cell::Null {
        return Ok(());
    }
    if records.cell(tx, "picking_id").await? != Cell::Null {
        let rows = tx
            .query(
                "SELECT state,payload FROM ir_approval_request WHERE target_model='quality.check'
             AND document_id=$1 ORDER BY id DESC LIMIT 1 FOR UPDATE",
                &[&id],
            )
            .await?;
        if rows.is_empty() && inbox(records.env())?.is_none() {
            return release(records, tx, id).await;
        }
        let (inspector, digest) = facts(tx, id).await?;
        if let Some(row) = rows.first() {
            let state: &str = row.try_get(0).map_err(db_err)?;
            let identical = row.try_get::<_, &str>(1).map_err(db_err)? == digest;
            if state == "pending" {
                if !identical {
                    return Err(Error::conflict("Withdraw the stale quality review first."));
                }
                return Ok(());
            }
            if identical && matches!(state, "denied" | "cancelled") {
                return Err(Error::validation(
                    "Correct the disposition before resubmitting the release.",
                ));
            }
        }
        if let Some(inbox) = inbox(records.env())?
            && inbox
                .call::<_, bool>(
                    tx,
                    "_native_submit_bound",
                    (MODEL.to_owned(), id, MANAGER.to_owned(), inspector, digest),
                )
                .await?
        {
            return tx.invalidate_records(records, None).await;
        }
    }
    release(records, tx, id).await
}

// Form actions carry the visible request ID. A delayed click must never decide
// or withdraw a replacement cycle, even if its inspection number is unchanged.
async fn current_review(records: &Records, tx: &mut Transaction) -> Result<(Records, i64)> {
    let id = lock_manager(records, tx).await?;
    let env = records.env();
    let inbox = inbox(env)?.ok_or_else(|| Error::validation("Install My approvals first."))?;
    let Some(Value::Str(cycle)) = env.context().get("release_cycle") else {
        return Err(Error::validation(
            "Reopen the quality check before deciding.",
        ));
    };
    let rows=tx.query("SELECT id FROM ir_approval_request WHERE target_model='quality.check' AND document_id=$1 AND state='pending' FOR UPDATE",&[&id]).await?;
    let Some(row) = rows.first() else {
        return Err(Error::conflict("The quality review is no longer pending."));
    };
    let request: i64 = row.try_get(0).map_err(db_err)?;
    if cycle.as_ref() != request.to_string() {
        return Err(Error::conflict(
            "The quality review changed. Reopen the check.",
        ));
    }
    inbox
        .browse([request])?
        .check_access(tx, Operation::Read)
        .await?;
    Ok((inbox, id))
}

#[methods(QualityCheck, addon = "quality_control")]
impl QualityCheck {
    #[method]
    #[rpc(effect=write)]
    async fn action_approve_release(
        this: &RecordSet<QualityCheck>,
        tx: &mut Transaction,
    ) -> Result<()> {
        let (inbox, id) = current_review(this.as_records(), tx).await?;
        if !inbox
            .call::<_, bool>(
                tx,
                "_native_decide",
                (MODEL.to_owned(), id, true, String::new()),
            )
            .await?
        {
            return Err(Error::conflict("The quality review is no longer pending."));
        }
        Ok(())
    }

    #[method]
    #[rpc(effect=write)]
    async fn action_withdraw_release(
        this: &RecordSet<QualityCheck>,
        tx: &mut Transaction,
    ) -> Result<()> {
        let (inbox, id) = current_review(this.as_records(), tx).await?;
        if !inbox
            .call::<_, bool>(
                tx,
                "_native_cancel",
                (
                    MODEL.to_owned(),
                    id,
                    "Quality release withdrawn for correction".to_owned(),
                ),
            )
            .await?
        {
            return Err(Error::conflict("The quality review is no longer pending."));
        }
        tx.invalidate_records(this.as_records(), None).await
    }

    #[method]
    async fn _approval_apply(
        this: &RecordSet<QualityCheck>,
        tx: &mut Transaction,
        stage: i64,
        approve: bool,
        _reason: String,
    ) -> Result<()> {
        let records = this.as_records();
        let env = this.env();
        let id = lock_manager(records, tx).await?;
        if stage != 1 || env.principal().kind() != PrincipalKind::User || env.su() {
            return Err(Error::access(
                "An independent inventory manager must decide the release.",
            ));
        }
        check_failure(records, tx).await?;
        let (inspector, digest) = facts(tx, id).await?;
        let rows=tx.query(
            "SELECT r.document_submitter_id FROM ir_approval_request r
              JOIN quality_check q ON q.id=r.document_id AND q.company_id=r.document_company_id
              JOIN stock_picking p ON p.id=q.picking_id AND p.company_id=q.company_id
              JOIN res_company_users_rel m ON m.user_id=r.document_submitter_id AND m.cid=q.company_id
              JOIN res_users u ON u.id=r.document_submitter_id AND u.active AND NOT u.share
             WHERE r.target_model='quality.check' AND r.document_id=$1 AND r.state='pending'
               AND r.requester_id=$2 AND r.payload=$3 AND q.released_at IS NULL
               AND r.document_submitter_id<>$4 AND q.user_id<>$4
               AND p.state NOT IN ('done','cancel') FOR SHARE OF p",
            &[&id,&inspector,&digest,&env.uid()]).await?;
        let row = rows.first().ok_or_else(|| {
            Error::conflict("The quality release changed. Withdraw it and submit the correction.")
        })?;
        let requester = UserId::new(row.try_get(0).map_err(db_err)?)?;
        if !tx.user_has_group(env, requester, MANAGER).await? {
            return Err(Error::access(
                "The submitting manager can no longer request a release.",
            ));
        }
        records
            .related(tx, "picking_id")
            .await?
            .check_access(tx, Operation::Read)
            .await?;
        if approve {
            release(records, tx, id).await?;
        }
        Ok(())
    }

    #[compute(depends=["released_at","quality_state"],depends_context=["uid","allowed_company_ids"])]
    async fn _approval_visible(
        this: &RecordSet<QualityCheck>,
        tx: &mut Transaction,
        out: &mut Assign<'_, QualityCheck>,
    ) -> Result<()> {
        let records = this.as_records();
        let mut reviews = BTreeMap::new();
        let mut eligible = Vec::new();
        if let Some(inbox) = inbox(this.env())? {
            let ids: Vec<i64> = inbox
                .call(tx, "_native_visible", (MODEL.to_owned(), records.ids()))
                .await?;
            if !ids.is_empty() {
                let rows=tx.query("SELECT DISTINCT ON (document_id) document_id,id,state FROM ir_approval_request WHERE target_model='quality.check' AND document_id=ANY($1) ORDER BY document_id,id DESC",&[&ids]).await?;
                for row in rows {
                    let id: i64 = row.try_get(0).map_err(db_err)?;
                    let cycle: i64 = row.try_get(1).map_err(db_err)?;
                    let status: String = row.try_get(2).map_err(db_err)?;
                    reviews.insert(id, (cycle, status));
                }
                eligible = inbox
                    .search(
                        tx,
                        &(Domain::field("id")?
                            .in_(reviews.values().map(|v| v.0).collect::<Vec<_>>())
                            & Domain::field("to_review")?.eq(true)),
                    )
                    .await?
                    .ids();
            }
        }
        let states = records.cells(tx, "quality_state").await?;
        let released = records.cells(tx, "released_at").await?;
        for (i, id) in records.rec_ids().iter().enumerate() {
            let visible = reviews.get(&id.get());
            let status = if matches!(&states[i],Cell::Str(s) if s.as_ref()=="fail") {
                Some(if released[i] != Cell::Null {
                    "released"
                } else {
                    visible.map_or("held", |v| v.1.as_str())
                })
            } else {
                None
            };
            out.set(
                i,
                QualityCheck::RELEASE_STATUS,
                status.map(Arc::<str>::from),
            )?;
            out.set(
                i,
                QualityCheck::RELEASE_CYCLE,
                visible.map(|v| Arc::<str>::from(v.0.to_string())),
            )?;
            out.set(
                i,
                QualityCheck::CAN_REVIEW_RELEASE,
                visible.is_some_and(|v| eligible.contains(&v.0)),
            )?;
        }
        Ok(())
    }

    #[method]
    #[rpc(effect=read)]
    async fn action_approval_history(
        this: &RecordSet<QualityCheck>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let source = this.as_records();
        let id = source.ensure_one()?.int()?;
        source.check_access(tx, Operation::Read).await?;
        let inbox =
            inbox(this.env())?.ok_or_else(|| Error::validation("Install My approvals first."))?;
        let visible: Vec<i64> = inbox
            .call(tx, "_native_visible", (MODEL.to_owned(), vec![id]))
            .await?;
        if visible.is_empty() {
            return Err(Error::access("This review is unavailable."));
        }
        Ok(Value::Json(Arc::new(json!({
            "type": "ir.actions.act_window", "name": "Release history",
            "res_model": "approval.request.view", "target": "current",
            "domain": [["target_model", "=", MODEL], ["document_id", "=", id]],
            "views": [[false, "list"], [false, "form"]]
        }))))
    }
}
