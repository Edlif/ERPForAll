// SPDX-License-Identifier: MIT OR Apache-2.0
//! Render a saved draft using the same synchronization, defaulting and allocation logic as Post.
use std::collections::{BTreeMap, BTreeSet};

use erp_sdk::{Operation, SavepointOutcome, prelude::*, serde_json::json};

use crate::moves::{
    AccountMove, bill_ledger,
    post::{LockScope, hold_draft_entries},
};

fn decode(err: impl std::fmt::Display) -> Error {
    Error::db(format!("Reading the vendor bill journal preview: {err}"))
}

async fn names(
    tx: &mut Transaction,
    env: &Env,
    model: &str,
    ids: BTreeSet<i64>,
) -> Result<BTreeMap<i64, String>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let records = env.records(model)?.browse(ids)?;
    records.check_access(tx, Operation::Read).await?;
    records
        .ids()
        .into_iter()
        .zip(records.cells(tx, "display_name").await?)
        .map(|(id, cell)| {
            if let Cell::Str(value) = cell {
                Ok((id, value.to_string()))
            } else {
                Err(Error::invariant(format!(
                    "Missing display name on {model}."
                )))
            }
        })
        .collect()
}

async fn project(tx: &mut Transaction, bill: &Records, id: i64) -> Result<Value> {
    let env = bill.env();
    hold_draft_entries(
        tx,
        env,
        &[id],
        Operation::Write,
        "preview the journal of",
        LockScope::Unprotected,
    )
    .await?;
    let eligible = tx
        .query(
            "SELECT h.name, COALESCE(NULLIF(m.ref,''),NULLIF(m.name,'/'),'')
             FROM account_move m JOIN res_company c ON c.id=m.company_id
             JOIN res_currency h ON h.id=c.currency_id
             WHERE m.id=$1 AND m.state='draft' AND m.move_type IN ('in_invoice','in_refund','in_receipt')
             AND c.native_bill_dimensions",
            &[&id],
        )
        .await?;
    let header = eligible.first().ok_or_else(|| {
        Error::user("Select a draft vendor bill in a company using ledger dimensions.")
    })?;
    let home_currency: String = header.try_get(0).map_err(decode)?;
    let reference: String = header.try_get(1).map_err(decode)?;
    crate::invoice::sync_lines(tx, env, &[id]).await?;
    tx.flush().await?;
    let controlling =
        erp_addon_base::feature_gate::group_enabled(tx, crate::COST_CENTER_GROUP).await?;
    if controlling {
        crate::controlling::apply_default_cost_centers(tx, &[id]).await?;
    }
    let date = crate::moves::post::preview_date(tx, env, id).await?;
    bill_ledger::validate_inputs(tx, env, &[id], &[date]).await?;
    let allocations: BTreeMap<_, _> = bill_ledger::prepare(tx, &[id])
        .await?
        .into_iter()
        .map(|a| (a.source, a.legs))
        .collect();
    if controlling {
        let projected_sources: Vec<_> = allocations.keys().copied().collect();
        crate::controlling::validate_unsplit_move_cost_centers(
            tx,
            env,
            &[(id, date)],
            &projected_sources,
        )
        .await?;
    }
    let dimension_ids = allocations
        .values()
        .flatten()
        .flat_map(|l| l.accounts.iter().copied())
        .collect();
    let dimensions = names(tx, env, "account.analytic.account", dimension_ids).await?;
    let items = tx
        .query(
            "SELECT l.id,l.account_id,c.name,h.name,COALESCE(l.amount_currency,0),
               COALESCE(l.balance,0),COALESCE(l.is_storno,false),l.display_type
        FROM account_move_line l JOIN res_company co ON co.id=l.company_id
        JOIN res_currency h ON h.id=co.currency_id LEFT JOIN res_currency c ON c.id=l.currency_id
        WHERE l.move_id=$1 AND l.account_id IS NOT NULL ORDER BY l.sequence,l.id",
            &[&id],
        )
        .await?;
    let mut accounts = BTreeSet::new();
    let mut lines = Vec::new();
    for item in &items {
        accounts.insert(item.try_get::<_, i64>(1).map_err(decode)?);
        lines.push(item.try_get::<_, i64>(0).map_err(decode)?);
    }
    env.records("account.move.line")?
        .browse(lines)?
        .check_access(tx, Operation::Read)
        .await?;
    let accounts = names(tx, env, "account.account", accounts).await?;
    let mut rows = Vec::new();
    let (mut total_debit, mut total_credit) = (Decimal::ZERO, Decimal::ZERO);
    for item in items {
        let source: i64 = item.try_get(0).map_err(decode)?;
        let account = accounts
            .get(&item.try_get(1).map_err(decode)?)
            .ok_or_else(|| Error::invariant("Missing preview account."))?;
        let currency: Option<String> = item.try_get(2).map_err(decode)?;
        let home: String = item.try_get(3).map_err(decode)?;
        let storno: bool = item.try_get(6).map_err(decode)?;
        let kind: Option<String> = item.try_get(7).map_err(decode)?;
        let mut add = |dims: &[i64], amount: Decimal, balance: Decimal| -> Result<()> {
            let labels = dims
                .iter()
                .map(|id| {
                    dimensions
                        .get(id)
                        .map(String::as_str)
                        .ok_or_else(|| Error::invariant("Missing preview dimension."))
                })
                .collect::<Result<Vec<_>>>()?;
            let (debit, credit) = if storno {
                (balance.min(Decimal::ZERO), -balance.max(Decimal::ZERO))
            } else {
                (balance.max(Decimal::ZERO), -balance.min(Decimal::ZERO))
            };
            total_debit = total_debit.checked_add(debit).ok_or_else(|| {
                Error::validation("Journal debit total exceeds supported precision.")
            })?;
            total_credit = total_credit.checked_add(credit).ok_or_else(|| {
                Error::validation("Journal credit total exceeds supported precision.")
            })?;
            rows.push(json!({"kind":kind,"account":account,"dimensions":labels.join(" / "), "amount_currency":amount.to_string(),
                "currency":currency.as_deref().unwrap_or(&home),"debit":debit.to_string(),"credit":credit.to_string(),"company_currency":home}));
            Ok(())
        };
        if let Some(legs) = allocations.get(&source) {
            for leg in legs {
                add(&leg.accounts, leg.amount_currency, leg.balance)?;
            }
        } else {
            add(
                &[],
                item.try_get(4).map_err(decode)?,
                item.try_get(5).map_err(decode)?,
            )?;
        }
    }
    let difference = total_debit
        .checked_sub(total_credit)
        .ok_or_else(|| Error::validation("Journal difference exceeds supported precision."))?;
    Ok(Value::Json(Arc::new(json!({
        "rows": rows, "reference": reference, "accounting_date": date.to_string(),
        "company_currency": home_currency, "total_debit": total_debit.to_string(),
        "total_credit": total_credit.to_string(), "difference": difference.to_string()
    }))))
}

#[methods(AccountMove, addon = "account")]
impl AccountMove {
    #[method]
    #[rpc(effect=read)]
    async fn action_preview_bill_dimensions(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let bill = this.as_records();
        bill.check_access(tx, Operation::Read).await?;
        let id = bill.ensure_one()?.int()?;
        Ok(Value::Json(Arc::new(
            json!({"type":"ir.actions.client","tag":"account.bill_journal_preview","params":{"move_id":id}}),
        )))
    }

    // Sync may regenerate tax/term rows and default allocations. Use a writer snapshot then
    // roll it back, including ORM caches and queued hooks. Never call posting/numbering here.
    #[method]
    #[rpc(effect=write)]
    async fn preview_bill_journal(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let bill = this.as_records();
        let id = bill.ensure_one()?.int()?;
        let mut preview = None;
        let outcome: SavepointOutcome<()> = tx
            .savepoint_outcome(async |tx| {
                preview = Some(project(tx, bill, id).await?);
                Err(Error::invariant("Discard journal preview work."))
            })
            .await;
        match (outcome, preview) {
            (SavepointOutcome::RolledBack(_), Some(value)) => Ok(value),
            (other, _) => {
                other.into_result()?;
                Err(Error::invariant("Journal preview was not rolled back."))
            }
        }
    }
}
