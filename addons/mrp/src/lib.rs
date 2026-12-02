// SPDX-License-Identifier: MIT OR Apache-2.0
//! Production definitions and orders. Stock movements, operation confirmations and order
//! corrections share the order lock and execute in the caller's transaction.
use erp_sdk::Operation;
use erp_sdk::prelude::*;

erp_sdk::addon!(
    name = "mrp",
    exact_only = true,
    depends = ["base", "web", "stock", "web_gantt"]
);
mod models;
pub use models::*;
mod engineering;
mod execution;
mod orders;
mod shop;

fn db(err: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::db("Cannot read manufacturing records.").with_source(err)
}
fn invalid(msg: &str) -> Error {
    Error::validation(msg.to_owned())
}
fn need_id(row: &RawVals, field: &str) -> Result<i64> {
    match row.get(field) {
        Some(Cell::Id(id)) if *id > 0 => Ok(*id),
        Some(Cell::Int(id)) if *id > 0 => Ok(i64::from(*id)),
        _ => Err(invalid(&format!("Select a value for {field}."))),
    }
}
async fn require_group(tx: &mut Transaction, env: &Env, group: &str) -> Result<()> {
    if !tx.has_group(env, group).await? {
        return Err(invalid(
            "Your manufacturing role cannot perform this operation.",
        ));
    }
    Ok(())
}
async fn lock_order(rec: &Records, tx: &mut Transaction) -> Result<String> {
    rec.check_access(tx, Operation::Read).await?;
    tx.flush().await?;
    let rows = tx
        .query(
            "SELECT state FROM mrp_production WHERE id=$1 FOR UPDATE",
            &[&rec.int()?],
        )
        .await?;
    rows.first()
        .ok_or_else(|| Error::missing("Manufacturing order no longer exists."))?
        .try_get(0)
        .map_err(db)
}
async fn xml_id(env: &Env, tx: &mut Transaction, external: &str) -> Result<i64> {
    let key = erp_sdk::script::XmlId::parse(external).map_err(db)?;
    erp_sdk::script::env_ref(tx, env, &key, true)
        .await?
        .ok_or_else(|| Error::missing(format!("Missing {external}.")))?
        .int()
}
