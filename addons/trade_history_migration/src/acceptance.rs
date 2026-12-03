// SPDX-License-Identifier: MIT OR Apache-2.0
//! Import a witnessed historical acceptance into an already restored sales order.
use super::*;

pub(super) async fn restore(
    tx: &mut Transaction,
    receipts: &Records,
    data: &ValueMap,
) -> Result<i64> {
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
    let (order, receipt) = super::verified_sale::lock(tx, receipts, data).await?;
    let receipt_id = receipt.ensure_one()?.int()?;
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
