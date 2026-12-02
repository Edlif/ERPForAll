// SPDX-License-Identifier: MIT OR Apache-2.0
//! Resolve one configuration against a server-issued catalog. Promotion eligibility belongs to
//! the parent. Inventory, tax, invoices and refunds use its resolved, allocated merchandise.
use crate::{pricing, wire::*};
use erp_sdk::{
    prelude::*,
    serde_json::{Value as J, json},
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn selection(input: &J) -> Result<BTreeMap<i64, i64>> {
    object(input, &["version", "slots"])?;
    if input["version"] != 1 {
        return Err(invalid("Unsupported POS bundle selection version."));
    }
    let mut selected = BTreeMap::new();
    for row in array(&input["slots"], 64)? {
        object(row, &["slot_id", "product_id"])?;
        if selected
            .insert(id(&row["slot_id"])?, id(&row["product_id"])?)
            .is_some()
        {
            return Err(invalid("Select each bundle slot exactly once."));
        }
    }
    if selected.is_empty() {
        return Err(invalid("Choose the bundle contents first."));
    }
    Ok(selected)
}

fn mul(a: Decimal, b: Decimal) -> Result<Decimal> {
    a.checked_mul(b)
        .ok_or_else(|| invalid("Bundle quantity or amount is too large."))
}
fn div(a: Decimal, b: Decimal) -> Result<Decimal> {
    a.checked_div(b)
        .ok_or_else(|| invalid("Invalid bundle allocation divisor."))
}

pub(crate) struct Configured {
    pub unit: Decimal,
    parts: Vec<(J, Decimal, Decimal)>,
    group: J,
    stock: bool,
}

pub(crate) fn configure(parent: &J, cart: &J, parent_unit: Decimal) -> Result<Option<Configured>> {
    if let Some(reason) = parent["bundle_unavailable"].as_str() {
        return Err(invalid(format!("Bundle unavailable: {reason}")));
    }
    let Some(def) = parent.get("bundle") else {
        if cart.get("bundle").is_some() {
            return Err(invalid(
                "The selected product has no bundle configuration in this catalog.",
            ));
        }
        return Ok(None);
    };
    let q = positive(&cart["qty"])?;
    if !q.fract().is_zero() {
        return Err(invalid("Sell whole quantities of a packaged product."));
    }
    if def["mode"] == "stock" && def["tracking_required"] == true {
        return Err(invalid(
            "This packaged SKU requires lot or serial selection before sale.",
        ));
    }
    let mut choices = selection(&cart["bundle"])?;
    let mut parts = Vec::new();
    let mut extra = Decimal::ZERO;
    let mut base = Decimal::ZERO;
    let mut contents = Vec::new();
    let stock = def["mode"] == "stock";
    for slot in array(&def["slots"], 64)? {
        let chosen = choices
            .remove(&id(&slot["id"])?)
            .ok_or_else(|| invalid("A required bundle slot is missing."))?;
        let option = array(&slot["options"], 256)?
            .iter()
            .find(|v| v["product_id"] == chosen)
            .ok_or_else(|| invalid("That product is not an allowed option for the bundle."))?;
        let units = positive(&slot["qty"])?;
        let qty = mul(units, q)?;
        let item = &option["item"];
        if !stock && item["tracking_required"] == true {
            return Err(invalid(format!(
                "{} requires lot or serial selection and cannot be fulfilled by this register.",
                item["name"].as_str().unwrap_or("A component")
            )));
        }
        let price = pricing::frozen_unit(item, qty)?;
        let weight = decimal(&option["weight"])?;
        base = add(base, mul(price, units)?)?;
        extra = add(extra, mul(decimal(&option["extra"])?, units)?)?;
        contents.push(
            json!({"slot_id":slot["id"],"product_id":chosen,"name":item["name"],"qty":slot["qty"]}),
        );
        parts.push((
            item.clone(),
            units,
            mul(if weight.is_zero() { price } else { weight }, units)?,
        ));
    }
    if !choices.is_empty() {
        return Err(invalid("Unknown bundle slot."));
    }
    let unit = add(
        if def["pricing"] == "components" {
            base
        } else {
            parent_unit
        },
        extra,
    )?;
    let group = json!({"key":cart["key"],"product_id":parent["product_id"],"name":parent["name"],"qty":cart["qty"],
        "unit_price":unit.to_string(),"returns":def["returns"],"mode":def["mode"],"version":def["version"],"contents":contents});
    Ok(Some(Configured {
        unit,
        parts,
        group,
        stock,
    }))
}

pub(crate) struct Posting {
    pub item: J,
    pub key: J,
    pub qty: Decimal,
    pub unit: Decimal,
    pub net: Decimal,
    pub discount: Decimal,
    pub group: Option<J>,
}

impl Configured {
    pub fn posting_count(&self) -> usize {
        if self.stock { 1 } else { self.parts.len() }
    }

    pub async fn postings(
        &self,
        product: &Records,
        tx: &mut Transaction,
        parent: &J,
        net: Decimal,
        discount: Decimal,
        rounding: Decimal,
    ) -> Result<Vec<Posting>> {
        let q = positive(&self.group["qty"])?;
        if self.stock {
            return Ok(vec![Posting {
                item: parent.clone(),
                key: self.group["key"].clone(),
                qty: q,
                unit: self.unit,
                net,
                discount,
                group: Some(self.group.clone()),
            }]);
        }
        let weights: Vec<_> = self.parts.iter().map(|(_, _, w)| *w).collect();
        let paid: Vec<Decimal> = product
            .call(tx, "_bundle_allocate_v1", (net, weights.clone(), rounding))
            .await?;
        let discounts: Vec<Decimal> = product
            .call(tx, "_bundle_allocate_v1", (discount, weights, rounding))
            .await?;
        let mut rows = Vec::with_capacity(self.parts.len());
        for (idx, (item, units, _)) in self.parts.iter().enumerate() {
            let mut group = self.group.clone();
            group["units_per_bundle"] = json!(units.to_string());
            let qty = mul(q, *units)?;
            rows.push(Posting {
                item: item.clone(),
                key: json!(format!("kit:{}:{idx}", key(&group["key"])?)),
                qty,
                unit: div(add(paid[idx], discounts[idx])?, qty)?,
                net: paid[idx],
                discount: discounts[idx],
                group: Some(group),
            });
        }
        Ok(rows)
    }
}

/// Check the whole cart: the same SKU may occur in several slots, kits, gifts or loose lines.
pub(crate) fn availability(lines: &[J]) -> Result<()> {
    let mut demand = BTreeMap::new();
    let mut free = BTreeMap::new();
    for line in lines {
        let pid = id(&line["product_id"])?;
        let need = demand.entry(pid).or_insert(Decimal::ZERO);
        *need = add(*need, positive(&line["qty"])?)?;
        if let Some(value) = line.get("bundle_free_qty") {
            free.insert(
                pid,
                (
                    decimal(value)?,
                    line["name"].as_str().unwrap_or("Component"),
                ),
            );
        }
    }
    for (pid, (available, name)) in free {
        if demand[&pid] > available {
            return Err(invalid(format!(
                "{name}: the register stock available for this bundle is {available}, requested {}.",
                demand[&pid]
            )));
        }
    }
    Ok(())
}

pub(crate) fn whole_returns(original: &[J], requested: &[J]) -> Result<()> {
    let requested: BTreeMap<_, _> = requested
        .iter()
        .map(|line| {
            Ok((
                line["key"]
                    .as_str()
                    .ok_or_else(|| invalid("Missing return line key."))?,
                positive(&line["qty"])?,
            ))
        })
        .collect::<Result<_>>()?;
    let mut groups: BTreeMap<&str, BTreeSet<Decimal>> = BTreeMap::new();
    for l in original {
        let g = &l["bundle_group"];
        if g["returns"] != "whole" {
            continue;
        }
        let k = g["key"]
            .as_str()
            .ok_or_else(|| invalid("Invalid original bundle key."))?;
        let units = if g["mode"] == "stock" {
            Decimal::ONE
        } else {
            positive(&g["units_per_bundle"])?
        };
        let qty = requested
            .get(
                l["key"]
                    .as_str()
                    .ok_or_else(|| invalid("Missing receipt key."))?,
            )
            .copied()
            .unwrap_or_default();
        let count = div(qty, units)?;
        if !count.fract().is_zero() {
            return Err(invalid(
                "This bundle can only be returned in complete sets.",
            ));
        }
        groups.entry(k).or_default().insert(count);
    }
    if groups.values().any(|counts| counts.len() != 1) {
        return Err(invalid("Return all items from the same complete bundle."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_bound_to_their_own_slots_and_prices() -> Result<()> {
        let parent = json!({"product_id":10,"name":"Kit","bundle":{"version":1,"mode":"pick","pricing":"parent","returns":"component","slots":[
            {"id":1,"qty":"2","options":[{"product_id":4,"weight":"1","extra":"5","item":{"name":"Coffee","prices":[{"min":"0","unit":"15"}]}}]}]}});
        let mut line = json!({"key":"a","qty":"2","bundle":{"version":1,"slots":[{"slot_id":1,"product_id":4}]}});
        let configured = configure(&parent, &line, Decimal::from(100))?
            .ok_or_else(|| invalid("Missing bundle"))?;
        assert_eq!(configured.unit, Decimal::from(110));
        assert_eq!(configured.parts[0].1, Decimal::from(2));
        line["bundle"]["slots"][0]["product_id"] = json!(42);
        assert!(configure(&parent, &line, Decimal::ONE).is_err());
        line["bundle"]["slots"] =
            json!([{"slot_id":1,"product_id":4},{"slot_id":1,"product_id":4}]);
        assert!(configure(&parent, &line, Decimal::ONE).is_err());
        assert!(configure(&json!({}), &line, Decimal::ONE).is_err());
        Ok(())
    }

    #[test]
    fn unrelated_items_remain_available_and_loose_sales_share_bundle_stock() -> Result<()> {
        let cart = json!({"key":"a","qty":"1"});
        assert!(
            configure(
                &json!({"bundle_unavailable":"Configure component slots."}),
                &cart,
                Decimal::ONE
            )
            .is_err()
        );
        assert!(configure(&json!({"product_id":12}), &cart, Decimal::ONE)?.is_none());
        let bundle = json!({"product_id":1,"name":"Mouse","qty":"2","bundle_free_qty":"3"});
        let mut rows = vec![bundle, json!({"product_id":1,"qty":"1"})];
        availability(&rows)?;
        rows.push(json!({"product_id":1,"qty":"1","is_gift":true}));
        assert!(availability(&rows).is_err());
        Ok(())
    }

    #[test]
    fn whole_returns_enforce_complete_sets_across_every_component() -> Result<()> {
        let rows = vec![
            json!({"key":"g:0","bundle_group":{"key":"g","returns":"whole","mode":"pick","units_per_bundle":"2"}}),
            json!({"key":"g:1","bundle_group":{"key":"g","returns":"whole","mode":"pick","units_per_bundle":"1"}}),
        ];
        assert!(whole_returns(&rows, &[json!({"key":"g:0","qty":"2"})]).is_err());
        assert!(
            whole_returns(
                &rows,
                &[
                    json!({"key":"g:0","qty":"1"}),
                    json!({"key":"g:1","qty":"0.5"})
                ]
            )
            .is_err()
        );
        whole_returns(
            &rows,
            &[
                json!({"key":"g:0","qty":"2"}),
                json!({"key":"g:1","qty":"1"}),
            ],
        )?;
        let partial = vec![
            json!({"key":"g:0","bundle_group":{"key":"g","returns":"component","mode":"pick","units_per_bundle":"2"}}),
        ];
        whole_returns(&partial, &[json!({"key":"g:0","qty":"1"})])
    }
}
