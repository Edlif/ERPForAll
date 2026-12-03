// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use erp_sdk::Operation;
#[derive(Default)]
pub(super) struct Reversing(pub Option<i64>);

async fn protect(tx: &mut Transaction, ids: &[i64]) -> Result<()> {
    if !tx
        .query(
            "SELECT 1 FROM hr_payroll_posting WHERE move_id=ANY($1) OR reversal_id=ANY($1) LIMIT 1",
            &[&ids],
        )
        .await?
        .is_empty()
    {
        return Err(Error::user(
            "Reverse this journal entry from its payroll batch.",
        ));
    }
    Ok(())
}

#[methods(Move, addon = "hr_payroll_account")]
impl PayrollMove {
    #[method(override)]
    async fn button_draft(this: &RecordSet<Move>, tx: &mut Transaction, sup: Super) -> Result<()> {
        this.as_records().check_access(tx, Operation::Write).await?;
        protect(tx, &this.as_records().ids()).await?;
        sup.call(tx, this.as_records(), ()).await
    }
    #[method(override)]
    async fn button_cancel(this: &RecordSet<Move>, tx: &mut Transaction, sup: Super) -> Result<()> {
        this.as_records().check_access(tx, Operation::Write).await?;
        protect(tx, &this.as_records().ids()).await?;
        sup.call(tx, this.as_records(), ()).await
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
            protect(tx, &[source_move_id]).await?;
        }
        sup.call(tx, this.as_records(), (source_move_id, line_pairs))
            .await
    }
    #[method]
    #[rpc(effect=read)]
    async fn action_open_payroll_batch(
        this: &RecordSet<Move>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        posting::source_batch(this.as_records(), tx).await
    }
}
