// SPDX-License-Identifier: MIT OR Apache-2.0
//! Adopt an imported, already posted bank entry without creating or reconciling any journal item.

use super::{AccountBankStatementLine, db, refresh_statement_totals};
use erp_sdk::Operation;
use erp_sdk::prelude::*;
use std::collections::BTreeSet;

#[methods(AccountBankStatementLine, addon = "account")]
impl AccountBankStatementLine {
    /// Attaches imported statement lines to existing journal entries by their stable external IDs.
    /// Payment settlement and posting the completed statement are separate workflows.
    #[method]
    #[rpc(effect = write)]
    pub async fn action_adopt_posted_moves(
        this: &RecordSet<AccountBankStatementLine>,
        tx: &mut Transaction,
        line_refs: Vec<String>,
        move_refs: Vec<String>,
    ) -> Result<()> {
        let env = this.env();
        if !env.su() && !tx.has_group(env, "account.group_account_manager").await? {
            return Err(Error::access(
                "Only Accounting Managers can adopt historical bank entries.",
            ));
        }
        let lines = this.as_records();
        lines.check_access(tx, Operation::Write).await?;
        let count = lines.ids().len();
        if count == 0 || count > 200 || line_refs.len() != count || move_refs.len() != count {
            return Err(Error::validation(
                "Supply one pair of external IDs per statement line, up to 200.",
            ));
        }
        for refs in [&line_refs, &move_refs] {
            if refs.iter().collect::<BTreeSet<_>>().len() != count
                || refs.iter().any(|r| {
                    !r.split_once('.')
                        .is_some_and(|(m, n)| !m.is_empty() && !n.is_empty() && r.len() <= 512)
                })
            {
                return Err(Error::validation(
                    "Each adoption needs a distinct qualified external ID.",
                ));
            }
        }
        tx.flush().await?;
        tx.savepoint(async |tx| adopt_selected(tx, lines, &line_refs, &move_refs).await)
            .await
    }
}

async fn adopt_selected(
    tx: &mut Transaction,
    lines: &Records,
    line_refs: &[String],
    move_refs: &[String],
) -> Result<()> {
    let env = lines.env();
    let count = lines.ids().len();
    let identities = tx.query(
                "SELECT l.res_id::int8, m.res_id::int8 FROM unnest($1::text[], $2::text[]) WITH ORDINALITY e(l,m,ordinal) \
                 JOIN ir_model_data l ON l.module = split_part(e.l,'.',1) AND l.name = substr(e.l,strpos(e.l,'.')+1) AND l.model = 'account.bank.statement.line' \
                 JOIN ir_model_data m ON m.module = split_part(e.m,'.',1) AND m.name = substr(e.m,strpos(e.m,'.')+1) AND m.model = 'account.move' \
                 ORDER BY e.ordinal",
                &[&line_refs, &move_refs],
            ).await?;
    let pairs = identities
        .iter()
        .map(|r| {
            Ok((
                r.try_get::<_, i64>(0).map_err(db)?,
                r.try_get::<_, i64>(1).map_err(db)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let (lids, mids): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
    if lids.iter().copied().collect::<BTreeSet<_>>() != lines.ids().iter().copied().collect()
        || mids.iter().collect::<BTreeSet<_>>().len() != count
        || mids.len() != count
    {
        return Err(Error::validation(
            "External IDs must resolve to this exact selection and distinct existing entries.",
        ));
    }
    let moves = env.records("account.move")?.browse(mids.iter().copied())?;
    moves.check_access(tx, Operation::Read).await?;
    // All owners lock existing headers in stable order, including competing claims to the same move.
    tx.query(
        "SELECT id FROM account_move WHERE id=ANY($1) ORDER BY id FOR UPDATE",
        &[&mids],
    )
    .await?;
    tx.query(
        "SELECT id FROM account_bank_statement_line WHERE id=ANY($1) ORDER BY id FOR UPDATE",
        &[&lids],
    )
    .await?;
    let checked = tx.query(
                "SELECT l.id::int8, l.statement_id::int8, \
                    (l.move_id=m.id AND l.is_reconciled AND l.history_adoption->>'line_ref'=e.lr AND l.history_adoption->>'move_ref'=e.mr) IS TRUE AS replay, \
                    (l.move_id IS NULL AND NOT COALESCE(l.is_reconciled,false) AND l.history_adoption IS NULL \
                     AND COALESCE(s.state,'open')='open' AND l.matched_move_id IS NULL AND l.counterpart_account_id IS NULL \
                     AND m.state='posted' AND m.move_type='entry' AND m.origin_payment_id IS NULL \
                     AND m.company_id=l.company_id AND m.journal_id=l.journal_id AND m.date=l.date \
                     AND m.currency_id=l.currency_id AND m.partner_id IS NOT DISTINCT FROM l.partner_id \
                     AND j.type IN ('bank','cash','credit') AND j.default_account_id IS NOT NULL AND l.amount<>0 \
                     AND x.total=0 AND x.liquid_count=1 AND x.liquid_currency=l.currency_id AND x.liquid_amount=l.amount \
                     AND (l.currency_id<>c.currency_id OR x.liquid_balance=l.amount) \
                     AND NOT EXISTS(SELECT 1 FROM account_bank_statement_line other WHERE other.move_id=m.id)) IS TRUE AS fits \
                 FROM unnest($1::int8[],$2::int8[],$3::text[],$4::text[]) e(lid,mid,lr,mr) \
                 JOIN account_bank_statement_line l ON l.id=e.lid JOIN account_move m ON m.id=e.mid \
                 JOIN account_journal j ON j.id=l.journal_id JOIN res_company c ON c.id=l.company_id \
                 LEFT JOIN account_bank_statement s ON s.id=l.statement_id \
                 CROSS JOIN LATERAL (SELECT sum(t.balance) AS total, count(*) FILTER(WHERE t.account_id=j.default_account_id) AS liquid_count, \
                      max(t.currency_id) FILTER(WHERE t.account_id=j.default_account_id) AS liquid_currency, \
                      sum(t.amount_currency) FILTER(WHERE t.account_id=j.default_account_id) AS liquid_amount, \
                      sum(t.balance) FILTER(WHERE t.account_id=j.default_account_id) AS liquid_balance \
                      FROM account_move_line t WHERE t.move_id=m.id) x",
                &[&lids,&mids,&line_refs,&move_refs],
            ).await?;
    if checked.len() != count {
        return Err(Error::missing(
            "An adoption record or its journal disappeared.",
        ));
    }
    let mut changed = Vec::new();
    let mut statements = BTreeSet::new();
    for r in checked {
        if r.try_get::<_, bool>(2).map_err(db)? {
            continue;
        }
        if !r.try_get::<_, bool>(3).map_err(db)? {
            return Err(Error::validation(
                "Historical bank entry ownership, journal, date, partner, currency, or signed liquidity amount does not match.",
            ));
        }
        changed.push(r.try_get::<_, i64>(0).map_err(db)?);
        if let Some(sid) = r.try_get::<_, Option<i64>>(1).map_err(db)? {
            statements.insert(sid);
        }
    }
    if changed.is_empty() {
        return Ok(());
    }
    // Statement balance refreshes must also serialize when different batches share a parent.
    let statements: Vec<_> = statements.into_iter().collect();
    tx.query(
        "SELECT id FROM account_bank_statement WHERE id=ANY($1) ORDER BY id FOR UPDATE",
        &[&statements],
    )
    .await?;
    tx.execute(
                "UPDATE account_bank_statement_line l SET move_id=e.mid, is_reconciled=true, write_uid=$6, write_date=now() AT TIME ZONE 'UTC', \
                 history_adoption=jsonb_build_object('line_ref',e.lr,'move_ref',e.mr,'user_id',$6::int8,'adopted_at',now()) \
                 FROM unnest($1::int8[],$2::int8[],$3::text[],$4::text[]) e(lid,mid,lr,mr) WHERE l.id=e.lid AND l.id=ANY($5)",
                &[&lids,&mids,&line_refs,&move_refs,&changed,&env.uid()],
            ).await?;
    tx.invalidate_records(
        lines,
        Some(&[
            "move_id",
            "is_reconciled",
            "history_adoption",
            "write_uid",
            "write_date",
        ]),
    )
    .await?;
    for sid in &statements {
        refresh_statement_totals(tx, *sid).await?;
    }
    let parents = env.records("account.bank.statement")?.browse(statements)?;
    tx.invalidate_records(
        &parents,
        Some(&["is_complete", "balance_end", "unreconciled_count"]),
    )
    .await
}
