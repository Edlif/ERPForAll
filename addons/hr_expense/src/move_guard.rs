// SPDX-License-Identifier: MIT OR Apache-2.0
//! Keep the accounting entry and its authorized expense workflow in the same transaction.
use erp_sdk::{Operation, prelude::*};

erp_sdk::model_ref!(Move = "account.move");
#[extend(Move, addon = "hr_expense")]
pub struct ExpenseMove {}
#[derive(Default)]
pub(crate) struct Reversing(pub Option<i64>);

async fn guard(tx: &mut Transaction, ids: &[i64]) -> Result<()> {
    let rows = tx.query(
        "SELECT 1 FROM hr_expense WHERE move_id=ANY($1::bigint[]) OR reversal_id=ANY($1::bigint[])
         UNION ALL SELECT 1 FROM hr_expense_advance WHERE move_id=ANY($1::bigint[]) OR reversal_id=ANY($1::bigint[])
         UNION ALL SELECT 1 FROM hr_expense_settlement WHERE move_id=ANY($1::bigint[]) OR reversal_id=ANY($1::bigint[]) LIMIT 1",
        &[&ids],
    ).await?;
    if !rows.is_empty() {
        return Err(Error::user(
            "This journal belongs to Expenses. Correct the source transaction in the Expenses app.",
        ));
    }
    Ok(())
}

#[methods(Move, addon = "hr_expense")]
impl ExpenseMove {
    #[method(override)]
    async fn button_draft(this: &RecordSet<Move>, tx: &mut Transaction, sup: Super) -> Result<()> {
        let moves = this.as_records();
        moves.check_access(tx, Operation::Write).await?;
        guard(tx, &moves.ids()).await?;
        sup.call(tx, moves, ()).await
    }
    #[method(override)]
    async fn button_cancel(this: &RecordSet<Move>, tx: &mut Transaction, sup: Super) -> Result<()> {
        let moves = this.as_records();
        moves.check_access(tx, Operation::Write).await?;
        guard(tx, &moves.ids()).await?;
        sup.call(tx, moves, ()).await
    }
    #[method(override)]
    async fn _after_reverse_move(
        this: &RecordSet<Move>,
        tx: &mut Transaction,
        source_move_id: i64,
        line_pairs: Value,
        sup: Super,
    ) -> Result<()> {
        if tx.extension::<Reversing>().0 != Some(source_move_id) {
            guard(tx, &[source_move_id]).await?;
        }
        sup.call(tx, this.as_records(), (source_move_id, line_pairs))
            .await
    }
}

erp_sdk::model_ref!(MoveLine = "account.move.line");
#[extend(MoveLine, addon = "hr_expense")]
pub struct ExpenseMoveLine {}

/// The reconciliation service updates open items directly. Drop virtual values derived from those items.
async fn invalidate_balances(tx: &mut Transaction) -> Result<()> {
    tx.invalidate_model(
        "hr.expense.advance",
        Some(&["available_balance", "age_days"]),
    )
    .await?;
    tx.invalidate_model("hr.expense", Some(&["outstanding"]))
        .await
}
#[methods(MoveLine, addon = "hr_expense")]
impl ExpenseMoveLine {
    #[method(override)]
    async fn reconcile(this: &RecordSet<MoveLine>, tx: &mut Transaction, sup: Super) -> Result<()> {
        sup.call(tx, this.as_records(), ()).await?;
        invalidate_balances(tx).await
    }
    #[method(override)]
    async fn remove_move_reconcile(
        this: &RecordSet<MoveLine>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<()> {
        sup.call(tx, this.as_records(), ()).await?;
        invalidate_balances(tx).await
    }
}
