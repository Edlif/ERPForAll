// SPDX-License-Identifier: MIT OR Apache-2.0
//! The purchase amount assigned to one budget line is a subset of the source distribution.
//! Retain the complete rounding basis so partial billing and credits use the same cents.
use erp_addon_analytic::dimensions::{Share, split_currency};
use erp_sdk::{
    prelude::*,
    serde_json::{Value as Json, json},
};

pub(super) struct Basis {
    weights: Vec<Share>,
    selected: Vec<usize>,
}
impl Basis {
    pub(super) fn new(shares: &[Share], indexes: &[i32]) -> Result<Self> {
        let mut selected = Vec::with_capacity(indexes.len());
        for &index in indexes {
            let i = usize::try_from(index - 1)
                .map_err(|_| Error::invariant("Invalid budget allocation index."))?;
            if i >= shares.len().max(1) {
                return Err(Error::invariant(
                    "Budget allocation is outside the source distribution.",
                ));
            }
            selected.push(i);
        }
        Ok(Self {
            weights: shares.to_vec(),
            selected,
        })
    }
    pub(super) fn amount(&self, total: Decimal, rounding: Decimal) -> Result<Decimal> {
        if self.weights.is_empty() {
            return Ok(total);
        }
        let amounts = split_currency(total, &self.weights, rounding)?;
        Ok(self.selected.iter().map(|&i| amounts[i]).sum())
    }
    pub(super) fn snapshot(&self) -> Json {
        json!(
            self.weights
                .iter()
                .enumerate()
                .map(|(i, s)| (
                    s.percentage.to_string(),
                    self.selected.binary_search(&i).is_ok()
                ))
                .collect::<Vec<_>>()
        )
    }
    pub(super) fn read(snapshot: Option<&Json>) -> Result<Self> {
        let Some(value) = snapshot.filter(|v| !v.is_null()) else {
            return Ok(Self {
                weights: Vec::new(),
                selected: Vec::new(),
            });
        };
        let stored: Vec<(String, bool)> = erp_sdk::serde_json::from_value(value.clone())
            .map_err(|_| Error::invariant("Invalid stored budget allocation."))?;
        let mut weights = Vec::with_capacity(stored.len());
        let mut selected = Vec::new();
        for (i, (percent, used)) in stored.into_iter().enumerate() {
            weights.push(Share {
                accounts: Vec::new(),
                percentage: percent
                    .parse()
                    .map_err(|_| Error::invariant("Invalid stored budget percentage."))?,
            });
            if used {
                selected.push(i);
            }
        }
        Ok(Self { weights, selected })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_billing_splits_one_currency_increment_once_across_overlapping_budgets() -> Result<()>
    {
        let source = vec![
            Share {
                accounts: vec![1, 3],
                percentage: Decimal::from(50),
            },
            Share {
                accounts: vec![2, 3],
                percentage: Decimal::from(50),
            },
        ];
        let nickel = Decimal::new(5, 2);
        let gross = Decimal::new(105, 2);
        let left = Basis::read(Some(&Basis::new(&source, &[1])?.snapshot()))?;
        let right = Basis::new(&source, &[2])?;
        assert_eq!(left.amount(gross, nickel)?, Decimal::new(55, 2));
        assert_eq!(right.amount(gross, nickel)?, Decimal::new(50, 2));
        assert_eq!(left.amount(-gross, nickel)?, Decimal::new(-55, 2));
        assert_eq!(Basis::new(&source, &[1, 2])?.amount(gross, nickel)?, gross);
        assert_eq!(Basis::read(None)?.amount(gross, nickel)?, gross);
        Ok(())
    }
}
