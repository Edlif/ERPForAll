// SPDX-License-Identifier: MIT OR Apache-2.0
//! Generate one identified operation line per unit on serial-tracked receipts.

use crate::StockMove;
use erp_sdk::{Operation, prelude::*};

fn sequence(first: &str, count: i32) -> Result<Vec<String>> {
    let name = first.trim();
    if name.len() > 128
        || name.is_empty()
        || name.chars().any(char::is_control)
        || !(1..=1000).contains(&count)
    {
        return Err(Error::validation(
            "Enter the first serial number and generate between 1 and 1,000 units at a time.",
        ));
    }
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let suffix = &name[prefix.len()..];
    if count == 1 {
        return Ok(vec![name.to_owned()]);
    }
    let start = suffix.parse::<u64>().map_err(|_| {
        Error::validation("End the first serial number with digits, for example SN-0001.")
    })?;
    (0..count)
        .map(|offset| {
            let number = start.checked_add(offset as u64).ok_or_else(|| {
                Error::validation("The generated serial number exceeds the supported range.")
            })?;
            Ok(format!("{prefix}{number:0width$}", width = suffix.len()))
        })
        .collect()
}

async fn can_generate(records: &Records, tx: &mut Transaction) -> Result<bool> {
    let op = records.related(tx, "picking_type_id").await?;
    let product = records.related(tx, "product_id").await?;
    if op.is_empty() || product.is_empty() {
        return Ok(false);
    }
    Ok(op.cell(tx, "code").await? == Cell::Str("incoming".into())
        && op.cell(tx, "use_create_lots").await? == Cell::Bool(true)
        && product
            .related(tx, "product_tmpl_id")
            .await?
            .cell(tx, "tracking")
            .await?
            == Cell::Str("serial".into())
        && !matches!(records.cell(tx, "state").await?, Cell::Str(s) if s.as_ref()=="done" || s.as_ref()=="cancel"))
}

#[methods(StockMove, addon = "stock")]
impl StockMove {
    #[compute(depends = ["picking_type_id.code", "picking_type_id.use_create_lots", "product_id.product_tmpl_id.tracking", "state"])]
    async fn _compute_can_generate_serials(
        this: &RecordSet<StockMove>,
        tx: &mut Transaction,
        out: &mut Assign<'_, StockMove>,
    ) -> Result<()> {
        for (index, movement) in this.as_records().iter().enumerate() {
            out.set(
                index,
                StockMove::CAN_GENERATE_SERIALS,
                can_generate(&movement, tx).await?,
            )?;
        }
        Ok(())
    }

    /// Generate lines in the product unit, keeping actual stock posting on transfer validation.
    #[method]
    #[rpc(effect = write)]
    pub async fn action_generate_serials(
        this: &RecordSet<StockMove>,
        tx: &mut Transaction,
    ) -> Result<()> {
        let records = this.as_records();
        records.check_access(tx, Operation::Write).await?;
        let id = records.int()?;
        crate::features::require(
            records.env(),
            tx,
            crate::features::LOTS,
            "Lots and Serial Numbers",
        )
        .await?;
        crate::move_counters::lock_move_roots(tx, &[id], &[]).await?;
        records.lock_for_update(tx, true).await?;
        let product = records.related(tx, "product_id").await?;
        if !can_generate(records, tx).await? {
            return Err(Error::user(
                "Generate serials on an open receipt configured to create new serial numbers.",
            ));
        }
        let (Cell::Str(first), Cell::Int(count)) = (
            records.cell(tx, "next_serial").await?,
            records.cell(tx, "next_serial_count").await?,
        ) else {
            return Err(Error::user(
                "Enter the first serial number and the number of units.",
            ));
        };
        let names = sequence(&first, count)?;
        let Cell::Decimal(demand) = records.cell(tx, "product_qty").await? else {
            return Err(Error::invariant("Missing stock move demand."));
        };
        tx.flush().await?;
        let current = tx.query(
            "SELECT line.quantity_product_uom, COALESCE(lot.name, NULLIF(line.lot_name,'')), line.id,
                    src.usage='supplier' AND NOT COALESCE(line.picked,false) AND line.lot_id IS NULL
                    AND NULLIF(line.lot_name,'') IS NULL AND line.package_id IS NULL
                    AND line.result_package_id IS NULL AND line.owner_id IS NULL
                    AND line.location_id=m.location_id AND line.location_dest_id=m.location_dest_id
               FROM stock_move_line line JOIN stock_move m ON m.id=line.move_id
               JOIN stock_location src ON src.id=m.location_id
               LEFT JOIN stock_lot lot ON lot.id=line.lot_id
              WHERE line.move_id=$1 AND line.active AND line.membership='open' ORDER BY line.id",
            &[&id],
        ).await?;
        let mut anonymous_receipt_lines = Vec::new();
        let mut requested: std::collections::BTreeSet<&str> =
            names.iter().map(String::as_str).collect();
        let mut planned = Decimal::ZERO;
        for row in current {
            if row
                .try_get::<_, bool>(3)
                .map_err(|e| Error::db("Read receipt reservation.").with_source(e))?
            {
                anonymous_receipt_lines.push(
                    row.try_get::<_, i64>(2).map_err(|e| {
                        Error::db("Read receipt reservation identity.").with_source(e)
                    })?,
                );
                continue;
            }
            let quantity: Decimal = row
                .try_get(0)
                .map_err(|e| Error::db("Read receipt quantity.").with_source(e))?;
            let number: Option<&str> = row
                .try_get(1)
                .map_err(|e| Error::db("Read receipt serial.").with_source(e))?;
            if quantity == Decimal::ONE
                && let Some(number) = number
            {
                requested.remove(number);
            }
            planned += quantity;
        }
        if planned + Decimal::from(requested.len() as u32) > demand {
            return Err(Error::user(
                "These serial numbers exceed the remaining demand. Review the existing operation lines.",
            ));
        }
        if requested.is_empty() {
            return Ok(());
        }
        let company = records.cell(tx, "company_id").await?;
        let env = records.env().without_default_overrides();
        let lines = env.records("stock.move.line")?;
        if !anonymous_receipt_lines.is_empty() {
            // The vendor reservation has no physical stock. Demand remaining after generation stays
            // on the move so a partial receipt can use the ordinary backorder workflow.
            lines.browse(anonymous_receipt_lines)?.unlink(tx).await?;
        }
        let lots = env.records("stock.lot")?;
        let unit = product.cell(tx, "uom_id").await?;
        // Creating identities now relies on the unique product/company namespace even if two operators
        // generate overlapping ranges concurrently. Existing serials must be selected explicitly.
        let specs = requested
            .iter()
            .map(|name| {
                RawVals::new()
                    .set_cell("name", Cell::Str((*name).into()))
                    .set_cell("product_id", Cell::Id(product.ids()[0]))
                    .set_cell("company_id", company.clone())
            })
            .collect();
        let made = lots.create(tx, specs).await?;
        let vals = made
            .ids()
            .into_iter()
            .map(|lot| {
                RawVals::new()
                    .set_cell("move_id", Cell::Id(id))
                    .set_cell("lot_id", Cell::Id(lot))
                    .set_cell("uom_id", unit.clone())
                    .set_cell("quantity", Cell::Decimal(Decimal::ONE))
            })
            .collect();
        lines.create(tx, vals).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn serial_ranges_preserve_padding_and_reject_an_ambiguous_or_excessive_run() {
        assert_eq!(
            sequence("RCPT-009", 3).unwrap(),
            ["RCPT-009", "RCPT-010", "RCPT-011"]
        );
        assert_eq!(sequence("UNIT-A", 1).unwrap(), ["UNIT-A"]);
        assert!(sequence("UNIT-A", 2).is_err());
        assert!(sequence("1", 1001).is_err());
        assert!(sequence("X18446744073709551615", 2).is_err());
    }
}
