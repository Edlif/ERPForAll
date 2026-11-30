// SPDX-License-Identifier: MIT OR Apache-2.0
//! Posted expense shares, including the unsplit amount of an unassigned journal item.
use erp_sdk::prelude::*;

#[model(name = "hr.expense.posting.share", description = "Posted expense allocation",
    rec_name = "dimensions", order = "date desc, id desc",
    company_access = direct(field="company_id", branch="exact", empty="deny", parent="posting_id"),
    constraints=[("_posting_fact", "UNIQUE NULLS NOT DISTINCT (posting_id, fact_id)", "An expense includes each posted analytic share once.")])]
pub struct PostingShare {
    #[field(
        many2one,
        comodel = "hr.expense.posting",
        required,
        ondelete = "cascade",
        readonly,
        string = "Posted expense item"
    )]
    pub posting_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.analytic.line",
        ondelete = "restrict",
        readonly,
        string = "Analytic item"
    )]
    pub fact_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.company",
        required,
        ondelete = "restrict",
        readonly
    )]
    pub company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.currency",
        related = "company_id.currency_id",
        readonly
    )]
    pub currency_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "hr.expense",
        required,
        ondelete = "restrict",
        readonly,
        string = "Expense"
    )]
    pub expense_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "hr.expense.category",
        ondelete = "restrict",
        readonly,
        string = "Category"
    )]
    pub category_id: Option<RecId>,
    #[field(date, required, index = true, readonly, string = "Accounting date")]
    pub date: Option<Date>,
    #[field(char, required, readonly, string = "Analytic dimensions")]
    pub dimensions: Option<Arc<str>>,
    #[field(
        monetary,
        currency_field = "currency_id",
        readonly,
        string = "Posted expense"
    )]
    pub actual: Decimal,
}

/// Read the final posted, currency-rounded amounts including original rounding on a reversal.
/// A journal item without a distribution contributes once, so category totals always reconcile.
pub(crate) async fn publish(tx: &mut Transaction, postings: Option<&[i64]>) -> Result<()> {
    tx.flush().await?;
    tx.execute(
        "INSERT INTO hr_expense_posting_share
               (posting_id, fact_id, company_id, expense_id, category_id, date, dimensions, actual)
         SELECT p.id, f.id, p.company_id, p.expense_id, p.category_id, p.date,
                COALESCE(d.labels, legacy.name, 'Unassigned'), COALESCE(-f.amount, p.actual)
           FROM hr_expense_posting p
           LEFT JOIN account_analytic_line f ON f.move_line_id=p.item_id AND f.company_id=p.company_id
           LEFT JOIN account_analytic_account legacy ON legacy.id=f.account_id AND legacy.company_id=p.company_id
           LEFT JOIN LATERAL (
               SELECT string_agg(concat_ws(' · ', COALESCE(plan.name->>'en_US',plan.id::text), a.name), ' / ' ORDER BY plan.id) AS labels
                 FROM account_analytic_line_dimension v
                 JOIN account_analytic_plan plan ON plan.id=v.plan_id
                 JOIN account_analytic_account a ON a.id=v.account_id AND a.company_id=p.company_id
                WHERE v.line_id=f.id AND v.company_id=p.company_id
           ) d ON true
          WHERE ($1::int8[] IS NULL OR p.id=ANY($1))
         ON CONFLICT (posting_id, fact_id) DO NOTHING",
        &[&postings],
    ).await?;
    tx.invalidate_model("hr.expense.posting.share", None).await
}

/// Report fields are validated after every XML record. Point the existing built-in
/// expression and its group at their new model together before data is replayed.
#[erp_sdk::migration(addon = "hr_expense", version = "1.1", stage = pre)]
async fn prepare_posted_report(
    tx: &mut Transaction,
    _from: &erp_sdk::migrations::SemverVersion,
) -> Result<()> {
    tx.execute("UPDATE reporting_report_line AS l SET groupby='category_id'
        FROM ir_model_data d WHERE d.module='hr_expense' AND d.name='spend_posted'
        AND d.model='reporting.report.line' AND d.res_id=l.id AND l.groupby='category_id,center_id'", &[]).await?;
    tx.execute("UPDATE reporting_report_expression AS e SET model='hr.expense.posting.share'
        FROM ir_model_data d WHERE d.module='hr_expense' AND d.name='spend_posted_actual'
        AND d.model='reporting.report.expression' AND d.res_id=e.id AND e.model='hr.expense.posting'", &[]).await?;
    Ok(())
}

#[erp_sdk::migration(addon = "hr_expense", version = "1.1", stage = post)]
async fn backfill_posted_shares(
    tx: &mut Transaction,
    _from: &erp_sdk::migrations::SemverVersion,
) -> Result<()> {
    publish(tx, None).await
}
