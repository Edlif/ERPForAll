// SPDX-License-Identifier: MIT OR Apache-2.0
//! Trace legal-entity transfers by matching independently valued trade documents.
use crate::accounting_evidence::EngineRow;
use erp_sdk::{Operation, prelude::*, serde_json::json};

erp_sdk::model_ref!(Distribution = "stock.cost.distribution");

#[model(name="stock.intercompany.match", description="Intercompany Stock Match", rec_name="product_id", inherit=[EngineRow],
    company_access=direct(field="company_id",branch="exact",empty="deny"), log_access=false,
    constraints=[("_pair","UNIQUE (shipment_id,receipt_id)","These distributions have already been matched."),
        ("_owners","CHECK (company_id<>buyer_id AND shipment_id<>receipt_id AND quantity>0)","An intercompany match requires two companies and positive quantity.")],
    indexes=[("_receipt","(receipt_id)")])]
struct StockMatch {
    #[field(
        many2one,
        comodel = "stock.cost.distribution",
        required = true,
        ondelete = "restrict",
        string = "Seller delivery"
    )]
    shipment_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "stock.cost.distribution",
        required = true,
        ondelete = "restrict",
        string = "Buyer receipt"
    )]
    receipt_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "restrict",
        string = "Selling company"
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "restrict",
        string = "Buying company"
    )]
    buyer_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "product.product",
        required = true,
        ondelete = "restrict"
    )]
    product_id: Option<RecId>,
    #[field(
        float,
        digits = 0,
        required = true,
        string = "Matched quantity (base unit)"
    )]
    quantity: Decimal,
    #[field(
        many2one,
        comodel = "res.users",
        required = true,
        ondelete = "restrict",
        string = "Matched by"
    )]
    matched_by: Option<RecId>,
    #[field(datetime, required = true, string = "Matched at")]
    matched_at: Option<DateTime>,
}

/// Persistent write contention makes two overlapping matches serialize even at REPEATABLE READ.
#[model(name="stock.intercompany.capacity",description="Stock matching capacity",inherit=[EngineRow],
    company_access=direct(field="company_id",branch="exact",empty="deny"), log_access=false,
    constraints=[("_source","UNIQUE (distribution_id)","One capacity per financial distribution."),
                 ("_quantity","CHECK (matched>=0)","Matched stock cannot be negative.")])]
struct Capacity {
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "restrict"
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "stock.cost.distribution",
        required = true,
        ondelete = "restrict"
    )]
    distribution_id: Option<RecId>,
    #[field(float, digits = 0, required = true)]
    matched: Decimal,
}

#[model(name="stock.intercompany.match.wizard",kind="transient",description="Match intercompany stock",transient_max_age_seconds=3600,
    company_access=direct(field="company_id",branch="exact",empty="deny"))]
struct MatchWizard {
    #[field(
        many2one,
        comodel = "stock.move",
        related = "shipment_id.move_id",
        string = "Delivery movement"
    )]
    delivery_move_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "stock.move",
        related = "receipt_id.move_id",
        string = "Receipt movement"
    )]
    receipt_move_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "stock.cost.distribution",
        required = true,
        string = "Seller delivery"
    )]
    shipment_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.company",
        related = "shipment_id.company_id",
        store = true,
        string = "Selling company"
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "product.product",
        related = "shipment_id.product_id",
        store = true
    )]
    product_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "stock.cost.distribution",
        required = true,
        string = "Buyer receipt"
    )]
    receipt_id: Option<RecId>,
}

fn db(error: impl std::fmt::Display) -> Error {
    Error::db(format!("Reading intercompany stock evidence: {error}"))
}

fn trade_bridges(env: &Env) -> bool {
    ["sale_stock", "purchase_stock"]
        .into_iter()
        .all(|name| env.registry().addons().iter().any(|a| a.name == name))
}

async fn require_manager(env: &Env, tx: &mut Transaction) -> Result<()> {
    if !tx.has_group(env, "account.group_account_manager").await? {
        return Err(Error::access(
            "An accounting manager with access to both companies must match the documents.",
        ));
    }
    if !trade_bridges(env) {
        return Err(Error::validation(
            "Install Sales Stock and Purchase Stock to match intercompany orders.",
        ));
    }
    Ok(())
}

#[extend(Distribution, addon = "valuation")]
struct MatchableDelivery {
    #[field(boolean, compute = "_compute_can_match_intercompany")]
    can_match_intercompany: bool,
}
#[methods(Distribution, addon = "valuation")]
impl MatchableDelivery {
    #[compute(depends=["event","company_id","move_id"],depends_context=["allowed_company_ids","uid"])]
    async fn _compute_can_match_intercompany(
        this: &RecordSet<Distribution>,
        tx: &mut Transaction,
        out: &mut Assign<'_, Distribution>,
    ) -> Result<()> {
        let companies: Vec<_> = tx
            .companies(this.env())
            .await?
            .iter()
            .map(|id| id.get())
            .collect();
        let ids = this.as_records().ids();
        let mut eligible = std::collections::BTreeSet::new();
        if !ids.is_empty()
            && companies.len() > 1
            && trade_bridges(this.env())
            && tx
                .has_group(this.env(), "account.group_account_manager")
                .await?
        {
            for r in tx
                .query(
                    include_str!("trade_match/eligible_shipments.sql"),
                    &[&ids, &companies],
                )
                .await?
            {
                eligible.insert(r.try_get::<_, i64>(0).map_err(db)?);
            }
        }
        for (i, id) in ids.iter().enumerate() {
            out.set(i, Self::CAN_MATCH_INTERCOMPANY, eligible.contains(id))?;
        }
        Ok(())
    }

    #[method]
    #[rpc(effect=read)]
    async fn action_match_intercompany(
        this: &RecordSet<Distribution>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        require_manager(this.env(), tx).await?;
        let rows = this.as_records();
        rows.check_access(tx, Operation::Read).await?;
        Ok(Value::Json(Arc::new(
            json!({"type":"ir.actions.act_window","name":"Match intercompany receipt","res_model":"stock.intercompany.match.wizard","target":"new","views":[[false,"form"]],"context":{"default_shipment_id":rows.int()?}}),
        )))
    }
}

struct Source {
    id: i64,
    company: i64,
    product: i64,
    quantity: Decimal,
    lot: Option<String>,
}

fn validate_pair(s: &Source, r: &Source, reciprocal: bool) -> Result<()> {
    if s.company == r.company || !reciprocal {
        return Err(Error::validation(
            "The sales order customer must be the buying company and the purchase order vendor must be the selling company.",
        ));
    }
    if s.product != r.product
        || s.lot != r.lot
        || s.quantity >= Decimal::ZERO
        || r.quantity <= Decimal::ZERO
    {
        return Err(Error::validation(
            "Select a delivery and a receipt for the same product and lot or serial number, with a positive receipt and an outgoing shipment.",
        ));
    }
    Ok(())
}

fn match_quantity(
    s: &Source,
    r: &Source,
    shipped_matched: Decimal,
    received_matched: Decimal,
) -> Result<Decimal> {
    let remaining = |qty: Decimal, used: Decimal| {
        qty.abs()
            .checked_sub(used)
            .ok_or_else(|| Error::validation("Matched stock exceeds decimal precision."))
    };
    let q = remaining(s.quantity, shipped_matched)?.min(remaining(r.quantity, received_matched)?);
    if q <= Decimal::ZERO {
        return Err(Error::validation(
            "One of the selected distributions is already completely matched.",
        ));
    }
    Ok(q)
}

async fn link(env: &Env, tx: &mut Transaction, shipment: i64, receipt: i64) -> Result<i64> {
    env.records("stock.cost.distribution")?
        .browse([shipment, receipt])?
        .check_access(tx, Operation::Read)
        .await?;
    let pair = tx
        .query(
            include_str!("trade_match/matching_pair.sql"),
            &[&shipment, &receipt],
        )
        .await?;
    let [row] = pair.as_slice() else {
        return Err(Error::validation(
            "Use a completed sales delivery and purchase receipt in their respective primary accounting books.",
        ));
    };
    let s = Source {
        id: shipment,
        company: row.try_get(0).map_err(db)?,
        product: row.try_get(2).map_err(db)?,
        quantity: row.try_get(4).map_err(db)?,
        lot: row.try_get(6).map_err(db)?,
    };
    let r = Source {
        id: receipt,
        company: row.try_get(1).map_err(db)?,
        product: row.try_get(3).map_err(db)?,
        quantity: row.try_get(5).map_err(db)?,
        lot: row.try_get(7).map_err(db)?,
    };
    let active = tx.companies(env).await?;
    if [s.company, r.company]
        .iter()
        .any(|id| !active.iter().any(|c| c.get() == *id))
    {
        return Err(Error::access(
            "Select both the selling and buying company before matching stock.",
        ));
    }
    validate_pair(
        &s,
        &r,
        row.try_get::<_, Option<bool>>(8)
            .map_err(db)?
            .unwrap_or(false),
    )?;
    if let Some(old) = tx
        .query(
            "SELECT id FROM stock_intercompany_match WHERE shipment_id=$1 AND receipt_id=$2",
            &[&shipment, &receipt],
        )
        .await?
        .first()
    {
        return old.try_get(0).map_err(db);
    }

    let mut ordered = [&s, &r];
    ordered.sort_by_key(|d| d.id);
    let mut matched = [Decimal::ZERO; 2];
    for d in ordered {
        // Updating the projection rather than only taking an advisory lock produces a
        // serialization retry if another transaction changed this snapshot's free quantity.
        let locked = tx
            .query(
                "INSERT INTO stock_intercompany_capacity(company_id,distribution_id,matched)
             VALUES($1,$2,0) ON CONFLICT(distribution_id) DO UPDATE
             SET matched=stock_intercompany_capacity.matched RETURNING matched",
                &[&d.company, &d.id],
            )
            .await?;
        matched[usize::from(d.id == receipt)] = locked[0].try_get(0).map_err(db)?;
    }
    let qty = match_quantity(&s, &r, matched[0], matched[1])?;
    tx.execute(
        "UPDATE stock_intercompany_capacity SET matched=matched+$2 WHERE distribution_id=ANY($1)",
        &[&vec![shipment, receipt], &qty],
    )
    .await?;
    let inserted = tx
        .query(
            "INSERT INTO stock_intercompany_match(company_id,buyer_id,shipment_id,receipt_id,
             product_id,quantity,matched_by,matched_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,now() AT TIME ZONE 'UTC') RETURNING id",
            &[
                &s.company,
                &r.company,
                &shipment,
                &receipt,
                &s.product,
                &qty,
                &env.uid(),
            ],
        )
        .await?;
    inserted[0].try_get(0).map_err(db)
}

#[methods(MatchWizard, addon = "valuation")]
impl MatchWizard {
    #[method]
    #[rpc(effect=write)]
    async fn action_match(this: &RecordSet<MatchWizard>, tx: &mut Transaction) -> Result<Value> {
        require_manager(this.env(), tx).await?;
        let record = this.as_records();
        record.check_access(tx, Operation::Read).await?;
        let vals = tx
            .query(
                "SELECT shipment_id,receipt_id FROM stock_intercompany_match_wizard WHERE id=$1",
                &[&record.int()?],
            )
            .await?;
        let [v] = vals.as_slice() else {
            return Err(Error::missing(
                "Save the selected seller delivery and buyer receipt.",
            ));
        };
        let id = link(
            this.env(),
            tx,
            v.try_get(0).map_err(db)?,
            v.try_get(1).map_err(db)?,
        )
        .await?;
        Ok(Value::Json(Arc::new(
            json!({"type":"ir.actions.act_window","name":"Intercompany Stock Match","res_model":"stock.intercompany.match","res_id":id,"target":"current","views":[[false,"form"]]}),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn doc(id: i64, company: i64, q: i64) -> Source {
        Source {
            id,
            company,
            product: 8,
            quantity: q.into(),
            lot: Some("B-29".into()),
        }
    }
    #[test]
    fn partial_deliveries_can_match_multiple_receipts_without_overallocation() -> Result<()> {
        let s = doc(1, 10, -12);
        let r = doc(2, 20, 8);
        validate_pair(&s, &r, true)?;
        assert_eq!(match_quantity(&s, &r, 2.into(), 3.into())?, 5.into());
        assert!(match_quantity(&s, &r, 12.into(), 0.into()).is_err());
        assert!(match_quantity(&s, &r, 0.into(), 8.into()).is_err());
        Ok(())
    }

    #[test]
    fn match_requires_distinct_reciprocal_owners_and_same_stock() {
        let s = doc(1, 10, -12);
        assert!(validate_pair(&s, &doc(2, 10, 8), true).is_err());
        assert!(validate_pair(&s, &doc(2, 20, 8), false).is_err());
        let mut other = doc(2, 20, 8);
        other.lot = None;
        assert!(validate_pair(&s, &other, true).is_err());
        other.lot = s.lot.clone();
        other.product = 9;
        assert!(validate_pair(&s, &other, true).is_err());
        assert!(validate_pair(&s, &doc(2, 20, -8), true).is_err());
    }
}
