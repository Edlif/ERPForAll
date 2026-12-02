// SPDX-License-Identifier: MIT OR Apache-2.0
//! Carry a signed correction through a valued transfer or component issue. Each receiving
//! distribution gets its own traceable adjustment, in its own pool and at its actual book
//! method. The pair shares one clearing account and the transaction and approvals of its root.
use super::db;
use crate::costing;
use erp_sdk::prelude::*;

struct Output {
    source: i64,
    product: i64,
    site: Option<i64>,
    quantity: Decimal,
    value: Decimal,
}

fn split(outputs: &[Output], delta: Decimal, inc: Decimal) -> Result<Vec<Decimal>> {
    let first = outputs.first().ok_or_else(|| {
        Error::validation(
            "No linked financial output is available for this transfer or conversion.",
        )
    })?;
    let mut basis = outputs
        .iter()
        .try_fold(Decimal::ZERO, |n, o| super::posting::add(n, o.value))?;
    let by_quantity = basis.is_zero();
    if by_quantity {
        if outputs.iter().any(|o| o.product != first.product) {
            return Err(Error::validation(
                "Outputs of different products with zero original cost need an approved relative cost basis before distributing this correction.",
            ));
        }
        basis = outputs
            .iter()
            .try_fold(Decimal::ZERO, |n, o| super::posting::add(n, o.quantity))?;
    }
    let mut amount = delta;
    let mut portions = Vec::with_capacity(outputs.len());
    for o in outputs {
        let weight = if by_quantity { o.quantity } else { o.value };
        let value = if weight.is_zero() {
            Decimal::ZERO
        } else {
            costing::cost_adjustment(basis, weight, amount, inc)?.inventory_value
        };
        basis = super::posting::add(basis, -weight)?;
        amount = super::posting::add(amount, -value)?;
        portions.push(value);
    }
    if !amount.is_zero() {
        return Err(Error::invariant(
            "Unallocated transfer or production correction.",
        ));
    }
    Ok(portions)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn carry(
    env: &Env,
    tx: &mut Transaction,
    parent: i64,
    issue: i64,
    date: Date,
    delta: Decimal,
    transfer_clearing: Option<i64>,
    account: i64,
    inc: Decimal,
) -> Result<i64> {
    let row=tx.query("SELECT d.event,d.company_id,d.book_id,d.counterpart_account_id,d.asset_account_id,m.picking_id FROM stock_cost_distribution d LEFT JOIN stock_move m ON m.id=d.move_id WHERE d.id=$1",&[&issue]).await?;
    let r = row
        .first()
        .ok_or_else(|| Error::invariant("Missing issue for inventory cost propagation."))?;
    let event: String = r.try_get(0).map_err(db)?;
    let company: i64 = r.try_get(1).map_err(db)?;
    let book: i64 = r.try_get(2).map_err(db)?;
    let (offset, rows) = match event.as_str() {
        "transfer_out" => {
            let clearing=transfer_clearing.ok_or_else(||Error::validation("Configure a receipt cost clearing account to route adjustments between warehouses."))?;
            let rows=tx.query("SELECT d.id,d.product_id,d.site_id,d.quantity,d.source_value FROM stock_cost_allocation a JOIN stock_cost_distribution d ON d.id=a.distribution_id
                WHERE a.source_id=$1 AND a.kind='transfer' AND d.company_id=$2 AND d.book_id=$3 AND d.event='transfer_in' ORDER BY d.id",&[&issue,&company,&book]).await?;
            (clearing, rows)
        }
        "production_issue" => {
            let picking = r.try_get::<_, Option<i64>>(5).map_err(db)?.ok_or_else(|| {
                Error::validation("The production issue has no source work order.")
            })?;
            let rows=tx.query("SELECT d.id,d.product_id,d.site_id,d.quantity,d.source_value FROM stock_bundle_order o
                JOIN stock_move m ON m.picking_id=o.picking_id JOIN stock_cost_distribution d ON d.move_id=m.id
                WHERE o.picking_id=$1 AND o.company_id=$2 AND d.company_id=$2 AND d.book_id=$3 AND d.event='production_receipt'
                ORDER BY d.product_id,d.id",&[&picking,&company,&book]).await?;
            if rows.is_empty() {
                let settles_from_wip: bool = env
                    .records("stock.cost.distribution")?
                    .browse([issue])?
                    .call(tx, "_production_uses_order_settlement", ())
                    .await?;
                if settles_from_wip {
                    // The correction belongs in the order WIP. Its own settlement allocates
                    // even to earlier partial receipts, preserving fixed-value co-products.
                    return r.try_get(3).map_err(db);
                }
            }
            (r.try_get(3).map_err(db)?, rows)
        }
        _ => return Ok(account),
    };
    if offset == r.try_get::<_, i64>(4).map_err(db)? {
        return Err(Error::validation(
            "Choose a distinct transfer clearing or WIP account for inventory corrections.",
        ));
    }
    let outputs = rows
        .iter()
        .map(|r| {
            Ok(Output {
                source: r.try_get(0).map_err(db)?,
                product: r.try_get(1).map_err(db)?,
                site: r.try_get(2).map_err(db)?,
                quantity: r.try_get(3).map_err(db)?,
                value: r.try_get(4).map_err(db)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    for (o, part) in outputs.iter().zip(split(&outputs, delta, inc)?) {
        if part.is_zero() {
            continue;
        }
        if o.source <= issue {
            return Err(Error::invariant(
                "Cost lineage must advance from an issue to a later receiving distribution.",
            ));
        }
        if !tx.query("SELECT pg_try_advisory_xact_lock(hashtextextended('valuation/stock/'||$1::bigint::text||'/'||$2::bigint::text,0))",&[&company,&o.product]).await?[0].try_get::<_,bool>(0).map_err(db)? {
            return Err(Error::validation("A linked product is being valued in another transaction. Retry the adjustment after it completes."));
        }
        let child=tx.query("INSERT INTO stock_cost_adjustment(name,company_id,product_id,site_id,date,kind,quantity,amount,receipt_id,target_book_id,reason,state,submitted_by,create_uid,write_uid,create_date,write_date,value_change,parent_adjustment_id,origin_issue_id,linked_offset_id)
            SELECT $1,$2,$3,$4,$5,'downstream_cost',0,$6,$7,$8,$9,'submitted',p.submitted_by,p.create_uid,$10,now() AT TIME ZONE 'UTC',now() AT TIME ZONE 'UTC',0,p.id,$12,$13
            FROM stock_cost_adjustment p WHERE p.id=$11 AND p.company_id=$2 AND p.state='submitted' RETURNING id",
            &[&format!("Cost adjustment #{parent} · output #{}",o.source),&company,&o.product,&o.site,&date,&part,&o.source,&book,
              &format!("Cost from {event} #{issue} approved with adjustment #{parent}"),&env.uid(),&parent,&issue,&offset]).await?;
        let id = child
            .first()
            .ok_or_else(|| Error::invariant("Missing authorized parent inventory correction."))?
            .try_get::<_, i64>(0)
            .map_err(db)?;
        let child = env.records("stock.cost.adjustment")?.browse([id])?;
        Box::pin(super::posting::approve(&child, tx)).await?;
    }
    Ok(offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn output(product: i64, qty: i64, value: i64) -> Output {
        Output {
            source: 1,
            product,
            site: None,
            quantity: qty.into(),
            value: value.into(),
        }
    }
    #[test]
    fn linked_outputs_conserve_each_signed_charge_using_source_cost_or_units() -> Result<()> {
        let inc = Decimal::ONE;
        let outputs = [output(1, 1, 100), output(2, 2, 300), output(2, 4, 0)];
        assert_eq!(
            split(&outputs, Decimal::from(-11), inc)?,
            [Decimal::from(-3), Decimal::from(-8), Decimal::ZERO]
        );
        let free_units = [output(1, 1, 0), output(1, 3, 0)];
        assert_eq!(
            split(&free_units, Decimal::from(10), inc)?,
            [Decimal::from(3), Decimal::from(7)]
        );
        assert!(split(&[output(1, 1, 0), output(2, 1, 0)], inc, inc).is_err());
        Ok(())
    }
}
