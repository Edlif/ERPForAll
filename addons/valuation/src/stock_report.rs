// SPDX-License-Identifier: MIT OR Apache-2.0
//! Project primary financial balances onto the physical stock report's authorized quant groups.
use erp_sdk::{prelude::*, serde_json::json};
erp_sdk::model_ref!(Quant = "stock.quant");
#[extend(Quant, addon = "valuation")]
struct FinancialQuant {}
#[methods(Quant, addon = "valuation")]
impl FinancialQuant {
    #[method(override)]
    async fn _inventory_cost_pools(
        this: &RecordSet<Quant>,
        tx: &mut Transaction,
        groups: Value,
        _sup: Super,
    ) -> Result<Value> {
        if !tx
            .has_group(this.env(), "stock.group_stock_manager")
            .await?
        {
            return Err(Error::access(
                "Stock manager access is required to read stock value.",
            ));
        }
        let Value::Json(groups) = groups else {
            return Err(Error::invariant("Expected physical stock groups."));
        };
        let allowed: Vec<_> = this.env().companies()?.iter().map(|id| id.get()).collect();
        // Each input row was derived from grouped, authorized quants. Match a single
        // active primary book. FIFO is pooled for display by location; specific uses its lot.
        let rows=tx.query("WITH keys AS (SELECT DISTINCT x.co,x.product,x.lot,x.location FROM jsonb_to_recordset($1::jsonb) x(co bigint,product bigint,lot bigint,location bigint)),
          active AS (SELECT b.id,b.company_id,b.cost_scope FROM stock_posting_book b JOIN res_company c ON c.id=b.company_id
            WHERE b.company_id=ANY($2) AND b.published AND b.purpose='primary' AND (CURRENT_TIMESTAMP AT TIME ZONE COALESCE(NULLIF(c.tz,''),'UTC'))::date <@ daterange(b.effective_from,b.effective_to,'[]'))
          SELECT k.co,k.product,k.lot,k.location, CASE WHEN p.method='specific' THEN layers.q ELSE p.quantity END, CASE WHEN p.method='specific' THEN layers.v ELSE p.value END
          FROM keys k JOIN active b ON b.company_id=k.co JOIN stock_location l ON l.id=k.location
          LEFT JOIN stock_cost_pool p ON p.company_id=k.co AND p.book_id=b.id AND p.product_id=k.product AND p.cost_site_id IS NOT DISTINCT FROM CASE WHEN b.cost_scope='site' THEN l.warehouse_id END
          LEFT JOIN LATERAL (SELECT SUM(o.quantity) q,SUM(o.value) v FROM stock_cost_open_layer o WHERE p.method='specific' AND o.company_id=k.co AND o.book_id=b.id AND o.product_id=k.product AND o.cost_site_id IS NOT DISTINCT FROM p.cost_site_id AND o.lot_id=k.lot) layers ON TRUE",&[&groups.as_ref(),&allowed]).await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let co: i64 = r.try_get(0).map_err(err)?;
            let prod: i64 = r.try_get(1).map_err(err)?;
            let lot: Option<i64> = r.try_get(2).map_err(err)?;
            let loc: i64 = r.try_get(3).map_err(err)?;
            let qty: Option<Decimal> = r.try_get(4).map_err(err)?;
            let value: Option<Decimal> = r.try_get(5).map_err(err)?;
            out.push(json!([
                co,
                prod,
                lot,
                loc,
                qty.unwrap_or_default().to_string(),
                value.unwrap_or_default().to_string()
            ]));
        }
        Ok(Value::Json(Arc::new(json!(out))))
    }
}
fn err(e: impl std::fmt::Display) -> Error {
    Error::db(format!("Reading financial stock report: {e}"))
}
