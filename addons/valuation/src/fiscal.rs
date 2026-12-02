// SPDX-License-Identifier: MIT OR Apache-2.0
//! Keep inventory journals and periodic averages out of a closed fiscal period.
use erp_sdk::prelude::*;

erp_sdk::model_ref!(FiscalPeriod = "account.fiscal.period");
#[extend(FiscalPeriod, addon = "valuation")]
struct InventoryClose {}
#[methods(FiscalPeriod, addon = "valuation")]
impl InventoryClose {
    #[method(override)]
    async fn _check_subledger_close(
        this: &RecordSet<FiscalPeriod>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<()> {
        let periods = this.as_records();
        let (): () = sup.call(tx, periods, ()).await?;
        // Fiscal owns the period locks. Fencing the purchase/warehouse source writers
        // prevents an older repeatable-read snapshot from missing an uncommitted journal.
        for r in tx.query("SELECT DISTINCT company_id FROM account_fiscal_period WHERE id=ANY($1) ORDER BY company_id",&[&periods.ids()]).await? {
            crate::profile::lock_policy_epoch(tx,r.try_get(0).map_err(db)?,true).await?;
        }
        let blocked = tx
            .query(include_str!("fiscal_close.sql"), &[&periods.ids()])
            .await?;
        if let Some(row) = blocked.first() {
            let name: &str = row.try_get(0).map_err(db)?;
            let reason: &str = row.try_get(1).map_err(db)?;
            return Err(Error::validation(format!(
                "Before closing {name}: {reason}."
            )));
        }
        Ok(())
    }
}
fn db(err: impl std::fmt::Display) -> Error {
    Error::db(format!("Checking inventory before fiscal close: {err}"))
}
