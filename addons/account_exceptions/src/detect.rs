// SPDX-License-Identifier: MIT OR Apache-2.0
//! The findings of a step: the lines of its entries that `rules` calls unusual, with the evidence
//! that `store` keeps.

use std::collections::BTreeMap;

use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};

use crate::history::{self, Line};
use crate::rules::{confidence, unusual_account, unusual_amount};
use crate::scan::Company;

/// The unusual amounts and accounts among the posted `entries`, as rows of `account.exception`.
pub(crate) async fn unusual(
    tx: &mut Transaction,
    company: &Company,
    today: Date,
    entries: &[i64],
) -> Result<Vec<Json>> {
    if !(company.check_amount || company.check_account) {
        return Ok(Vec::new());
    }
    let lines = history::compare(tx, company, today, entries).await?;
    let since = history::first_day(today);
    let mut found = Vec::new();
    if company.check_amount {
        found.extend(amounts(company, &lines, since));
    }
    if company.check_account {
        found.extend(accounts(company, &lines, since));
    }
    Ok(found)
}

/// One finding for each line with an unusual amount. A plain entry gets one at most: a wrong
/// amount is on both of its sides.
fn amounts(company: &Company, lines: &[Line], since: Date) -> Vec<Json> {
    let mut found = Vec::new();
    // by entry, the best line so far: score, impact and finding
    let mut entries: BTreeMap<i64, (i32, Decimal, Json)> = BTreeMap::new();
    for line in lines {
        let Some(usual) = &line.usual_amount else {
            continue;
        };
        let facts = &usual.facts;
        let Some(score) = unusual_amount(facts, &company.limits, company.min_impact) else {
            continue;
        };
        let finding = finding(
            line,
            score,
            since,
            json!({
                "kind": "amount",
                "signature": format!("amount:{}:{}:{}", line.id, line.account_id, cents(line.amount)),
                "amount": line.amount.to_string(),
                "expected_amount": usual.amount.to_string(),
                "impact": facts.impact.to_string(),
                "basis_level": facts.basis.name(),
                "basis_count": facts.count,
                "ratio": facts.ratio.to_string(),
                "sigma": facts.sigma.to_string(),
                "measure": facts.measure.to_string(),
                "accept_key": usual.accept_key,
            }),
        );
        if line.move_type != "entry" {
            found.push(finding);
            continue;
        }
        let best = entries.get(&line.move_id);
        if best.is_none_or(|(points, impact, _)| (score, facts.impact) > (*points, *impact)) {
            entries.insert(line.move_id, (score, facts.impact, finding));
        }
    }
    found.extend(entries.into_values().map(|(_, _, finding)| finding));
    found
}

/// One finding for the lines of an entry on the same unusual account: it describes the first of
/// them and adds up their amounts. The sum is part of its signature, so that a decision covers no
/// more than was reviewed.
fn accounts(company: &Company, lines: &[Line], since: Date) -> Vec<Json> {
    let mut found: BTreeMap<(i64, i64), (Decimal, i32, &Line)> = BTreeMap::new();
    for line in lines {
        let score = line
            .usual_account
            .as_ref()
            .and_then(|usual| unusual_account(&usual.facts, &company.limits));
        if let Some(score) = score {
            let first = found.entry((line.move_id, line.account_id)).or_insert((
                Decimal::ZERO,
                score,
                line,
            ));
            first.0 += line.amount;
        }
    }
    found
        .into_values()
        .filter(|(amount, ..)| *amount >= company.min_impact)
        .filter_map(|(amount, score, line)| {
            let usual = line.usual_account.as_ref()?;
            Some(finding(
                line,
                score,
                since,
                json!({
                    "kind": "account",
                    "signature":
                        format!("account:{}:{}:{}", line.move_id, line.account_id, cents(amount)),
                    "amount": amount.to_string(),
                    "impact": amount.to_string(),
                    "expected_account_id": usual.account_id,
                    "basis_level": if usual.by_product { "product" } else { "partner" },
                    "basis_count": usual.facts.count,
                }),
            ))
        })
        .collect()
}

/// An amount as it stands in a signature.
fn cents(amount: Decimal) -> Decimal {
    (amount * Decimal::ONE_HUNDRED).round().normalize()
}

/// `evidence` with what every finding says about its line.
fn finding(line: &Line, score: i32, since: Date, mut evidence: Json) -> Json {
    for (field, value) in [
        ("move_id", json!(line.move_id)),
        ("move_line_id", json!(line.id)),
        ("move_type", json!(line.move_type)),
        ("journal_id", json!(line.journal_id)),
        ("date", json!(line.date.to_string())),
        ("period", json!(period(line.date))),
        ("partner_id", json!(line.partner_id)),
        ("account_id", json!(line.account_id)),
        ("product_id", json!(line.product_id)),
        ("score", json!(score)),
        ("confidence", json!(confidence(score))),
        ("basis_from", json!(since.to_string())),
    ] {
        evidence[field] = value;
    }
    evidence
}

/// The month of a date, as findings are grouped by it.
pub(crate) fn period(date: Date) -> String {
    let (year, month, _) = date.ymd();
    format!("{year:04}/{month:02}")
}
