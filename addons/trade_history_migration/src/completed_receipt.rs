// SPDX-License-Identifier: MIT OR Apache-2.0
//! Bind a declared original shipment and every original line before completing a staged receipt.
use super::originals::{OriginalIds, alias};
use super::*;

struct OriginalLine<'a> {
    movement: &'a str,
    detail: &'a str,
    product: i64,
    unit: i64,
    quantity: Decimal,
}

fn original_lines(data: &ValueMap) -> Result<Vec<OriginalLine<'_>>> {
    let Some(Value::Map(items)) = data.get("lines") else {
        return Err(Error::validation(
            "Supply all original movement and detail pairs.",
        ));
    };
    items
        .iter()
        .map(|(movement, value)| {
            let Value::Map(row) = value else {
                return Err(Error::validation(
                    "An original receipt detail must be an object.",
                ));
            };
            let quantity = Decimal::from_str(text(row, "quantity")?)
                .ok()
                .filter(|v| *v > Decimal::ZERO)
                .ok_or_else(|| {
                    Error::validation(
                        "An original receipt quantity must be a positive decimal string.",
                    )
                })?;
            Ok(OriginalLine {
                movement: alias(movement)?,
                detail: alias(text(row, "detail_external_id")?)?,
                product: integer(row, "product_id")?,
                unit: integer(row, "uom_id")?,
                quantity,
            })
        })
        .collect()
}

pub(super) async fn restore(
    tx: &mut Transaction,
    receipts: &Records,
    data: &ValueMap,
) -> Result<i64> {
    let env = receipts.env();
    let company = integer(data, "company_id")?;
    if env.company_id()? != Some(company) {
        return Err(Error::access("Select the historical receipt's company."));
    }
    let key = text(data, "external_id")?;
    let header = alias(key)?;
    let digest = text(data, "source_digest")?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::validation(
            "Supply the SHA-256 of the original receipt evidence.",
        ));
    }
    let at = timestamp(data, "completed_at")?;
    let schedule = DateTime::parse_odoo(text(data, "scheduled_date")?)
        .ok_or_else(|| Error::validation("Supply the original UTC scheduled date."))?;
    let originals = original_lines(data)?;
    let names = std::iter::once(header.to_owned())
        .chain(
            originals
                .iter()
                .flat_map(|line| [line.movement.to_owned(), line.detail.to_owned()]),
        )
        .collect::<Vec<_>>();
    let mapped = OriginalIds::load(tx, &names).await?;
    let picking_id = mapped.get("stock.picking", header)?;
    let picking = env.records("stock.picking")?.browse([picking_id])?;
    picking.check_access(tx, Operation::Write).await?;
    picking.lock_for_update(tx, false).await?;
    for (field, expected) in [
        ("company_id", Cell::Id(company)),
        ("name", Cell::Str(text(data, "number")?.into())),
        ("scheduled_date", Cell::DateTime(schedule)),
        ("location_id", Cell::Id(integer(data, "location_id")?)),
        (
            "location_dest_id",
            Cell::Id(integer(data, "location_dest_id")?),
        ),
        (
            "picking_type_id",
            Cell::Id(integer(data, "picking_type_id")?),
        ),
    ] {
        if picking.cell(tx, field).await? != expected {
            return Err(Error::validation(format!(
                "The staged receipt differs from the original {field}."
            )));
        }
    }
    let internal = receipts.sudo(true);
    let prior = internal
        .search(
            tx,
            &(Domain::field("company_id")?.eq(company)
                & Domain::field("order_model")?.eq("stock.picking")
                & Domain::field("name")?.eq(key)),
        )
        .await?;
    let replay = !prior.is_empty();
    if replay
        && (prior.cell(tx, "source_digest").await? != Cell::Str(digest.into())
            || prior.cell(tx, "order_record_id").await? != Cell::Id(picking_id))
    {
        return Err(Error::validation(
            "The original receipt is already bound to different evidence.",
        ));
    }
    let move_details = originals
        .iter()
        .map(|line| {
            Ok((
                mapped.get("stock.move", line.movement)?,
                mapped.get("stock.move.line", line.detail)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let product_units: Vec<_> = originals
        .iter()
        .map(|line| (line.product, line.unit))
        .collect();
    let quantities: Vec<_> = originals.iter().map(|v| v.quantity.to_string()).collect();
    for field in ["move_ids", "move_line_ids"] {
        picking
            .related(tx, field)
            .await?
            .check_access(tx, Operation::Write)
            .await?;
    }
    picking
        .sudo(true)
        .call::<_, ()>(
            tx,
            "_complete_original_receipt",
            (move_details, product_units, quantities, at, replay),
        )
        .await?;
    if replay {
        return prior.ensure_one()?.int();
    }
    internal
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("company_id", Cell::Id(company))
                    .set_cell("name", Cell::Str(key.into()))
                    .set_cell("source_digest", Cell::Str(digest.into()))
                    .set_cell("order_model", Cell::Str("stock.picking".into()))
                    .set_cell("order_record_id", Cell::Id(picking_id))
                    .set_cell("source_state", Cell::Str("done".into())),
            ],
        )
        .await?
        .ensure_one()?
        .int()
}
