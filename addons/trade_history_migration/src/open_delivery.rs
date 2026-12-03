// SPDX-License-Identifier: MIT OR Apache-2.0
//! Bind an independently staged original reservation. No stock workflow is executed.
use super::originals::{OriginalIds, alias, exact_ids};
use super::*;
use std::collections::BTreeSet;

struct OriginalLines {
    sales: Vec<i64>,
    moves: Vec<i64>,
    reserved: Vec<String>,
    picking: i64,
}

async fn resolve(tx: &mut Transaction, data: &ValueMap) -> Result<OriginalLines> {
    let picking = alias(text(data, "transfer_external_id")?)?;
    let Some(Value::Map(pairs)) = data.get("pairs") else {
        return Err(Error::validation(
            "Supply original sales-line, move and reserved quantity pairs.",
        ));
    };
    if pairs.is_empty() {
        return Err(Error::validation(
            "The original transfer must contain moves.",
        ));
    }
    let mut aliases = vec![picking.to_owned()];
    let mut raw = Vec::with_capacity(pairs.len());
    for (line, value) in pairs.iter() {
        let Value::Map(pair) = value else {
            return Err(Error::validation("Invalid original move mapping."));
        };
        let line = alias(line)?;
        let movement = alias(text(pair, "move_external_id")?)?;
        let quantity = Decimal::from_str(text(pair, "reserved_quantity")?)
            .ok()
            .filter(|q| *q > Decimal::ZERO)
            .ok_or_else(|| Error::validation("Supply a positive original reserved quantity."))?;
        aliases.extend([line.to_owned(), movement.to_owned()]);
        raw.push((line, movement, quantity.to_string()));
    }
    let ids = OriginalIds::load(tx, &aliases).await?;
    let mut mapped = OriginalLines {
        picking: ids.get("stock.picking", picking)?,
        sales: Vec::new(),
        moves: Vec::new(),
        reserved: Vec::new(),
    };
    for (line, movement, quantity) in raw {
        mapped.sales.push(ids.get("sale.order.line", line)?);
        mapped.moves.push(ids.get("stock.move", movement)?);
        mapped.reserved.push(quantity);
    }
    if mapped.sales.iter().collect::<BTreeSet<_>>().len() != pairs.len()
        || mapped.moves.iter().collect::<BTreeSet<_>>().len() != pairs.len()
    {
        return Err(Error::validation(
            "Each original order line must match one distinct transfer move.",
        ));
    }
    Ok(mapped)
}

pub(super) async fn restore(
    tx: &mut Transaction,
    receipts: &Records,
    data: &ValueMap,
) -> Result<i64> {
    let digest = text(data, "delivery_digest")?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::validation(
            "Provide the original transfer evidence SHA-256.",
        ));
    }
    let (order, receipt) = super::verified_sale::lock(tx, receipts, data).await?;
    if order.spec().field("direct_delivery_id").is_none()
        || receipt.cell(tx, "invoice_id").await? == Cell::Null
    {
        return Err(Error::validation(
            "The original transfer requires Sales Inventory and its verified billed sales receipt.",
        ));
    }
    let originals = resolve(tx, data).await?;
    let company = integer(data, "company_id")?;
    let order_id = order.ensure_one()?.int()?;
    let caller = order.env();
    let picking = caller
        .records("stock.picking")?
        .browse([originals.picking])?;
    let lines = order.related(tx, "order_line").await?;
    let moves = picking.related(tx, "move_ids").await?;
    let details = picking.related(tx, "move_line_ids").await?;
    for records in [&picking, &lines, &moves, &details] {
        records.check_access(tx, Operation::Write).await?;
        records.lock_for_update(tx, false).await?;
    }
    exact_ids(&lines, originals.sales.iter().copied())?;
    exact_ids(&moves, originals.moves.iter().copied())?;
    if details.len() != moves.len()
        || picking.cell(tx, "name").await? != Cell::Str(text(data, "transfer_number")?.into())
        || picking.cell(tx, "scheduled_date").await?
            != Cell::DateTime(timestamp(data, "scheduled_date")?)
    {
        return Err(Error::validation(
            "The original transfer number, schedule or open detail count differs.",
        ));
    }
    tx.flush().await?;
    let rows = tx
        .query(
            include_str!("open_delivery.sql"),
            &[
                &order_id,
                &originals.picking,
                &company,
                &originals.sales,
                &originals.moves,
                &originals.reserved,
            ],
        )
        .await?;
    let witnessed: BTreeSet<i64> = rows.iter().map(|row| row.get(0)).collect();
    if rows.len() != originals.sales.len() || witnessed != originals.sales.iter().copied().collect()
    {
        return Err(Error::validation(
            "The original warehouse, open move, destination, product, unit or reserved quantity does not match.",
        ));
    }
    let stored = receipt.cell(tx, "delivery_digest").await?;
    let header=tx.query("SELECT order_id::bigint,picking_id::bigint FROM sale_stock_delivery_link WHERE order_id=$1 OR picking_id=$2",&[&order_id,&originals.picking]).await?;
    let stored_lines=tx.query("SELECT sale_line_id::bigint,move_id::bigint,bundle_slot FROM sale_stock_delivery_move_link WHERE sale_line_id=ANY($1) OR move_id=ANY($2)",&[&originals.sales,&originals.moves]).await?;
    if stored != Cell::Null {
        let expected: BTreeSet<_> = originals
            .sales
            .iter()
            .copied()
            .zip(originals.moves.iter().copied())
            .map(|(l, m)| (l, m, None))
            .collect();
        let found: BTreeSet<(_, _, Option<i64>)> = stored_lines
            .iter()
            .map(|r| (r.get::<_, i64>(0), r.get::<_, i64>(1), r.get(2)))
            .collect();
        if stored != Cell::Str(digest.into())
            || header.len() != 1
            || (header[0].get::<_, i64>(0), header[0].get::<_, i64>(1))
                != (order_id, originals.picking)
            || expected != found
        {
            return Err(Error::validation(
                "The verified transfer or its original sales line links have changed.",
            ));
        }
        return receipt.ensure_one()?.int();
    }
    if !header.is_empty() || !stored_lines.is_empty() {
        return Err(Error::validation(
            "The original transfer or order line is already assigned to another delivery.",
        ));
    }
    let internal = caller.sudo(true);
    internal
        .records("sale.stock.delivery.link")?
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("company_id", Cell::Id(company))
                    .set_cell("order_id", Cell::Id(order_id))
                    .set_cell("picking_id", Cell::Id(originals.picking)),
            ],
        )
        .await?;
    let values = originals
        .sales
        .into_iter()
        .zip(originals.moves)
        .map(|(line, movement)| {
            RawVals::new()
                .set_cell("company_id", Cell::Id(company))
                .set_cell("sale_line_id", Cell::Id(line))
                .set_cell("move_id", Cell::Id(movement))
        })
        .collect();
    internal
        .records("sale.stock.delivery.move.link")?
        .create(tx, values)
        .await?;
    tx.invalidate_records(&picking, Some(&["sale_order_id", "sale_order_count"]))
        .await?;
    tx.invalidate_records(&order, Some(&["direct_delivery_id", "delivery_count"]))
        .await?;
    receipt
        .sudo(true)
        .write_base(
            tx,
            RawVals::new().set_cell("delivery_digest", Cell::Str(digest.into())),
        )
        .await?;
    receipt.ensure_one()?.int()
}
