// SPDX-License-Identifier: MIT OR Apache-2.0
//! Imported decisions remain separately auditable. A daily debit enters the live balance
//! only in the same transaction as its verified grant adoption and as-of reconciliation.
mod models;
mod restore;
use erp_sdk::{Operation, prelude::*};
use models::*;

#[derive(Default)]
struct Importing(bool);

async fn authorized(tx: &mut Transaction, env: &Env) -> Result<()> {
    if env.su() || tx.has_group(env, "hr.group_hr_manager").await? {
        Ok(())
    } else {
        Err(Error::access(
            "Only an HR manager may restore original leave entitlements.",
        ))
    }
}

async fn run<T>(
    tx: &mut Transaction,
    work: impl AsyncFnOnce(&mut Transaction) -> Result<T>,
) -> Result<T> {
    let previous = std::mem::replace(&mut tx.extension::<Importing>().0, true);
    let result = tx.savepoint(work).await;
    tx.extension::<Importing>().0 = previous;
    result
}

macro_rules! frozen {
    ($model:ident) => {
        #[methods($model, addon = "hr_leave")]
        impl $model {
            #[method(override)]
            async fn create(
                this: &RecordSet<$model>,
                tx: &mut Transaction,
                rows: Vec<RawVals>,
                sup: Super,
            ) -> Result<Records> {
                if !this.env().su() || !tx.extension::<Importing>().0 {
                    return Err(Error::access(
                        "Use the historical leave import to create original receipts.",
                    ));
                }
                sup.call(tx, this.as_records(), (rows,)).await
            }
            #[method(override)]
            async fn write(
                this: &RecordSet<$model>,
                tx: &mut Transaction,
                vals: RawVals,
                sup: Super,
            ) -> Result<()> {
                if !this.env().su() || !tx.extension::<Importing>().0 {
                    return Err(Error::validation(
                        "Historical leave receipts are immutable.",
                    ));
                }
                sup.call(tx, this.as_records(), (vals,)).await
            }
            #[method(override)]
            async fn unlink(
                _this: &RecordSet<$model>,
                _tx: &mut Transaction,
                _sup: Super,
            ) -> Result<()> {
                Err(Error::validation(
                    "Historical leave receipts are immutable.",
                ))
            }
        }
    };
}
frozen!(History);
frozen!(Decision);
frozen!(Debit);
frozen!(Activation);
frozen!(Grant);

#[methods(History, addon = "hr_leave")]
impl History {
    #[method]
    #[rpc(effect=write,model)]
    async fn restore_original(
        this: &RecordSet<History>,
        tx: &mut Transaction,
        evidence: String,
    ) -> Result<i64> {
        authorized(tx, this.env()).await?;
        run(tx, async |tx| {
            restore::request(tx, this.env(), evidence).await
        })
        .await
    }

    #[method]
    #[rpc(effect=write,model)]
    async fn restore_originals(
        this: &RecordSet<History>,
        tx: &mut Transaction,
        receipts: Vec<String>,
    ) -> Result<Vec<i64>> {
        authorized(tx, this.env()).await?;
        run(tx, async |tx| {
            let mut out = Vec::with_capacity(receipts.len());
            for receipt in receipts {
                out.push(restore::request(tx, this.env(), receipt).await?);
            }
            Ok(out)
        })
        .await
    }
}
#[methods(Activation, addon = "hr_leave")]
impl Activation {
    #[method]
    #[rpc(effect=write,model)]
    async fn reconcile_original(
        this: &RecordSet<Activation>,
        tx: &mut Transaction,
        evidence: String,
    ) -> Result<i64> {
        authorized(tx, this.env()).await?;
        run(tx, async |tx| {
            restore::activate(tx, this.env(), evidence).await
        })
        .await
    }
    #[method]
    #[rpc(effect=read,model)]
    async fn balance_at(
        this: &RecordSet<Activation>,
        tx: &mut Transaction,
        company_id: i64,
        employee_id: i64,
        type_id: i64,
        as_of: String,
    ) -> Result<i64> {
        let env = this.env();
        env.records("hr.leave.history.activation")?
            .check_access(tx, Operation::Read)
            .await?;
        restore::scope(tx, env, company_id, employee_id, type_id).await?;
        crate::entitlement::projected(
            tx,
            employee_id,
            company_id,
            type_id,
            crate::schedule::parse_date(&as_of)?,
            &[],
        )
        .await
    }
}
