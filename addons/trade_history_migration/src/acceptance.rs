// SPDX-License-Identifier: MIT OR Apache-2.0
//! Import a witnessed historical acceptance into an already restored sales order.
use super::*;

pub(super) async fn restore(
    tx: &mut Transaction,
    receipts: &Records,
    data: &ValueMap,
) -> Result<i64> {
    let company = integer(data, "company_id")?;
    let env = receipts.env();
    if env.company_id()? != Some(company) {
        return Err(Error::access(
            "Select the accepted sale's original company.",
        ));
    }
    let id = integer(data, "order_id")?;
    let receipt_id = integer(data, "receipt_id")?;
    let name = text(data, "external_id")?;
    let source_digest = text(data, "source_digest")?;
    let digest = text(data, "acceptance_digest")?;
    let signer = text(data, "signed_by")?;
    let signed_on = timestamp(data, "signed_on")?;
    if signer.trim().is_empty()
        || digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Error::validation(
            "Provide the original signer and an acceptance evidence SHA-256.",
        ));
    }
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
            "The accepted sale differs from its original order receipt.",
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
            "The accepted order's external ID is no longer bound to this sale.",
        ));
    }
    let by = Cell::Str(signer.into());
    let at = Cell::DateTime(signed_on);
    let old_by = order.cell(tx, "signed_by").await?;
    let old_at = order.cell(tx, "signed_on").await?;
    let recorded = receipt.cell(tx, "acceptance_digest").await?;
    if recorded != Cell::Null {
        if recorded == Cell::Str(digest.into()) && old_by == by && old_at == at {
            return Ok(receipt_id);
        }
        return Err(Error::validation(
            "The restored acceptance or its evidence has changed.",
        ));
    }
    if old_by != Cell::Null || old_at != Cell::Null {
        return Err(Error::validation(
            "This sale already has independently recorded acceptance.",
        ));
    }
    order
        .write_base(
            tx,
            RawVals::new()
                .set_cell("signed_by", by)
                .set_cell("signed_on", at),
        )
        .await?;
    receipt
        .sudo(true)
        .write_base(
            tx,
            RawVals::new().set_cell("acceptance_digest", Cell::Str(digest.into())),
        )
        .await?;
    Ok(receipt_id)
}
