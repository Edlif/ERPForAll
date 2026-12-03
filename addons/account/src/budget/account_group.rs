// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reusable G/L account scopes for budget control.
use super::db;
use erp_sdk::Operation;
use erp_sdk::prelude::*;

/// A company's G/L accounts that consume one budget line's allocation.
#[model(
    name = "account.budget.account.group", description = "Budget Account Group",
    inherit = [crate::feature_gates::AccountingFeatureMixin],
    check_company_auto = true,
    company_access = direct(field = "company_id", branch = "exact", empty = "deny")
)]
pub struct BudgetAccountGroup {
    /// Label shown when choosing the scope of a budget.
    #[field(char, required = true)]
    pub name: Option<Arc<str>>,
    /// Company whose budget uses this chart of accounts.
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "restrict",
        index = true
    )]
    pub company_id: Option<RecId>,
    /// Accounts sharing the allocation.
    #[field(
        many2many,
        comodel = "account.account",
        relation = "account_budget_group_member",
        column1 = "group_id",
        column2 = "account_id",
        check_company = true,
        ondelete = "restrict",
        string = "G/L Accounts"
    )]
    pub account_ids: Vec<RecId>,
}

#[methods(BudgetAccountGroup, addon = "account")]
impl BudgetAccountGroup {
    #[method(override)]
    async fn default_get(
        this: &RecordSet<BudgetAccountGroup>,
        tx: &mut Transaction,
        fields: Vec<String>,
        sup: Super,
    ) -> Result<erp_sdk::ValueMap> {
        let needs_company = fields.iter().any(|field| field == "company_id");
        let mut values: erp_sdk::ValueMap = sup.call(tx, this.as_records(), (fields,)).await?;
        if needs_company
            && !values.contains_key("company_id")
            && let Some(company) = this.env().company_id()?
        {
            values.insert("company_id".into(), Value::Int(company));
        }
        Ok(values)
    }

    #[constrains("company_id", "account_ids")]
    async fn _check_accounts(
        this: &RecordSet<BudgetAccountGroup>,
        tx: &mut Transaction,
    ) -> Result<()> {
        tx.flush_model(this.as_records().model_id()).await?;
        if !tx
            .query(
                "SELECT 1 FROM account_budget_account_group g WHERE g.id=ANY($1) AND NOT EXISTS
            (SELECT 1 FROM account_budget_group_member m WHERE m.group_id=g.id) LIMIT 1",
                &[&this.ids()],
            )
            .await?
            .is_empty()
        {
            return Err(Error::validation(
                "Choose at least one G/L account for the budget account group.",
            ));
        }
        check_companies(tx, &this.ids(), &[]).await
    }

    #[method(override)]
    async fn write(
        this: &RecordSet<BudgetAccountGroup>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        let groups = this.as_records();
        if !vals.contains("company_id")
            && !vals.contains("account_ids")
            && vals.commands("account_ids").is_none()
        {
            return sup.call(tx, groups, (vals,)).await;
        }
        groups.check_access(tx, Operation::Write).await?;
        tx.savepoint(async |tx| {
            groups.lock_for_update(tx, true).await?;
            let ids = groups.ids();
            let before = used_scopes(tx, &ids).await?;
            let _: () = sup.call(tx, groups, (vals,)).await?;
            tx.flush_model(groups.model_id()).await?;
            if !before.is_empty() && before != used_scopes(tx, &ids).await? {
                return Err(Error::validation("A budget line already uses this account group. Choose a new group to change its G/L scope."));
            }
            Ok(())
        }).await
    }
}

async fn used_scopes(tx: &mut Transaction, groups: &[i64]) -> Result<Vec<(i64, i64, Vec<i64>)>> {
    let rows = tx
        .query(
            "SELECT g.id::bigint, g.company_id::bigint, ARRAY(
             SELECT m.account_id::bigint FROM account_budget_group_member m
             WHERE m.group_id = g.id ORDER BY m.account_id)
         FROM account_budget_account_group g
         WHERE g.id = ANY($1) AND EXISTS (
             SELECT 1 FROM account_budget_line l WHERE l.account_group_id = g.id)
         ORDER BY g.id",
            &[&groups],
        )
        .await?;
    rows.iter()
        .map(|row| {
            Ok((
                row.try_get(0).map_err(db)?,
                row.try_get(1).map_err(db)?,
                row.try_get(2).map_err(db)?,
            ))
        })
        .collect()
}

/// A line binding and a concurrent membership edit must serialize even under repeatable read.
/// A row version is needed here: a foreign key's key-share lock alone permits the stale edit.
pub(super) async fn bind(tx: &mut Transaction, lines: &[i64]) -> Result<()> {
    let bound = tx
        .query(
            "SELECT DISTINCT g.id::bigint, g.company_id = b.company_id
         FROM account_budget_line l
         JOIN account_budget b ON b.id = l.budget_id
         JOIN account_budget_account_group g ON g.id = l.account_group_id
         WHERE l.id = ANY($1)",
            &[&lines],
        )
        .await?;
    let mut groups = Vec::with_capacity(bound.len());
    for row in bound {
        if !row.try_get::<_, bool>(1).map_err(db)? {
            return Err(Error::validation(
                "Choose a budget account group from the budget's company.",
            ));
        }
        groups.push(row.try_get::<_, i64>(0).map_err(db)?);
    }
    if !groups.is_empty() {
        // The company on the parent budget may also be edited while the budget is in draft.
        tx.execute(
            "UPDATE account_budget b SET company_id = b.company_id WHERE id IN (
               SELECT id FROM account_budget WHERE id IN (
                 SELECT budget_id FROM account_budget_line WHERE id = ANY($1) AND account_group_id IS NOT NULL)
               ORDER BY id FOR UPDATE)",
            &[&lines],
        ).await?;
        tx.execute(
            "UPDATE account_budget_account_group g SET company_id = g.company_id WHERE id IN (
                SELECT id FROM account_budget_account_group WHERE id = ANY($1) ORDER BY id FOR UPDATE)",
            &[&groups],
        ).await?;
    }
    Ok(())
}

/// Also called from the chart side when the companies of a member account change.
pub(crate) async fn check_companies(
    tx: &mut Transaction,
    groups: &[i64],
    accounts: &[i64],
) -> Result<()> {
    if !groups.is_empty() {
        // A simultaneous edit to a member's chart must observe its new group or retry.
        tx.execute(
            "UPDATE account_account a SET write_date = a.write_date WHERE id IN (
               SELECT id FROM account_account WHERE id IN (
                 SELECT account_id FROM account_budget_group_member WHERE group_id = ANY($1))
               ORDER BY id FOR UPDATE)",
            &[&groups],
        )
        .await?;
    }
    let invalid = tx.query("SELECT 1 FROM account_budget_group_member m
        JOIN account_budget_account_group g ON g.id=m.group_id JOIN res_company c ON c.id=g.company_id
        WHERE (m.group_id=ANY($1) OR m.account_id=ANY($2)) AND NOT EXISTS (
            SELECT 1 FROM account_account_res_company_rel r JOIN res_company owner ON owner.id=r.res_company_id
            WHERE r.account_account_id=m.account_id AND (owner.id=c.id OR starts_with(c.parent_path,owner.parent_path))) LIMIT 1",
        &[&groups, &accounts],
    ).await?;
    if !invalid.is_empty() {
        return Err(Error::validation(
            "Budget account group members must belong to the company's chart of accounts.",
        ));
    }
    Ok(())
}
