// SPDX-License-Identifier: MIT OR Apache-2.0
//! Confirmed sales by transaction currency across the signed-in salesperson's companies.
use std::collections::BTreeMap;

use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};
use erp_sdk::{Operation, PrincipalKind};

use crate::SaleOrder;

#[derive(Default)]
struct Total {
    count: i64,
    amount: Decimal,
}

impl Total {
    fn add(&mut self, count: i64, amount: Decimal) -> Result<()> {
        self.count = self.count.checked_add(count).ok_or_else(overflow)?;
        self.amount = self.amount.checked_add(amount).ok_or_else(overflow)?;
        Ok(())
    }

    fn json(&self, currency: &str) -> Json {
        json!({"currency":currency, "order_count":self.count, "amount_total":self.amount.to_string()})
    }
}

fn overflow() -> Error {
    Error::validation("The consolidated sales total exceeds the supported numeric range.")
}

fn date(text: &str) -> Result<Date> {
    Date::parse_odoo(text)
        .filter(|d| text.len() == 10 && d.to_string() == text)
        .ok_or_else(|| Error::validation("Use a calendar date in YYYY-MM-DD format."))
}

async fn name(tx: &mut Transaction, records: &Records) -> Result<String> {
    match records.cell(tx, "name").await? {
        Cell::Str(s) if !s.is_empty() => Ok(s.to_string()),
        _ => Err(Error::invariant("A sales reporting dimension has no name.")),
    }
}

#[methods(SaleOrder, addon = "sale")]
impl SaleOrder {
    /// Sum confirmed tax-inclusive order values by currency across the signed-in user's assigned companies and readable orders. Supply inclusive local calendar dates in YYYY-MM-DD format.
    #[method]
    #[rpc(effect = read, model, assistant = offer)]
    async fn consolidated_sales_summary(
        this: &RecordSet<SaleOrder>,
        tx: &mut Transaction,
        from_date: String,
        through_date: String,
    ) -> Result<Value> {
        let start = date(&from_date)?;
        let end = date(&through_date)?;
        if end < start {
            return Err(Error::validation("The sales period ends before it starts."));
        }
        // A < next local midnight bound also covers days when the UTC offset changes.
        let until = Date::from_days(end.days().checked_add(1).ok_or_else(overflow)?);
        let env = this.env();
        if env.principal().kind() != PrincipalKind::User
            || env.principal().actor().is_some()
            || env.principal().elevation() != env.sudo(false).principal().elevation()
            || !tx.has_group(env, "base.group_user").await?
        {
            return Err(Error::access(
                "An interactive internal user is required to consolidate sales.",
            ));
        }
        let zone = match env
            .records("res.users")?
            .browse([env.uid()])?
            .cell(tx, "tz")
            .await?
        {
            Cell::Str(s) if !s.is_empty() => s.to_string(),
            Cell::Null | Cell::Str(_) => env.tz().to_owned(),
            _ => return Err(Error::invariant("Invalid salesperson time zone.")),
        };
        let date_order = Domain::field("date_order")?;
        let period = Domain::field("state")?.eq("sale")
            & date_order.ge(from_date.as_str())
            & date_order.lt(until.to_string());
        let mut totals = BTreeMap::<String, Total>::new();
        let mut companies = Vec::new();
        let mut order_count = 0_i64;
        for company in env.principal().resolution().all_companies() {
            // Run with this company current, exactly as if the user selected it in Sales.
            let scoped = env.with_context([
                (
                    "allowed_company_ids",
                    Value::list([Value::Int(company.get())]),
                ),
                ("tz", Value::str(&zone)),
            ]);
            tx.companies(&scoped).await?;
            let record = scoped.records("res.company")?.browse([company.get()])?;
            if record
                .filtered_access(tx, Operation::Read)
                .await?
                .is_empty()
            {
                continue;
            }
            let orders = scoped.records("sale.order")?;
            if !orders.has_access(tx, Operation::Read).await? {
                continue;
            }
            for field in [
                "company_id",
                "date_order",
                "state",
                "amount_total",
                "currency_id",
            ] {
                if !tx
                    .has_field_access(&scoped, "sale.order", field, FieldOp::Read)
                    .await?
                {
                    return Err(Error::access(
                        "Reading the sales reporting fields is required.",
                    ));
                }
            }
            let domain = period.clone() & Domain::field("company_id")?.eq(company.get());
            let groups = orders
                ._read_group(
                    tx,
                    ReadGroup::new(domain)
                        .groupby(["currency_id"])
                        .aggregates(["__count", "amount_total:sum"])
                        .order("currency_id asc"),
                )
                .await?;
            let mut subtotal = 0_i64;
            let mut currencies = Vec::new();
            for row in groups.rows() {
                let [
                    GroupValue::Records(currency),
                    GroupValue::Int(count),
                    GroupValue::Decimal(amount),
                ] = row.as_slice()
                else {
                    return Err(Error::invariant(
                        "Invalid consolidated sales currency group.",
                    ));
                };
                let code = name(tx, currency).await?;
                totals
                    .entry(code.clone())
                    .or_default()
                    .add(*count, *amount)?;
                subtotal = subtotal.checked_add(*count).ok_or_else(overflow)?;
                currencies.push(
                    Total {
                        count: *count,
                        amount: *amount,
                    }
                    .json(&code),
                );
            }
            order_count = order_count.checked_add(subtotal).ok_or_else(overflow)?;
            companies.push(json!({"id":company.get(),"name":name(tx,&record).await?,
                "order_count":subtotal,"totals_by_currency":currencies}));
        }
        let totals: Vec<_> = totals
            .iter()
            .map(|(code, total)| total.json(code))
            .collect();
        Ok(Value::Json(Arc::new(
            json!({"from_date":from_date,"through_date":through_date,
            "timezone":zone,"company_count":companies.len(),"order_count":order_count,
            "totals_by_currency":totals,"companies":companies}),
        )))
    }
}
