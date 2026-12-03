// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_addon_base::{ResCompany, ResPartner};
use erp_sdk::prelude::*;
use std::collections::BTreeSet;

#[extend(ResCompany, addon = "product")]
struct PricingCompany {
    #[field(
        many2one,
        comodel = "product.pricelist",
        company_default_for = "res.partner.property_product_pricelist",
        string = "Default customer pricelist"
    )]
    default_customer_pricelist_id: Option<RecId>,
}

#[methods(ResCompany, addon = "product")]
impl PricingCompany {
    #[method(override)]
    async fn create(
        this: &RecordSet<ResCompany>,
        tx: &mut Transaction,
        vals_list: Vec<RawVals>,
        sup: Super,
    ) -> Result<Records> {
        let context_default = this
            .env()
            .context()
            .get("default_default_customer_pricelist_id");
        let requested = vals_list
            .iter()
            .map(|row| {
                let value = row
                    .get(COMPANY_PRICE)
                    .map(Value::from_cell)
                    .or_else(|| context_default.clone());
                requested_price(value)
            })
            .collect::<Result<Vec<_>>>()?;
        let rows: Records = sup.call(tx, this.as_records(), (vals_list,)).await?;
        for (company, price) in rows.ids().into_iter().zip(requested) {
            if let Some(price) = price {
                check_customer_pricelists(tx, rows.env(), company, &BTreeSet::from([price]))
                    .await?;
            }
        }
        Ok(rows)
    }

    #[method(override)]
    async fn write(
        this: &RecordSet<ResCompany>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        let requested = requested_price(vals.get(COMPANY_PRICE).map(Value::from_cell))?;
        let rows = this.as_records();
        sup.call(tx, rows, (vals,)).await?;
        if let Some(price) = requested {
            let prices = BTreeSet::from([price]);
            for company in rows.ids() {
                check_customer_pricelists(tx, rows.env(), company, &prices).await?;
            }
        }
        Ok(())
    }
}

const COMPANY_PRICE: &str = "default_customer_pricelist_id";

fn requested_price(value: Option<Value>) -> Result<Option<i64>> {
    match value {
        None | Some(Value::False | Value::Bool(false)) => Ok(None),
        Some(Value::Int(id)) if id > 0 => Ok(Some(id)),
        _ => Err(Error::validation(
            "Choose a valid customer pricelist or clear the selection.",
        )),
    }
}

/// Validate all configured prices for one company in a single scoped search.
pub async fn check_customer_pricelists(
    tx: &mut Transaction,
    env: &Env,
    company: i64,
    prices: &BTreeSet<i64>,
) -> Result<()> {
    if prices.is_empty() {
        return Ok(());
    }
    let lists = env
        .with_company(company)?
        .records("product.pricelist")?
        .search(
            tx,
            &Domain::and([
                Domain::condition(
                    "id",
                    Operator::In,
                    prices.iter().copied().collect::<Vec<_>>(),
                )?,
                Domain::condition("active", Operator::Eq, true)?,
                Domain::or([
                    Domain::condition("company_id", Operator::Eq, false)?,
                    Domain::condition("company_id", Operator::Eq, company)?,
                ]),
            ]),
        )
        .await?;
    if lists.len() != prices.len() {
        return Err(Error::validation(
            "Choose an active customer pricelist available to the selected company.",
        ));
    }
    Ok(())
}

#[extend(ResPartner, addon = "product")]
struct PricingPartner {
    #[field(
        many2one,
        comodel = "product.pricelist",
        company_dependent = true,
        check_company = true,
        string = "Customer pricelist"
    )]
    property_product_pricelist: Option<RecId>,
}

#[methods(ResPartner, addon = "product")]
impl PricingPartner {
    #[constrains("property_product_pricelist")]
    async fn _check_customer_pricelist(
        this: &RecordSet<ResPartner>,
        tx: &mut Transaction,
    ) -> Result<()> {
        let prices: BTreeSet<_> = this
            .as_records()
            .cells(tx, "property_product_pricelist")
            .await?
            .into_iter()
            .filter_map(|v| if let Cell::Id(p) = v { Some(p) } else { None })
            .collect();
        if !prices.is_empty() {
            let company = crate::defaults::env_company_id(this.env(), "the customer pricelist")?;
            check_customer_pricelists(tx, this.env(), company, &prices).await?;
        }
        Ok(())
    }

    #[method(override)]
    async fn _commercial_fields(
        this: &RecordSet<ResPartner>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<Vec<String>> {
        let mut fields: Vec<String> = sup.call(tx, this.as_records(), ()).await?;
        fields.push("property_product_pricelist".into());
        Ok(fields)
    }
}
