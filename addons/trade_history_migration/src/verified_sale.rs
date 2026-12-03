// SPDX-License-Identifier: MIT OR Apache-2.0
//! Match and lock an existing commercial receipt before adding independent historical facts.
use super::*;

pub(super) async fn lock(
    tx: &mut Transaction,
    receipts: &Records,
    data: &ValueMap,
) -> Result<(Records, Records)> {
    let company = integer(data, "company_id")?;
    let env = receipts.env();
    if env.company_id()? != Some(company) {
        return Err(Error::access(
            "Select the historical sale's original company.",
        ));
    }
    let id = integer(data, "order_id")?;
    let receipt_id = integer(data, "receipt_id")?;
    let name = text(data, "external_id")?;
    let source_digest = text(data, "source_digest")?;
    let order = env.records("sale.order")?.browse([id])?;
    order.check_access(tx, Operation::Write).await?;
    order.lock_for_update(tx, false).await?;
    let receipt = receipts.browse([receipt_id])?;
    receipt.check_access(tx, Operation::Read).await?;
    receipt.lock_for_update(tx, false).await?;
    let source_state = receipt.cell(tx, "source_state").await?;
    if !matches!(&source_state, Cell::Str(s) if matches!(s.as_ref(), "sale" | "done"))
        || order.cell(tx, "locked").await? != Cell::Bool(source_state == Cell::Str("done".into()))
        || receipt.cell(tx, "company_id").await? != Cell::Id(company)
        || receipt.cell(tx, "order_model").await? != Cell::Str("sale.order".into())
        || receipt.cell(tx, "order_record_id").await? != Cell::Id(id)
        || receipt.cell(tx, "name").await? != Cell::Str(name.into())
        || receipt.cell(tx, "source_digest").await? != Cell::Str(source_digest.into())
        || order.cell(tx, "company_id").await? != Cell::Id(company)
        || order.cell(tx, "name").await? != Cell::Str(text(data, "number")?.into())
        || order.cell(tx, "state").await? != Cell::Str("sale".into())
    {
        return Err(Error::validation(
            "The historical sale differs from its original order receipt.",
        ));
    }
    let (module, alias) = name
        .split_once('.')
        .ok_or_else(|| Error::validation("Missing order external ID."))?;
    let binding = tx.query(
        "SELECT 1 FROM ir_model_data WHERE module=$1 AND name=$2 AND model='sale.order' AND res_id=$3",
        &[&module, &alias, &id],
    ).await?;
    if binding.is_empty() {
        return Err(Error::validation(
            "The historical order's external ID is no longer bound to this sale.",
        ));
    }
    Ok((order, receipt))
}
