// SPDX-License-Identifier: MIT OR Apache-2.0
//! Read the already posted lines and their allocations once per source document.
use super::restore::{invalid, list, number};
use erp_sdk::Operation;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Line {
    pub movement: i64,
    pub balance: Decimal,
    pub account: i64,
    pub payable: bool,
}
pub(super) struct Partial {
    pub credit: i64,
    pub debit: i64,
    pub amount: Decimal,
    pub date: String,
}
pub(super) struct Ledger {
    pub lines: BTreeMap<i64, Line>,
    pub partials: BTreeMap<i64, Partial>,
}
async fn readable(tx: &mut Transaction, env: &Env, model: &str, ids: &[i64]) -> Result<()> {
    if !ids.is_empty() {
        env.records(model)?
            .browse(ids.iter().copied())?
            .check_access(tx, Operation::Read)
            .await?;
    }
    Ok(())
}
impl Ledger {
    pub async fn read(tx: &mut Transaction, env: &Env, company: i64, doc: &Json) -> Result<Self> {
        let mut line_ids = BTreeSet::new();
        let mut partial_ids = BTreeSet::new();
        for item in list(doc, "items")? {
            for cost in list(item, "cost_line_ids")? {
                line_ids.insert(
                    cost.as_i64()
                        .filter(|id| *id > 0)
                        .ok_or_else(|| invalid("cost_line_ids"))?,
                );
            }
        }
        for allocation in list(doc, "settlements")? {
            line_ids.insert(number(allocation, "claim_line_id")?);
            line_ids.insert(number(allocation, "counterpart_line_id")?);
            partial_ids.insert(number(allocation, "partial_id")?);
        }
        let line_ids: Vec<_> = line_ids.into_iter().collect();
        let partial_ids: Vec<_> = partial_ids.into_iter().collect();
        readable(tx, env, "account.move.line", &line_ids).await?;
        readable(tx, env, "account.partial.reconcile", &partial_ids).await?;
        let mut lines = BTreeMap::new();
        let mut moves = BTreeSet::new();
        if !line_ids.is_empty() {
            for r in tx.query(
                "SELECT l.id::bigint,l.move_id::bigint,l.balance,l.account_id::bigint,a.account_type='liability_payable'
                 FROM account_move_line l JOIN account_account a ON a.id=l.account_id
                 JOIN account_move m ON m.id=l.move_id AND m.company_id=$2 AND m.state='posted'
                 WHERE l.id=ANY($1::bigint[]) AND l.company_id=$2",
                &[&line_ids,&company]).await? {
                let line=Line { movement:r.get(1), balance:r.get(2),account:r.get(3),payable:r.get(4) };
                moves.insert(line.movement);
                lines.insert(r.get(0),line);
            }
            if lines.len() != line_ids.len() {
                return Err(invalid(
                    "missing or unposted journal item in the original company",
                ));
            }
            readable(
                tx,
                env,
                "account.move",
                &moves.into_iter().collect::<Vec<_>>(),
            )
            .await?;
        }
        let mut partials = BTreeMap::new();
        if !partial_ids.is_empty() {
            for r in tx.query(
                "SELECT id::bigint,credit_move_id::bigint,debit_move_id::bigint,amount,to_char(max_date,'YYYY-MM-DD')
                 FROM account_partial_reconcile WHERE id=ANY($1::bigint[]) AND company_id=$2",
                &[&partial_ids,&company]).await?{
                partials.insert(r.get(0),Partial {credit:r.get(1),debit:r.get(2),amount:r.get(3),date:r.get(4)});
            }
            if partials.len() != partial_ids.len() {
                return Err(invalid("missing settlement in the original company"));
            }
        }
        Ok(Self { lines, partials })
    }
    pub fn line(&self, id: i64) -> Result<&Line> {
        self.lines
            .get(&id)
            .ok_or_else(|| invalid("original journal item"))
    }
}
