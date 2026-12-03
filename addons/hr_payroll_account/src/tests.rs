// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[test]
fn earnings_deductions_and_employer_cost_balance_by_account() {
    let mut balances = BTreeMap::new();
    book(&mut balances, 1, 2, Decimal::from(1_000_000)).unwrap();
    book(&mut balances, 3, 2, Decimal::from(-20_000)).unwrap();
    book(&mut balances, 1, 3, Decimal::from(37_000)).unwrap();
    assert_eq!(balances[&1], Decimal::from(1_037_000));
    assert_eq!(balances[&2], Decimal::from(-980_000));
    assert_eq!(balances[&3], Decimal::from(-57_000));
    assert!(balances.values().copied().sum::<Decimal>().is_zero());
}

#[test]
fn same_account_on_both_sides_is_an_error() {
    assert!(book(&mut BTreeMap::new(), 1, 1, Decimal::ONE).is_err());
}
