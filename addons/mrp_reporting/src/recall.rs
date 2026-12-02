// SPDX-License-Identifier: MIT OR Apache-2.0
erp_sdk::model_ref!(StockLot = "stock.lot");
use erp_sdk::{
    Operation,
    prelude::*,
    serde_json::{Value as Json, json},
};
use std::collections::BTreeSet;

const MAX_RECORDS: usize = 10_000;

async fn matching(env: &Env, tx: &mut Transaction, model: &str, domain: Json) -> Result<Records> {
    let rows = env
        .records(model)?
        .search_with(
            tx,
            &Domain::from_json(&domain)?,
            &SearchOptions::new().limit(MAX_RECORDS as u64 + 1),
        )
        .await?;
    if rows.len() > MAX_RECORDS {
        return Err(Error::validation(
            "Lot trace exceeds the supported number of records.",
        ));
    }
    Ok(rows)
}

fn extend_seen(seen: &mut BTreeSet<i64>, candidates: Vec<i64>) -> Result<Vec<i64>> {
    let next: Vec<_> = candidates
        .into_iter()
        .filter(|id| seen.insert(*id))
        .collect();
    if seen.len() > MAX_RECORDS {
        return Err(Error::validation(
            "Lot trace exceeds the supported number of records.",
        ));
    }
    Ok(next)
}

/// Fully reversed issues and receipts stay in the exposure history for a conservative recall.
async fn trace(
    this: &RecordSet<StockLot>,
    tx: &mut Transaction,
    downstream: bool,
    deliveries: bool,
) -> Result<Value> {
    let root = this.int()?;
    this.check_access(tx, Operation::Read).await?;
    let env = this.env();
    let company = match this.cell(tx, "company_id").await? {
        Cell::Id(id) => id,
        Cell::Null => env
            .company_id()?
            .ok_or_else(|| Error::validation("Select a company for this trace."))?,
        _ => return Err(Error::programming("Invalid lot company.")),
    };
    let mut seen = BTreeSet::from([root]);
    let mut orders = BTreeSet::new();
    let mut frontier = vec![root];
    let (from, to) = if downstream {
        ("consume", "produce")
    } else {
        ("produce", "consume")
    };
    while !frontier.is_empty() {
        let inputs = matching(
            env,
            tx,
            "mrp.event",
            json!([
                ["lot_id", "in", frontier],
                ["company_id", "=", company],
                ["state", "=", "posted"],
                "|",
                ["kind", "=", from],
                ["original_id.kind", "=", to]
            ]),
        )
        .await?;
        let batch = extend_seen(
            &mut orders,
            inputs.related(tx, "production_id").await?.ids(),
        )?;
        if batch.is_empty() {
            break;
        }
        let outputs = matching(
            env,
            tx,
            "mrp.event",
            json!([
                ["production_id", "in", batch],
                ["company_id", "=", company],
                ["state", "=", "posted"],
                ["lot_id", "!=", false],
                "|",
                ["kind", "=", to],
                ["original_id.kind", "=", from]
            ]),
        )
        .await?;
        frontier = extend_seen(&mut seen, outputs.related(tx, "lot_id").await?.ids())?;
    }
    let (name, model, ids) = if deliveries {
        let mut lines = matching(
            env,
            tx,
            "stock.move.line",
            json!([
                ["lot_id", "in", seen],
                ["company_id", "=", company],
                ["membership", "=", "done"],
                ["location_dest_id.usage", "=", "customer"]
            ]),
        )
        .await?;
        let serials = matching(
            env,
            tx,
            "stock.move.line.serial",
            json!([
                ["lot_id", "in", seen],
                ["line_id.company_id", "=", company],
                ["line_id.membership", "=", "done"],
                ["location_dest_id.usage", "=", "customer"]
            ]),
        )
        .await?;
        let mut all: BTreeSet<_> = lines.ids().into_iter().collect();
        extend_seen(&mut all, serials.related(tx, "line_id").await?.ids())?;
        lines = env.records("stock.move.line")?.browse(all)?;
        (
            "Potentially affected deliveries",
            "stock.picking",
            lines.related(tx, "picking_id").await?.ids(),
        )
    } else {
        seen.remove(&root);
        (
            if downstream {
                "Downstream lots"
            } else {
                "Upstream lots"
            },
            "stock.lot",
            seen.into_iter().collect(),
        )
    };
    let ids = matching(env, tx, model, json!([["id", "in", ids]]))
        .await?
        .ids();
    Ok(Value::Json(Arc::new(
        json!({"type":"ir.actions.act_window","target":"current","name":name,"res_model":model,"views":[[false,"list"],[false,"form"]],"domain":[["id","in",ids]]}),
    )))
}

#[extend(StockLot, addon = "mrp_reporting")]
pub struct ManufacturingLot;
#[methods(StockLot, addon = "mrp_reporting")]
impl ManufacturingLot {
    #[method]
    #[rpc(effect = read)]
    async fn action_downstream_lots(
        this: &RecordSet<StockLot>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        trace(this, tx, true, false).await
    }
    #[method]
    #[rpc(effect = read)]
    async fn action_upstream_lots(
        this: &RecordSet<StockLot>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        trace(this, tx, false, false).await
    }
    #[method]
    #[rpc(effect = read)]
    async fn action_recall_deliveries(
        this: &RecordSet<StockLot>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        trace(this, tx, true, true).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_lots_and_rework_cycles_add_only_new_frontiers() {
        let mut lots = BTreeSet::from([1, 2]);
        assert_eq!(extend_seen(&mut lots, vec![2, 3, 3, 1]).unwrap(), vec![3]);
        assert!(extend_seen(&mut lots, vec![3, 1]).unwrap().is_empty());
    }
}
