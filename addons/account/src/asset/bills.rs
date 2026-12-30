// SPDX-License-Identifier: MIT OR Apache-2.0
//! A fixed-asset account can opt into one draft asset per posted vendor bill debit.
use super::{class_values, db};
use crate::moves::post::strip_default_context;
use erp_sdk::Operation;
use erp_sdk::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// Read the company-specific class once per account. Recheck it at posting because
/// a class can be archived or moved to another account after configuration.
pub(crate) async fn templates(
    tx: &mut Transaction,
    accounts: &Records,
) -> Result<BTreeMap<i64, RawVals>> {
    let mut configured = BTreeMap::new();
    for (account, class) in accounts
        .ids()
        .into_iter()
        .zip(accounts.cells(tx, "bill_asset_category_id").await?)
    {
        if let Some(class) = crate::moves::id_cell(Some(&class), "bill_asset_category_id")? {
            configured.insert(account, class);
        }
    }
    if configured.is_empty() {
        return Ok(BTreeMap::new());
    }
    crate::require_feature(tx, crate::ASSET_CIP_GROUP).await?;
    let env = accounts.env();
    let company = env
        .company_id()?
        .ok_or_else(|| Error::user("Choose a company for the bill asset class."))?;
    let classes = env
        .records("account.asset.category")?
        .browse(configured.values().copied())?;
    let mut values = BTreeMap::new();
    for class in classes.iter() {
        let account = class.related(tx, "account_asset_id").await?.int()?;
        if configured.get(&account) != Some(&class.int()?)
            || class.cell(tx, "company_id").await? != Cell::Id(company)
            || class.cell(tx, "active").await? != Cell::Bool(true)
            || class.cell(tx, "asset_type").await? != Cell::Str("normal".into())
        {
            return Err(Error::validation(
                "Choose an active fixed asset class for this account and company.",
            ));
        }
        values.insert(
            account,
            class_values(tx, &class)
                .await?
                .set_cell("company_id", Cell::Id(company))
                .set_cell("category_id", Cell::Id(class.int()?))
                .set_cell("depreciate_at_period_end", Cell::Bool(true))
                .set_cell("state", Cell::Str("draft".into())),
        );
    }
    if values.len() != configured.len() {
        return Err(Error::validation(
            "Each bill asset class must use its own fixed asset account.",
        ));
    }
    Ok(values)
}

/// The posting savepoint holds the headers until the assets and their source links exist.
/// Use the posted company-currency debit, not the unit price or foreign amount.
pub(crate) async fn create_drafts(tx: &mut Transaction, env: &Env, bills: &[i64]) -> Result<()> {
    let rows = tx
        .query(
            "SELECT l.company_id::bigint, l.account_id::bigint, l.id::bigint, \
                COALESCE(NULLIF(btrim(l.name),''),m.name), l.balance, m.date \
         FROM account_move_line l JOIN account_move m ON m.id=l.move_id \
         JOIN account_account a ON a.id=l.account_id \
         WHERE l.move_id=ANY($1::bigint[]) AND a.account_type='asset_fixed' \
           AND l.display_type='product' AND l.balance>0 AND l.asset_id IS NULL \
           AND l.analytic_reversal_line_id IS NULL AND NOT EXISTS ( \
             SELECT 1 FROM account_asset_acquisition_item s WHERE s.line_id=l.id) \
         ORDER BY l.company_id, l.id",
            &[&bills],
        )
        .await?;
    let mut batches = BTreeMap::<i64, Vec<_>>::new();
    for row in &rows {
        let account: i64 = row.try_get(1).map_err(db)?;
        let line: i64 = row.try_get(2).map_err(db)?;
        let name: String = row.try_get(3).map_err(db)?;
        let amount: Decimal = row.try_get(4).map_err(db)?;
        let date: Date = row.try_get(5).map_err(db)?;
        batches
            .entry(row.try_get(0).map_err(db)?)
            .or_default()
            .push((account, line, name, amount, date));
    }
    for (company, lines) in batches {
        let env = strip_default_context(env)
            .with_company(company)?
            .without_default_overrides();
        let accounts = env
            .records("account.account")?
            .browse(lines.iter().map(|r| r.0).collect::<BTreeSet<_>>())?;
        let configured = templates(tx, &accounts).await?;
        let mut drafts = Vec::new();
        let mut sources = Vec::new();
        for (account, line, name, amount, date) in lines {
            if let Some(template) = configured.get(&account) {
                drafts.push(
                    template
                        .clone()
                        .set_cell("name", Cell::Str(name.into()))
                        .set_cell("acquisition_date", Cell::Date(date))
                        .set_cell("original_value", Cell::Decimal(amount)),
                );
                sources.push(line);
            }
        }
        if sources.is_empty() {
            continue;
        }
        env.records("account.move.line")?
            .browse(sources.iter().copied())?
            .check_access(tx, Operation::Read)
            .await?;
        let assets = env.records("account.asset")?.create(tx, drafts).await?;
        let ids = assets.ids();
        if ids.len() != sources.len() {
            return Err(Error::invariant(
                "Missing draft assets for vendor bill items.",
            ));
        }
        // Like an adopted board, only the engine may link original acquisition items.
        // These links also prevent the source bill being reset while the assets exist.
        tx.execute(
            "INSERT INTO account_asset_acquisition_item(asset_id,line_id) \
                    SELECT * FROM unnest($1::bigint[],$2::bigint[])",
            &[&ids, &sources],
        )
        .await?;
        tx.invalidate_records(&assets, Some(&["acquisition_line_ids"]))
            .await?;
    }
    Ok(())
}
