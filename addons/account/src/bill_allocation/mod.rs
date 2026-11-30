// SPDX-License-Identifier: MIT OR Apache-2.0
//! Exact allocations shared by the posting service and the draft journal preview.
use erp_sdk::{prelude::*, serde_json::Value as Json};
mod preview;

#[cfg(test)]
mod tests;

use erp_addon_analytic::{dimensions::parse_distribution, split_proportional_increment};
use erp_sdk::money::Increment;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Portion {
    pub accounts: Vec<i64>,
    pub amount_currency: Decimal,
    pub balance: Decimal,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Amount,
    Percent,
}

struct Draft {
    mode: Mode,
    rows: BTreeMap<Vec<i64>, Decimal>,
}

impl Draft {
    fn parse(input: &Json) -> Result<Self> {
        let mode = match input.get("mode").and_then(Json::as_str) {
            Some("amount") => Mode::Amount,
            Some("percent") => Mode::Percent,
            _ => {
                return Err(Error::validation(
                    "Choose amount or percentage for the bill allocation.",
                ));
            }
        };
        let entries = input
            .get("rows")
            .and_then(Json::as_array)
            .ok_or_else(|| Error::validation("Supply a list of bill dimension assignments."))?;
        if entries.len() > 1000 {
            return Err(Error::validation(
                "A bill item supports up to 1,000 combinations.",
            ));
        }
        let mut rows = BTreeMap::new();
        for entry in entries {
            let ids = entry
                .get("accounts")
                .and_then(Json::as_array)
                .filter(|ids| (1..=64).contains(&ids.len()))
                .ok_or_else(|| {
                    Error::validation("Choose between one and 64 dimension values per assignment.")
                })?;
            let mut accounts = ids
                .iter()
                .map(|v| {
                    v.as_i64()
                        .filter(|&id| id > 0)
                        .ok_or_else(|| Error::validation("Choose saved dimension values."))
                })
                .collect::<Result<Vec<_>>>()?;
            accounts.sort_unstable();
            if accounts.windows(2).any(|p| p[0] == p[1]) {
                return Err(Error::validation(
                    "A dimension value occurs twice in one assignment.",
                ));
            }
            let value = entry
                .get("value")
                .and_then(Json::as_str)
                .and_then(|v| Decimal::from_str_exact(v).ok())
                .filter(|v| *v > Decimal::ZERO)
                .ok_or_else(|| {
                    Error::validation("Enter a positive exact decimal as the assignment value.")
                })?;
            if mode == Mode::Percent
                && (value > Decimal::from(100) || value.normalize().scale() > 6)
            {
                return Err(Error::validation(
                    "Enter a positive percentage up to 100 with at most six decimal places.",
                ));
            }
            if rows.insert(accounts, value).is_some() {
                return Err(Error::validation(
                    "A bill item cannot repeat a dimension combination.",
                ));
            }
        }
        Ok(Self { mode, rows })
    }
}

/// Drafts may be partially allocated. Posting additionally checks totals and currency precision.
pub(crate) fn validate_draft(input: &Json) -> Result<()> {
    if input.is_null() {
        return Ok(());
    }
    Draft::parse(input).map(|_| ())
}

/// Combinations before currency rounding, for validation of every assigned dimension.
pub(crate) fn combinations(input: &Json) -> Result<Vec<Vec<i64>>> {
    Ok(Draft::parse(input)?.rows.into_keys().collect())
}

/// Allocate both signed journal amounts in canonical combination order. Nominal entries stay exact
/// in document currency, including on credit notes. An empty native allocation explicitly clears
/// the inherited distribution; absence of a native allocation preserves PO/scalar defaults.
pub(crate) fn allocate(
    input: Option<&Json>,
    legacy: Option<&Json>,
    scalar: Option<i64>,
    document: Decimal,
    company: Decimal,
    doc_increment: Decimal,
    company_increment: Decimal,
) -> Result<Vec<Portion>> {
    let draft = match input.filter(|v| !v.is_null()) {
        Some(native) => Draft::parse(native)?,
        None => Draft {
            mode: Mode::Percent,
            rows: parse_distribution(legacy, scalar)?
                .into_iter()
                .map(|s| (s.accounts, s.percentage))
                .collect(),
        },
    };
    if draft.rows.is_empty() {
        return Ok(vec![]);
    }
    let document_unit = Increment::new(doc_increment)?;
    let company_unit = Increment::new(company_increment)?;
    let sum = draft.rows.values().try_fold(Decimal::ZERO, |s, v| {
        s.checked_add(*v)
            .ok_or_else(|| Error::validation("The allocation total exceeds the supported range."))
    })?;
    let expected = if draft.mode == Mode::Amount {
        document.abs()
    } else {
        Decimal::from(100)
    };
    if sum != expected {
        return Err(Error::validation(format!(
            "Bill allocation is incomplete or exceeds the item: expected {expected}, entered {sum}."
        )));
    }
    if document % doc_increment != Decimal::ZERO || company % company_increment != Decimal::ZERO {
        return Err(Error::validation(
            "The bill amounts must use their currencies' rounding increments.",
        ));
    }
    let weights: Vec<_> = draft
        .rows
        .values()
        .enumerate()
        .map(|(i, v)| (i as i64, *v))
        .collect();
    let doc_parts = if draft.mode == Mode::Amount {
        if weights
            .iter()
            .any(|(_, v)| *v % doc_increment != Decimal::ZERO)
        {
            return Err(Error::validation(
                "Round each assigned amount to the bill currency increment.",
            ));
        }
        weights
            .iter()
            .map(|&(id, v)| (id, if document.is_sign_negative() { -v } else { v }))
            .collect()
    } else {
        split_proportional_increment(document, &weights, document_unit)?
    };
    let balances = split_proportional_increment(company, &weights, company_unit)?;
    Ok(draft
        .rows
        .into_keys()
        .zip(doc_parts)
        .zip(balances)
        .filter_map(|((accounts, (_, amount_currency)), (_, balance))| {
            (!balance.is_zero() || !amount_currency.is_zero()).then_some(Portion {
                accounts,
                amount_currency,
                balance,
            })
        })
        .collect())
}
