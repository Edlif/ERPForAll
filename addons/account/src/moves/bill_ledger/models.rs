// SPDX-License-Identifier: MIT OR Apache-2.0
//! Ledger dimension snapshots. The ORM exposes reads; only posting can insert rows.
use erp_addon_analytic::AccountAnalyticAccount;
use erp_sdk::prelude::*;

#[model(name="account.dimension.set", description="Posted Dimension Set", order="name,id",
    company_access=direct(field="company_id",branch="exact",empty="deny"),
    constraints=[("_company_key","UNIQUE (company_id,key)","A dimension combination already exists in this company.")])]
pub struct LedgerDimensionSet {
    #[field(
        many2one,
        comodel = "res.company",
        required,
        ondelete = "restrict",
        string = "Company"
    )]
    pub company_id: Option<RecId>,
    #[field(char, required, string = "Combination")]
    pub name: Option<Arc<str>>,
    #[field(text, required, string = "Canonical Dimension Key")]
    pub key: Option<Arc<str>>,
    #[field(
        one2many,
        comodel = "account.dimension.member",
        inverse_name = "set_id",
        readonly,
        string = "Dimensions"
    )]
    pub member_ids: Vec<RecId>,
}

#[model(name="account.dimension.member", description="Posted Dimension Value", order="set_id,plan_id,id",
    company_access=direct(field="company_id",branch="exact",empty="deny"),
    constraints=[("_set_plan","UNIQUE (set_id,plan_id)","A set has one value per dimension.")],
    indexes=[("_by_value","(company_id,plan_id,account_id,set_id)")])]
pub struct LedgerDimensionMember {
    #[field(
        many2one,
        comodel = "account.dimension.set",
        required,
        ondelete = "restrict",
        string = "Dimension Set"
    )]
    pub set_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.company",
        required,
        ondelete = "restrict",
        string = "Company"
    )]
    pub company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.analytic.plan",
        required,
        ondelete = "restrict",
        string = "Dimension"
    )]
    pub plan_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.analytic.account",
        required,
        ondelete = "restrict",
        string = "Dimension Value"
    )]
    pub account_id: Option<RecId>,
}

macro_rules! immutable {
    ($model:ident) => {
        #[methods($model, addon = "account")]
        impl $model {
            #[method(override)]
            async fn create(
                _this: &RecordSet<$model>,
                _tx: &mut Transaction,
                _vals: Vec<RawVals>,
                _sup: Super,
            ) -> Result<Records> {
                Err(Error::access(
                    "Dimension sets are recorded by the posting workflow.",
                ))
            }
            #[method(override)]
            async fn write(
                _this: &RecordSet<$model>,
                _tx: &mut Transaction,
                _vals: RawVals,
                _sup: Super,
            ) -> Result<()> {
                Err(Error::access("Posted dimension sets are immutable."))
            }
            #[method(override)]
            async fn unlink(
                _this: &RecordSet<$model>,
                _tx: &mut Transaction,
                _sup: Super,
            ) -> Result<()> {
                Err(Error::access("Posted dimension sets are immutable."))
            }
        }
    };
}
immutable!(LedgerDimensionSet);
immutable!(LedgerDimensionMember);

/// A historical GL dimension must remain within the plan and company recorded at posting,
/// including assignments whose company-currency share rounded to zero.
#[extend(AccountAnalyticAccount, addon = "account")]
struct LedgerDimensionIdentity {}

#[methods(AccountAnalyticAccount, addon = "account")]
impl LedgerDimensionIdentity {
    #[constrains("plan_id", "company_id")]
    async fn _check_posted_dimension_identity(
        this: &RecordSet<AccountAnalyticAccount>,
        tx: &mut Transaction,
    ) -> Result<()> {
        let conflict=tx.query("SELECT 1 FROM account_dimension_member d JOIN account_analytic_account a ON a.id=d.account_id
            WHERE a.id=ANY($1::int8[]) AND (d.company_id IS DISTINCT FROM a.company_id OR d.plan_id IS DISTINCT FROM a.plan_id) LIMIT 1",
            &[&this.ids()]).await?;
        if conflict.is_empty() {
            Ok(())
        } else {
            Err(Error::validation(
                "A posted ledger dimension value keeps its original company and dimension.",
            ))
        }
    }
}
