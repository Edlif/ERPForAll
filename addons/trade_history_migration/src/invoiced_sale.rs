// SPDX-License-Identifier: MIT OR Apache-2.0
//! Fully billed orders with open physical fulfillment keep their source invoice and its items.

use super::{integer, text};
use erp_sdk::prelude::*;
use erp_sdk::{Operation, Value, ValueMap};
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

fn decimal(data: &ValueMap, field: &str) -> Result<Decimal> {
    Decimal::from_str(text(data, field)?)
        .map_err(|_| Error::validation(format!("Expected an exact decimal for {field}.")))
}

fn alias(value: &str) -> Result<&str> {
    value
        .strip_prefix("__import__.")
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 240
                && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .ok_or_else(|| {
            Error::validation(
                "Every staged sale and invoice item requires its own import identity.",
            )
        })
}

struct Pair {
    line: i64,
    item: i64,
    qty: Decimal,
}

struct Bindings {
    invoice: i64,
    pairs: Vec<Pair>,
}

/// Resolve all model-qualified identities together, using one lookup for the entire order.
async fn bindings(tx: &mut Transaction, data: &ValueMap) -> Result<Bindings> {
    let Some(Value::Map(pairs)) = data.get("pairs") else {
        return Err(Error::validation(
            "Provide the complete mapping from original sales lines to invoice items.",
        ));
    };
    if pairs.is_empty() {
        return Err(Error::validation(
            "A fully billed sale requires positive product quantities.",
        ));
    }
    let invoice = alias(text(data, "invoice_external_id")?)?;
    let mut names = vec![invoice.to_owned()];
    let mut raw = Vec::with_capacity(pairs.len());
    for (sale, item) in pairs.iter() {
        let Value::Map(item) = item else {
            return Err(Error::validation("Invalid original item mapping."));
        };
        let sale = alias(sale)?;
        let account = alias(text(item, "invoice_item")?)?;
        let qty = decimal(item, "quantity")?;
        if qty <= Decimal::ZERO {
            return Err(Error::validation(
                "Every original invoiced quantity must be positive.",
            ));
        }
        names.extend([sale.to_owned(), account.to_owned()]);
        raw.push((sale, account, qty));
    }
    let mut found = BTreeMap::new();
    let identities = tx
        .query(
            "SELECT name, model, res_id::bigint FROM ir_model_data
         WHERE module='__import__' AND name=ANY($1) FOR SHARE",
            &[&names],
        )
        .await?;
    for row in identities {
        let name: String = row.get(0);
        let model: String = row.get(1);
        let id: i64 = row.get(2);
        found.insert((name, model), id);
    }
    let resolve = |name: &str, model: &str| {
        found
            .get(&(name.to_owned(), model.to_owned()))
            .copied()
            .ok_or_else(|| {
                Error::validation(
                    "The import identity does not match the expected commercial model.",
                )
            })
    };
    let mut resolved = Vec::with_capacity(raw.len());
    for (sale, item, qty) in raw {
        resolved.push(Pair {
            line: resolve(sale, "sale.order.line")?,
            item: resolve(item, "account.move.line")?,
            qty,
        });
    }
    Ok(Bindings {
        invoice: resolve(invoice, "account.move")?,
        pairs: resolved,
    })
}

fn exact_ids(records: &Records, requested: impl Iterator<Item = i64>) -> Result<()> {
    let ids: BTreeSet<_> = requested.collect();
    if ids.len() != records.len() || records.ids().into_iter().collect::<BTreeSet<_>>() != ids {
        return Err(Error::validation(
            "The original mapping must cover every staged sales line and invoice item exactly once.",
        ));
    }
    Ok(())
}

async fn check_quantities(
    tx: &mut Transaction,
    lines: &Records,
    items: &Records,
    pairs: &[Pair],
) -> Result<()> {
    if pairs.len() != lines.len() || pairs.len() != items.len() {
        return Err(Error::validation(
            "Fully billed order adoption requires one invoice item per sales line.",
        ));
    }
    exact_ids(lines, pairs.iter().map(|p| p.line))?;
    exact_ids(items, pairs.iter().map(|p| p.item))?;
    let sales: Vec<_> = pairs.iter().map(|p| p.line).collect();
    let invoice_items: Vec<_> = pairs.iter().map(|p| p.item).collect();
    let quantities: Vec<_> = pairs.iter().map(|p| p.qty.to_string()).collect();
    // The caller holds all rows and verified their exact membership above. Compare the selected
    // originals together so large orders do not issue one quantity or price lookup per line.
    let differences = tx
        .query(
            "SELECT 1 FROM unnest($1::bigint[], $2::bigint[], $3::text[]) AS source(sale,item,qty)
         JOIN sale_order_line s ON s.id=source.sale
         JOIN account_move_line i ON i.id=source.item
         WHERE s.product_uom_qty IS DISTINCT FROM source.qty::numeric
            OR i.quantity IS DISTINCT FROM source.qty::numeric
            OR COALESCE(s.qty_delivered,0)<>0 OR COALESCE(s.is_downpayment,false)
            OR s.display_type IS NOT NULL OR i.display_type IS DISTINCT FROM 'product'
            OR s.price_unit IS DISTINCT FROM i.price_unit
            OR COALESCE(s.discount,0)<>COALESCE(i.discount,0)
            OR s.price_subtotal IS DISTINCT FROM i.price_subtotal
            OR s.price_total IS DISTINCT FROM i.price_total LIMIT 1",
            &[&sales, &invoice_items, &quantities],
        )
        .await?;
    if !differences.is_empty() {
        return Err(Error::validation(
            "Amounts, quantities or item types differ from the fully billed, undelivered original sale.",
        ));
    }
    Ok(())
}

async fn associations(
    tx: &mut Transaction,
    lines: &Records,
    items: &Records,
) -> Result<BTreeMap<i64, i64>> {
    let mut result = BTreeMap::new();
    let links = tx
        .query(
            "SELECT invoice_item_id::bigint, sale_line_id::bigint FROM sale_invoice_item
         WHERE invoice_item_id=ANY($1) OR sale_line_id=ANY($2)",
            &[&items.ids(), &lines.ids()],
        )
        .await?;
    for row in links {
        result.insert(row.get(0), row.get(1));
    }
    Ok(result)
}

pub(super) async fn adopt(
    tx: &mut Transaction,
    order: &Records,
    lines: &Records,
    data: &ValueMap,
) -> Result<i64> {
    if text(data, "original_invoice_state")? != "posted"
        || text(data, "delivered_method")? != "stock_move"
        || decimal(data, "delivered_quantity")? != Decimal::ZERO
    {
        return Err(Error::validation(
            "This restoration requires one original issued invoice and zero stock-delivered quantity.",
        ));
    }
    if order.spec().field("delivery_count").is_none() {
        return Err(Error::validation(
            "Install Sales Inventory before restoring an order with stock-based fulfillment.",
        ));
    }
    let env = order.env();
    let bindings = bindings(tx, data).await?;
    let invoice = env.records("account.move")?.browse([bindings.invoice])?;
    invoice.check_access(tx, Operation::Write).await?;
    invoice.lock_for_update(tx, false).await?;
    lines.check_access(tx, Operation::Write).await?;
    lines.lock_for_update(tx, false).await?;
    let items = invoice.related(tx, "invoice_line_ids").await?;
    items.check_access(tx, Operation::Write).await?;
    items.lock_for_update(tx, false).await?;
    let date = text(data, "invoice_date")?;
    let date = Date::parse_odoo(date)
        .filter(|d| d.to_string() == date && *d <= Date::today())
        .ok_or_else(|| {
            Error::validation("Expected the original invoice date in YYYY-MM-DD format.")
        })?;
    for (field, expected) in [
        ("move_type", Cell::Str("out_invoice".into())),
        ("company_id", order.cell(tx, "company_id").await?),
        ("partner_id", order.cell(tx, "partner_invoice_id").await?),
        ("currency_id", order.cell(tx, "currency_id").await?),
        ("amount_total", order.cell(tx, "amount_total").await?),
        ("ref", Cell::Str(text(data, "invoice_reference")?.into())),
        ("invoice_date", Cell::Date(date)),
    ] {
        if invoice.cell(tx, field).await? != expected {
            return Err(Error::validation(format!(
                "The staged original invoice differs on {field}."
            )));
        }
    }
    check_quantities(tx, lines, &items, &bindings.pairs).await?;
    let company = integer(data, "company_id")?;
    let key = text(data, "external_id")?;
    let digest = text(data, "digest")?;
    let receipts = env.sudo(true).records("trade.history.receipt")?;
    let existing = receipts
        .search(
            tx,
            &(Domain::field("company_id")?.eq(company)
                & Domain::field("order_model")?.eq("sale.order")
                & Domain::field("name")?.eq(key)),
        )
        .await?;
    let expected: BTreeMap<i64, i64> = bindings.pairs.iter().map(|p| (p.item, p.line)).collect();
    let actual = associations(tx, lines, &items).await?;
    let state = invoice.cell(tx, "state").await?;
    let order_id = order.ensure_one()?.int()?;
    let replay = !existing.is_empty();
    if replay {
        if existing.cell(tx, "order_record_id").await? != Cell::Id(order_id)
            || existing.cell(tx, "source_digest").await? != Cell::Str(digest.into())
            || existing.cell(tx, "invoice_id").await? != Cell::Id(bindings.invoice)
            || order.cell(tx, "state").await? != Cell::Str("sale".into())
            || order.cell(tx, "locked").await? != Cell::Bool(true)
            || !matches!(state,Cell::Str(ref v) if matches!(v.as_ref(),"draft"|"posted"))
            || actual != expected
        {
            return Err(Error::validation(
                "The restored sale, invoice or original item links have changed.",
            ));
        }
    } else {
        if state != Cell::Str("draft".into())
            || order.cell(tx, "state").await? != Cell::Str("draft".into())
            || order.cell(tx, "locked").await? == Cell::Bool(true)
            || !actual.is_empty()
            || !tx.query(
                "SELECT 1 FROM sale_stock_delivery_link WHERE order_id=$1
                 UNION ALL SELECT 1 FROM sale_stock_delivery_move_link WHERE sale_line_id=ANY($2) LIMIT 1",
                &[&order_id, &lines.ids()],
            ).await?.is_empty()
            || lines
                .cells(tx, "qty_invoiced")
                .await?
                .iter()
                .any(|q| *q != Cell::Decimal(Decimal::ZERO))
        {
            return Err(Error::validation(
                "Expected an unused draft sale and an unlinked original draft customer invoice.",
            ));
        }
        // Normal confirmation generates fulfillment. Only this authenticated cutover operation
        // may restore the source state before calling Sales' ordinary invoice source inverse.
        order
            .write_base(
                tx,
                RawVals::new()
                    .set_cell("state", Cell::Str("sale".into()))
                    .set_cell("locked", Cell::Bool(true)),
            )
            .await?;
        lines
            .write_base(
                tx,
                RawVals::new().set_cell("qty_delivered_method", Cell::Str("stock_move".into())),
            )
            .await?;
        for pair in &bindings.pairs {
            items
                .browse([pair.item])?
                .write(
                    tx,
                    RawVals::new().set_cell("sale_line_id", Cell::Id(pair.line)),
                )
                .await?;
        }
    }
    let invoiced: BTreeMap<_, _> = lines
        .ids()
        .into_iter()
        .zip(lines.cells(tx, "qty_invoiced").await?)
        .collect();
    if bindings
        .pairs
        .iter()
        .any(|p| invoiced[&p.line] != Cell::Decimal(p.qty))
        || lines
            .cells(tx, "qty_delivered_method")
            .await?
            .iter()
            .any(|m| *m != Cell::Str("stock_move".into()))
    {
        return Err(Error::validation(
            "Native billed quantities or the stock delivery method differ from their originals.",
        ));
    }
    if replay {
        return existing.ensure_one()?.int();
    }
    receipts
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("name", Cell::Str(key.into()))
                    .set_cell("source_digest", Cell::Str(digest.into()))
                    .set_cell("order_model", Cell::Str("sale.order".into()))
                    .set_cell("order_record_id", Cell::Id(order_id))
                    .set_cell("source_state", Cell::Str("done".into()))
                    .set_cell("company_id", Cell::Id(company))
                    .set_cell("invoice_id", Cell::Id(bindings.invoice)),
            ],
        )
        .await?
        .ensure_one()?
        .int()
}
