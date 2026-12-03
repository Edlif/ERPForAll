// SPDX-License-Identifier: MIT OR Apache-2.0
//! Company forms for the dated posting and valuation roles shared with chart activation.
use erp_sdk::prelude::*;

use crate::mapping::{CompanyDefault, DefaultRole, ResolutionDate};

pub(crate) const FIELD: &str = "account_stock_valuation_id";
pub(crate) const ROLE_FIELDS: [&str; 3] = [FIELD, "income_account_id", "expense_account_id"];

#[extend(ResCompany, addon = "account")]
struct CompanyValuation {
    #[field(
        many2one,
        comodel = "account.account",
        compute = "_compute_product_defaults",
        inverse = "_inverse_income_account",
        compute_sudo = false,
        groups = "account.group_account_readonly",
        copy = false,
        string = "Default product income account"
    )]
    pub income_account_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.account",
        compute = "_compute_product_defaults",
        inverse = "_inverse_expense_account",
        compute_sudo = false,
        groups = "account.group_account_readonly",
        copy = false,
        string = "Default product expense account"
    )]
    pub expense_account_id: Option<RecId>,
    /// Company-level fallback for stock valuation. Its dated relation is the source of truth.
    #[field(
        many2one,
        comodel = "account.account",
        compute = "_compute_stock_valuation_account",
        inverse = "_inverse_stock_valuation_account",
        search_method = "_search_stock_valuation_account",
        compute_sudo = false,
        groups = "account.group_account_readonly",
        copy = false,
        string = "Stock valuation account"
    )]
    pub account_stock_valuation_id: Option<RecId>,
}

#[methods(ResCompany, addon = "account")]
impl CompanyValuation {
    #[compute(depends = ["tz"], depends_context = ["uid", "allowed_company_ids"])]
    async fn _compute_product_defaults(
        this: &RecordSet<ResCompany>,
        tx: &mut Transaction,
        out: &mut Assign<'_, ResCompany>,
    ) -> Result<()> {
        for (index, id) in this.rec_ids().iter().enumerate() {
            let income = current(tx, this.env(), *id, DefaultRole::Income).await?;
            let expense = current(tx, this.env(), *id, DefaultRole::Expense).await?;
            out.set(index, CompanyValuation::INCOME_ACCOUNT_ID, income)?;
            out.set(index, CompanyValuation::EXPENSE_ACCOUNT_ID, expense)?;
        }
        Ok(())
    }

    #[method]
    async fn _inverse_income_account(
        this: &RecordSet<ResCompany>,
        tx: &mut Transaction,
    ) -> Result<()> {
        set_role(
            this.as_records(),
            tx,
            "income_account_id",
            DefaultRole::Income,
        )
        .await
    }

    #[method]
    async fn _inverse_expense_account(
        this: &RecordSet<ResCompany>,
        tx: &mut Transaction,
    ) -> Result<()> {
        set_role(
            this.as_records(),
            tx,
            "expense_account_id",
            DefaultRole::Expense,
        )
        .await
    }

    #[compute(depends = ["tz"], depends_context = ["uid", "allowed_company_ids"])]
    async fn _compute_stock_valuation_account(
        this: &RecordSet<ResCompany>,
        tx: &mut Transaction,
        out: &mut Assign<'_, ResCompany>,
    ) -> Result<()> {
        for (index, id) in this.rec_ids().iter().enumerate() {
            let account = current(tx, this.env(), *id, DefaultRole::StockValuation).await?;
            out.set(index, CompanyValuation::ACCOUNT_STOCK_VALUATION_ID, account)?;
        }
        Ok(())
    }

    #[method]
    async fn _inverse_stock_valuation_account(
        this: &RecordSet<ResCompany>,
        tx: &mut Transaction,
    ) -> Result<()> {
        set_role(this.as_records(), tx, FIELD, DefaultRole::StockValuation).await
    }

    #[search_method]
    fn _search_stock_valuation_account(
        _req: &FieldSearchRequest<'_>,
        _ctx: &mut FieldSearchContext<'_>,
    ) -> Result<Domain> {
        Err(Error::user(
            "Searching account_stock_valuation_id needs a later release.",
        ))
    }
}

async fn current(
    tx: &mut Transaction,
    env: &Env,
    row: RecId,
    role: DefaultRole,
) -> Result<Option<RecId>> {
    let Some(company) = row.as_real().or(row.origin()) else {
        return Ok(None);
    };
    CompanyDefault::new(company.get(), role)?
        .resolve_as(tx, env, ResolutionDate::Current)
        .await?
        .map(|id| {
            RecId::from_real(id)
                .ok_or_else(|| Error::invariant("Invalid company default account ID."))
        })
        .transpose()
}

async fn set_role(
    records: &Records,
    tx: &mut Transaction,
    field: &str,
    role: DefaultRole,
) -> Result<()> {
    // Company generation rows are locked until commit. Acquire them in the same
    // order for concurrent batch writes, regardless of the caller's ID order.
    let mut ids = records.ids();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        let account = records.browse([id])?.cell(tx, field).await?;
        let account = match account {
            Cell::Id(id) => Some(id),
            Cell::Null => None,
            _ => {
                return Err(Error::validation(
                    "Save the posting account before selecting it.",
                ));
            }
        };
        CompanyDefault::new(id, role)?
            .set_as(tx, records.env(), account)
            .await?;
    }
    Ok(())
}
