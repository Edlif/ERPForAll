// SPDX-License-Identifier: MIT OR Apache-2.0
//! Restore the owner of a previously posted payment entry without booking or settling it again.

use super::{AccountPayment, service};
use erp_sdk::{Operation, prelude::*};

pub(super) async fn protect_original_memo(tx: &mut Transaction, ids: &[i64]) -> Result<()> {
    if !tx.query(
        "SELECT 1 FROM account_payment WHERE id=ANY($1) AND history_adoption IS NOT NULL LIMIT 1", &[&ids],
    ).await?.is_empty() {
        return Err(Error::user("The memo of an adopted payment is part of its original entry."));
    }
    Ok(())
}

#[methods(AccountPayment, addon = "account")]
impl AccountPayment {
    /// Link selected imported drafts to their original posted entries. Numbers are the
    /// payment references issued by the source, independent of local journal numbering.
    #[method]
    #[rpc(effect = write)]
    pub async fn action_adopt_posted_moves(
        this: &RecordSet<AccountPayment>,
        tx: &mut Transaction,
        payment_refs: Vec<String>,
        move_refs: Vec<String>,
        original_numbers: Vec<String>,
        #[arg(default = Vec::<String>::new())] adjustment_refs: Vec<String>,
    ) -> Result<()> {
        let env = this.env();
        if !env.su() && !tx.has_group(env, "account.group_account_manager").await? {
            return Err(Error::access(
                "Only Accounting Managers can adopt historical payment entries.",
            ));
        }
        this.as_records().check_access(tx, Operation::Write).await?;
        if original_numbers.len() != this.ids().len()
            || original_numbers
                .iter()
                .any(|n| n.trim().is_empty() || n == "/" || n.len() > 512)
        {
            return Err(Error::validation(
                "Supply the original issued number for each payment.",
            ));
        }
        let adjustment_refs = if adjustment_refs.is_empty() {
            vec![String::new(); original_numbers.len()]
        } else {
            if adjustment_refs.len() != original_numbers.len()
                || adjustment_refs.iter().any(|alias| {
                    !alias.is_empty()
                        && !alias.split_once('.').is_some_and(|(module, name)| {
                            !module.is_empty() && !name.is_empty() && alias.len() <= 512
                        })
                })
            {
                return Err(Error::validation(
                    "Supply one qualified adjustment line ID or an empty string for each payment.",
                ));
            }
            adjustment_refs
        };
        tx.flush().await?;
        tx.savepoint(async |tx| {
            adopt_selected(
                tx,
                this.as_records(),
                &payment_refs,
                &move_refs,
                &original_numbers,
                &adjustment_refs,
            )
            .await
        })
        .await
    }
}

async fn adopt_selected(
    tx: &mut Transaction,
    payments: &Records,
    payment_refs: &[String],
    move_refs: &[String],
    original_numbers: &[String],
    adjustment_refs: &[String],
) -> Result<()> {
    let env = payments.env();
    let (ids, mids) = crate::history_entry::resolve_and_lock(
        tx,
        payments,
        "account.payment",
        payment_refs,
        move_refs,
    )
    .await?;
    let moves = env.records("account.move")?.browse(mids.iter().copied())?;
    moves.check_access(tx, Operation::Write).await?;
    tx.query(
        "SELECT id FROM account_payment WHERE id=ANY($1) ORDER BY id FOR UPDATE",
        &[&ids],
    )
    .await?;
    let rows = tx
        .query(
            include_str!("adoption_check.sql"),
            &[
                &ids,
                &mids,
                &payment_refs,
                &move_refs,
                &original_numbers,
                &adjustment_refs,
            ],
        )
        .await?;
    if rows.len() != ids.len() {
        return Err(Error::validation(
            "A payment, entry, legal entity or payment method is unavailable.",
        ));
    }

    let mut changed = Vec::new();
    let mut changed_moves = Vec::new();
    let mut clearing = Vec::new();
    let mut changed_adjustments = Vec::new();
    let mut adjustments = Vec::new();
    for row in rows {
        let adjustment = row
            .try_get::<_, Option<i64>>("adjustment_id")
            .map_err(service::db)?;
        adjustments.extend(adjustment);
        if row.try_get::<_, bool>("replay").map_err(service::db)? {
            continue;
        }
        if !row.try_get::<_, bool>("fits").map_err(service::db)? {
            return Err(Error::validation(
                "Payment adoption requires an unclaimed posted entry with the same company, journal, date, payment currency and partner, and its signed clearing and control items. A single income or expense adjustment requires its own verified original item ID. Other splits and transfers are unsupported.",
            ));
        }
        changed.push(row.try_get::<_, i64>("payment_id").map_err(service::db)?);
        changed_moves.push(row.try_get::<_, i64>("move_id").map_err(service::db)?);
        clearing.push(row.try_get::<_, i64>("clearing").map_err(service::db)?);
        changed_adjustments.push(adjustment);
    }
    env.records("account.move.line")?
        .browse(adjustments)?
        .check_access(tx, Operation::Read)
        .await?;
    if changed.is_empty() {
        return Ok(());
    }
    tx.execute("UPDATE account_move m SET origin_payment_id=e.pid FROM unnest($1::int8[],$2::int8[]) e(pid,mid) WHERE m.id=e.mid", &[&changed,&changed_moves]).await?;
    tx.execute(
        include_str!("adoption_claim.sql"),
        &[
            &ids,
            &mids,
            &payment_refs,
            &move_refs,
            &original_numbers,
            &env.uid(),
            &changed,
            &clearing,
            &adjustment_refs,
            &changed_adjustments,
        ],
    )
    .await?;
    tx.invalidate_records(&moves, Some(&["origin_payment_id"]))
        .await?;
    tx.invalidate_records(
        payments,
        Some(&[
            "name",
            "move_id",
            "state",
            "outstanding_account_id",
            "history_adoption",
            "original_payment_evidence",
            "write_uid",
            "write_date",
        ]),
    )
    .await?;
    service::refresh_adopted(tx, &changed_moves).await
}
