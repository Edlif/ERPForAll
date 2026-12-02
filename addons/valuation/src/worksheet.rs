// SPDX-License-Identifier: MIT OR Apache-2.0
//! Periodic closing proposal for businesses that record inventory manually.
use erp_sdk::{Operation, prelude::*, serde_json::json};

#[model(name="stock.periodic.worksheet",kind="transient",description="Periodic inventory worksheet",transient_max_age_seconds=86400,
    company_access=direct(field="company_id",branch="exact",empty="deny"))]
struct Worksheet {
    #[field(many2one, comodel = "res.company", required = true)]
    company_id: Option<RecId>,
    #[field(date, required = true, string = "Period start")]
    date_from: Option<Date>,
    #[field(date, required = true, string = "Period end")]
    date_to: Option<Date>,
    #[field(float, digits = 0, string = "Opening inventory at cost")]
    opening: Decimal,
    #[field(
        float,
        digits = 0,
        string = "Net purchases after returns and discounts"
    )]
    net_purchases: Decimal,
    #[field(float, digits = 0, string = "Additional acquisition costs")]
    acquisition: Decimal,
    #[field(float, digits = 0, string = "Closing inventory at counted cost")]
    closing: Decimal,
    #[field(text, required = true, string = "Stock count and ledger references")]
    evidence: Option<Arc<str>>,
}
fn periodic_cogs(
    opening: Decimal,
    purchases: Decimal,
    expenses: Decimal,
    closing: Decimal,
) -> Result<Decimal> {
    if opening < Decimal::ZERO || closing < Decimal::ZERO {
        return Err(Error::validation(
            "Stock counts must have a nonnegative carrying cost.",
        ));
    }
    let value = opening
        .checked_add(purchases)
        .and_then(|v| v.checked_add(expenses))
        .and_then(|v| v.checked_sub(closing))
        .ok_or_else(|| {
            Error::validation("Periodic cost of goods sold exceeds decimal precision.")
        })?;
    if value < Decimal::ZERO {
        return Err(Error::validation(
            "Closing stock exceeds the recorded cost available. Review the stock count and unrecorded purchases.",
        ));
    }
    Ok(value)
}
#[methods(Worksheet, addon = "valuation")]
impl Worksheet {
    #[method]
    #[rpc(effect=read)]
    async fn action_calculate(this: &RecordSet<Worksheet>, tx: &mut Transaction) -> Result<Value> {
        let record = this.as_records();
        record.check_access(tx, Operation::Read).await?;
        let row=tx.query("SELECT w.company_id,w.date_from,w.date_to,w.opening,w.net_purchases,w.acquisition,w.closing,c.name,trim(w.evidence) FROM stock_periodic_worksheet w JOIN res_company co ON co.id=w.company_id JOIN res_currency c ON c.id=co.currency_id WHERE w.id=$1",&[&record.int()?]).await?;
        let r = row.first().ok_or_else(|| {
            Error::missing("Save the worksheet with its stock count and ledger references.")
        })?;
        let company: i64 = r.try_get(0).map_err(err)?;
        let from: Date = r.try_get(1).map_err(err)?;
        let to: Date = r.try_get(2).map_err(err)?;
        if from > to || r.try_get::<_, &str>(8).map_err(err)?.is_empty() {
            return Err(Error::validation(
                "Enter a valid period and the stock count and ledger references.",
            ));
        }
        if !tx.query("SELECT 1 FROM stock_posting_book WHERE published AND company_id=$1 AND purpose='primary' AND daterange(effective_from,effective_to,'[]') && daterange($2,$3,'[]') LIMIT 1",&[&company,&from,&to]).await?.is_empty(){
            return Err(Error::validation("This period includes perpetual stock postings. Choose a period before activation or use Inventory to General Ledger."));}
        let value = periodic_cogs(
            r.try_get::<_, Option<Decimal>>(3)
                .map_err(err)?
                .unwrap_or_default(),
            r.try_get::<_, Option<Decimal>>(4)
                .map_err(err)?
                .unwrap_or_default(),
            r.try_get::<_, Option<Decimal>>(5)
                .map_err(err)?
                .unwrap_or_default(),
            r.try_get::<_, Option<Decimal>>(6)
                .map_err(err)?
                .unwrap_or_default(),
        )?;
        let currency: &str = r.try_get(7).map_err(err)?;
        Ok(Value::Json(Arc::new(
            json!({"type":"ir.actions.client","tag":"display_notification","params":{"type":"info","sticky":true,"title":"Proposed periodic cost of goods sold","message":format!("{currency} {value} · {from} — {to}")}}),
        )))
    }
}
fn err(e: impl std::fmt::Display) -> Error {
    Error::db(format!("Reading periodic inventory worksheet: {e}"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counted_cost_and_net_purchases_determine_periodic_expense() {
        assert_eq!(
            periodic_cogs(100.into(), 450.into(), 50.into(), 200.into()).unwrap(),
            Decimal::from(400)
        );
        assert!(periodic_cogs(0.into(), 1.into(), 0.into(), 12.into()).is_err());
    }
}
