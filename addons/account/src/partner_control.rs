// SPDX-License-Identifier: MIT OR Apache-2.0
//! Counterparty settlement accounts for the active legal entity.
use erp_addon_base::ResPartner;
use erp_sdk::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

#[extend(ResPartner, addon = "account")]
struct PartnerControl {
    #[field(
        many2one,
        comodel = "account.account",
        company_dependent = true,
        check_company = true,
        string = "Accounts Receivable"
    )]
    pub property_account_receivable_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.account",
        company_dependent = true,
        check_company = true,
        string = "Accounts Payable"
    )]
    pub property_account_payable_id: Option<RecId>,
}

#[methods(ResPartner, addon = "account")]
impl PartnerControl {
    #[method(override)]
    async fn create(
        this: &RecordSet<ResPartner>,
        tx: &mut Transaction,
        vals_list: Vec<RawVals>,
        sup: Super,
    ) -> Result<Records> {
        let env = this.env();
        let supplied = CONTROL_FIELDS.iter().any(|field| {
            env.context().contains(&format!("default_{field}"))
                || vals_list.iter().any(|vals| vals.contains(field))
        });
        if supplied {
            require_accountant(tx, env).await?;
        }
        sup.call(tx, this.as_records(), (vals_list,)).await
    }

    #[method(override)]
    async fn write(
        this: &RecordSet<ResPartner>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        if CONTROL_FIELDS.iter().any(|field| vals.contains(field)) {
            require_accountant(tx, this.env()).await?;
        }
        sup.call(tx, this.as_records(), (vals,)).await
    }

    #[constrains("property_account_receivable_id", "property_account_payable_id")]
    async fn _check_control_accounts(
        this: &RecordSet<ResPartner>,
        tx: &mut Transaction,
    ) -> Result<()> {
        let ids = this.ids().into_iter().collect();
        for wanted in ["asset_receivable", "liability_payable"] {
            load(tx, this.env(), &ids, wanted).await?;
        }
        Ok(())
    }
}

const CONTROL_FIELDS: [&str; 2] = [
    "property_account_receivable_id",
    "property_account_payable_id",
];

async fn require_accountant(tx: &mut Transaction, env: &Env) -> Result<()> {
    if !env.su() && !tx.has_group(env, "account.group_account_user").await? {
        return Err(Error::access(
            "Only accounting users may change a counterparty settlement account.",
        ));
    }
    Ok(())
}

/// Resolve all overrides in one company together. An absent property leaves the company default in charge.
pub(crate) async fn load(
    tx: &mut Transaction,
    env: &Env,
    partners: &BTreeSet<i64>,
    wanted: &str,
) -> Result<BTreeMap<i64, i64>> {
    let field = match wanted {
        "asset_receivable" => "property_account_receivable_id",
        "liability_payable" => "property_account_payable_id",
        _ => {
            return Err(Error::invariant(
                "Unexpected counterparty control account type.",
            ));
        }
    };
    let records = env
        .records("res.partner")?
        .browse(partners.iter().copied())?;
    let mut overrides = BTreeMap::new();
    for (partner, value) in records
        .ids()
        .into_iter()
        .zip(records.cells(tx, field).await?)
    {
        if let Some(account) = crate::moves::id_cell(Some(&value), field)? {
            overrides.insert(partner, account);
        }
    }
    if !overrides.is_empty() {
        let ids: BTreeSet<_> = overrides.values().copied().collect();
        let company = env
            .company()?
            .ok_or_else(|| Error::validation("Select a company to set a control account."))?
            .get();
        let path = env
            .records("res.company")?
            .browse([company])?
            .cell(tx, "parent_path")
            .await?;
        let parent_path = match &path {
            Cell::Str(s) => Some(s.as_ref()),
            Cell::Null => None,
            _ => return Err(Error::invariant("Invalid company parent path.")),
        };
        let companies = crate::invoice::company_with_parents(company, parent_path)?;
        let accessible = env
            .records("account.account")?
            .search(
                tx,
                &Domain::and([
                    Domain::condition("id", Operator::In, ids.iter().copied().collect::<Vec<_>>())?,
                    Domain::condition("account_type", Operator::Eq, wanted)?,
                    Domain::condition("company_ids", Operator::In, companies)?,
                ]),
            )
            .await?;
        if accessible.len() != ids.len() {
            return Err(Error::validation(format!(
                "Choose a {wanted} account available to this company."
            )));
        }
    }
    Ok(overrides)
}
