// SPDX-License-Identifier: MIT OR Apache-2.0
//! Cost a bundle from the stock actually consumed by its own transfer and book.
use super::*;
use erp_addon_stock::bundle::BundleOrder;

#[extend(BundleOrder, addon = "valuation")]
struct FinancialBundle {}

#[methods(BundleOrder, addon = "valuation")]
impl FinancialBundle {
    #[method(override)]
    async fn _posts_bundle_costs(
        this: &RecordSet<BundleOrder>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<bool> {
        let record = this.ensure_one()?.as_records();
        let company = record.related(tx, "company_id").await?.int()?;
        let day = tx.query(
            "SELECT (CURRENT_TIMESTAMP AT TIME ZONE COALESCE(NULLIF(tz,''),'UTC'))::date FROM res_company WHERE id=$1",
            &[&company],
        ).await?;
        let date = day
            .first()
            .ok_or_else(|| Error::missing("Bundle company not found."))?
            .try_get(0)
            .map_err(decode)?;
        if crate::profile::is_enabled(record.env(), tx, company, date).await? {
            Ok(true)
        } else {
            sup.call(tx, record, ()).await
        }
    }

    #[method(override)]
    async fn _posted_bundle_value(
        this: &RecordSet<BundleOrder>,
        tx: &mut Transaction,
        estimate: Decimal,
        sup: Super,
    ) -> Result<Decimal> {
        let record = this.ensure_one()?.as_records();
        let rows=tx.query(
            "SELECT SUM(-d.value) FROM stock_bundle_order o JOIN stock_move m ON m.picking_id=o.picking_id
             JOIN stock_cost_distribution d ON d.move_id=m.id AND d.company_id=o.company_id
             JOIN stock_posting_book b ON b.id=d.book_id AND b.purpose='primary'
             WHERE o.id=$1 AND d.event='production_issue'",
            &[&record.int()?],
        ).await?;
        let amount: Option<Decimal> = rows[0].try_get(0).map_err(decode)?;
        match amount {
            Some(v) => Ok(v),
            None => sup.call(tx, record, (estimate,)).await,
        }
    }
}

// Compute cumulative weights, then subtract cumulative rounded amounts. Every partial output
// absorbs only its own share, including the last cent. Disassembly uses original component
// costs as relative weights, even when the finished item's current carrying cost has changed.
const WEIGHTS: &str = "
    WITH basis AS (
        SELECT d.product_id,d.lot_id,SUM(-d.value)/SUM(-d.quantity) AS unit_cost
        FROM stock_move m JOIN stock_cost_distribution d ON d.move_id=m.id
        WHERE m.picking_id=$2 AND d.book_id=$3 AND d.event='production_issue'
        GROUP BY d.product_id,d.lot_id
    ), pieces AS (
        SELECT l.id AS line,COALESCE(s.id,0) AS serial,
               (CASE WHEN s.id IS NULL THEN l.quantity_product_uom ELSE 1 END)
               * (CASE WHEN $2::bigint IS NULL THEN 1 ELSE b.unit_cost END) AS weight
        FROM stock_move_line l LEFT JOIN stock_move_line_serial s ON s.line_id=l.id AND s.active
        JOIN stock_location a ON a.id=COALESCE(s.location_id,l.location_id)
        LEFT JOIN basis b ON b.product_id=l.product_id AND b.lot_id IS NOT DISTINCT FROM COALESCE(s.lot_id,l.lot_id)
        WHERE l.picking_id=$1 AND l.membership='done' AND l.active AND a.usage='production'
    )
    SELECT SUM(weight), COALESCE(SUM(weight) FILTER (WHERE (line,serial)<($4,$5)),0),
           MAX(weight) FILTER (WHERE (line,serial)=($4,$5)), COUNT(*) FILTER (WHERE weight IS NULL)
    FROM pieces";

pub(super) async fn output_value(
    tx: &mut Transaction,
    m: &Movement,
    p: &PostingProfile,
    wip: i64,
    inc: Decimal,
) -> Result<Option<Decimal>> {
    let Some(picking) = m.picking else {
        return Ok(None);
    };
    let orders = tx.query(
        "SELECT original.picking_id FROM stock_bundle_order o LEFT JOIN stock_bundle_order original ON original.id=o.original_id AND original.company_id=o.company_id WHERE o.picking_id=$1 AND o.company_id=$2",
        &[&picking,&m.company],
    ).await?;
    let Some(order) = orders.first() else {
        return Ok(None);
    };
    let original: Option<i64> = order.try_get(0).map_err(decode)?;
    let issued = tx
        .query(
            "SELECT SUM(-d.value),bool_and(d.counterpart_account_id=$3) FROM stock_move m
         JOIN stock_cost_distribution d ON d.move_id=m.id WHERE m.picking_id=$1
         AND d.book_id=$2 AND d.event='production_issue'",
            &[&picking, &p.book_id, &wip],
        )
        .await?;
    let total: Option<Decimal> = issued[0].try_get(0).map_err(decode)?;
    let valid: Option<bool> = issued[0].try_get(1).map_err(decode)?;
    if valid != Some(true) {
        return Err(Error::validation(
            "Value the bundle's consumed stock into a single WIP account before receiving the outputs.",
        ));
    }
    let total = total.ok_or_else(|| Error::invariant("Missing bundle consumption value."))?;
    let rows = tx
        .query(
            WEIGHTS,
            &[
                &picking,
                &original,
                &p.book_id,
                &m.line,
                &m.serial.unwrap_or_default(),
            ],
        )
        .await?;
    let r = &rows[0];
    let missing: i64 = r.try_get(3).map_err(decode)?;
    if missing != 0 {
        return Err(Error::validation(
            "The original assembly has no financial cost for one or more returned components or lots in this book.",
        ));
    }
    let full: Option<Decimal> = r.try_get(0).map_err(decode)?;
    let current: Option<Decimal> = r.try_get(2).map_err(decode)?;
    let amount = part(
        total,
        full.ok_or_else(|| Error::invariant("Missing output weights."))?,
        r.try_get(1).map_err(decode)?,
        current.ok_or_else(|| Error::invariant("Missing physical bundle output."))?,
        inc,
    )?;
    Ok(Some(amount))
}

fn part(
    total: Decimal,
    full: Decimal,
    before: Decimal,
    current: Decimal,
    inc: Decimal,
) -> Result<Decimal> {
    let after = before.checked_add(current).ok_or_else(arithmetic)?;
    if full < Decimal::ZERO || current < Decimal::ZERO || before < Decimal::ZERO || after > full {
        return Err(Error::validation(
            "Bundle output weights must be nonnegative and conserve the finished quantity.",
        ));
    }
    if total.is_zero() {
        return Ok(Decimal::ZERO);
    }
    if full.is_zero() {
        return Err(Error::validation(
            "The original components have no relative cost for distributing this bundle's current value.",
        ));
    }
    let inc = Increment::new(inc).map_err(decode)?;
    let share = |weight| {
        ExactRatio::quotient(weight, full)?
            .checked_mul(&ExactRatio::from_decimal(total)?)?
            .quantize(&inc, RoundingMode::HalfAwayFromZero)
    };
    share(after)?
        .checked_sub(share(before)?)
        .ok_or_else(arithmetic)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unequal_components_and_partial_units_conserve_the_kit_cost() -> Result<()> {
        let c = Decimal::ONE;
        let total = Decimal::from(100);
        let weights = [c, c, Decimal::from(4)];
        let mut before = Decimal::ZERO;
        let mut portions = Vec::new();
        for w in weights {
            portions.push(part(total, Decimal::from(6), before, w, c)?);
            before += w;
        }
        assert_eq!(
            portions,
            [Decimal::from(17), Decimal::from(16), Decimal::from(67)]
        );
        assert_eq!(
            part(
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                c
            )?,
            Decimal::ZERO
        );
        assert!(part(c, Decimal::ZERO, Decimal::ZERO, Decimal::ZERO, c).is_err());
        Ok(())
    }
}
