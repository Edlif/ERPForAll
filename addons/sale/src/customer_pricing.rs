// SPDX-License-Identifier: MIT OR Apache-2.0
//! Quote the commercial customer's effective price in the order's company.

use crate::order::{given, given_id};
use erp_sdk::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

async fn prices(
    tx: &mut Transaction,
    env: &Env,
    company: i64,
    partners: &BTreeSet<i64>,
) -> Result<BTreeMap<i64, Cell>> {
    let scope = env.with_company(company)?;
    let contacts = scope
        .records("res.partner")?
        .browse(partners.iter().copied())?;
    let owners = contacts.cells(tx, "commercial_partner_id").await?;
    let mut by_contact = Vec::with_capacity(contacts.len());
    let mut unique = BTreeSet::new();
    for (contact, owner) in contacts.ids().into_iter().zip(owners) {
        let owner = match owner {
            Cell::Id(id) => id,
            Cell::Null => contact,
            _ => return Err(Error::invariant("Invalid commercial partner identity.")),
        };
        unique.insert(owner);
        by_contact.push((contact, owner));
    }
    let commercial = scope.records("res.partner")?.browse(unique)?;
    let overrides: BTreeMap<_, _> = commercial
        .ids()
        .into_iter()
        .zip(commercial.cells(tx, "property_product_pricelist").await?)
        .collect();
    let mut requested = BTreeSet::new();
    for value in overrides.values() {
        if let Cell::Id(id) = value {
            requested.insert(*id);
        }
    }
    erp_addon_product::check_customer_pricelists(tx, env, company, &requested).await?;
    by_contact
        .into_iter()
        .map(|(partner, owner)| {
            let value = overrides
                .get(&owner)
                .ok_or_else(|| Error::invariant("Missing commercial customer pricing."))?;
            Ok((partner, value.clone()))
        })
        .collect()
}

pub(crate) async fn fill_new(tx: &mut Transaction, env: &Env, rows: &mut [RawVals]) -> Result<()> {
    let mut groups: BTreeMap<i64, Vec<(usize, i64)>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        if !given(env, row, "pricelist_id")
            && let Some(partner) = given_id(env, row, "partner_id")?
            && let Some(company) = given_id(env, row, "company_id")?
        {
            groups
                .entry(company.get())
                .or_default()
                .push((index, partner.get()));
        }
    }
    if groups.is_empty()
        || !crate::settings::read_bool(tx, crate::settings::GROUP_PRICELIST).await?
    {
        return Ok(());
    }
    for (company, group) in groups {
        let partner_ids = group.iter().map(|(_, p)| *p).collect();
        let defaults = prices(tx, env, company, &partner_ids).await?;
        for (index, partner) in group {
            if let Some(value @ Cell::Id(_)) = defaults.get(&partner) {
                rows[index].insert("pricelist_id".into(), value.clone());
            }
        }
    }
    Ok(())
}

pub(crate) async fn preview(tx: &mut Transaction, order: &Records) -> Result<OnchangeResult> {
    if !order.origin().is_empty()
        || !matches!(
            order.cell(tx, "pricelist_id").await?,
            Cell::Null | Cell::Bool(false)
        )
        || order.env().context().contains("default_pricelist_id")
        || !crate::settings::read_bool(tx, crate::settings::GROUP_PRICELIST).await?
    {
        return Ok(OnchangeResult::none());
    }
    if let (Cell::Id(company), Cell::Id(partner)) = (
        order.cell(tx, "company_id").await?,
        order.cell(tx, "partner_id").await?,
    ) && let Some(value @ Cell::Id(_)) =
        prices(tx, order.env(), company, &BTreeSet::from([partner]))
            .await?
            .remove(&partner)
    {
        order
            .write_base(tx, RawVals::new().set_cell("pricelist_id", value))
            .await?;
    }
    Ok(OnchangeResult::none())
}
