// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use erp_sdk::serde_json::json;

fn d(value: &str) -> Decimal {
    value.parse().unwrap()
}
fn allocation(mode: &str, rows: &[(&[i64], &str)]) -> Json {
    json!({"mode":mode, "rows":rows.iter().map(|(accounts,value)|json!({"accounts":accounts,"value":value})).collect::<Vec<_>>()})
}

#[test]
fn preserves_explicit_combinations_and_legacy_inputs() {
    let input = allocation("percent", &[(&[31, 11], "60"), (&[22, 32], "40")]);
    let expected = vec![
        Portion {
            accounts: vec![11, 31],
            amount_currency: d("600000"),
            balance: d("600000"),
        },
        Portion {
            accounts: vec![22, 32],
            amount_currency: d("400000"),
            balance: d("400000"),
        },
    ];
    for (draft, legacy) in [
        (Some(input), None),
        (None, Some(json!({"11,31":"60","22,32":40}))),
    ] {
        assert_eq!(
            allocate(
                draft.as_ref(),
                legacy.as_ref(),
                None,
                d("1000000"),
                d("1000000"),
                d("1"),
                d("1")
            )
            .unwrap(),
            expected
        );
    }
}

#[test]
fn exact_nominals_keep_their_value_when_the_subtotal_changes() {
    let a = allocation("amount", &[(&[1], "0.01"), (&[2], "99.99")]);
    assert!(validate_draft(&a).is_ok());
    assert!(
        allocate(
            Some(&a),
            None,
            None,
            d("101"),
            d("55500"),
            d("0.01"),
            d("1")
        )
        .is_err()
    );
    let out = allocate(
        Some(&a),
        None,
        None,
        d("-100"),
        d("-123.05"),
        d("0.01"),
        d("0.05"),
    )
    .unwrap();
    assert_eq!(
        out[0],
        Portion {
            accounts: vec![1],
            amount_currency: d("-0.01"),
            balance: d("0")
        }
    );
    assert_eq!(out[1].balance, d("-123.05"));
    let fractional = allocation("amount", &[(&[1], "0.012"), (&[2], "99.988")]);
    assert!(
        allocate(
            Some(&fractional),
            None,
            None,
            d("100"),
            d("100"),
            d("0.01"),
            d("0.01")
        )
        .is_err()
    );
}

#[test]
fn rounds_each_currency_and_uses_canonical_order_for_ties() {
    let a = allocation("percent", &[(&[3], "25"), (&[1], "25"), (&[2], "50")]);
    let b = allocation("percent", &[(&[2], "50"), (&[3], "25"), (&[1], "25")]);
    let split = |v: &Json| {
        allocate(
            Some(v),
            None,
            None,
            d("0.02"),
            d("0.05"),
            d("0.01"),
            d("0.05"),
        )
        .unwrap()
    };
    assert_eq!(split(&a), split(&b));
    assert_eq!(
        split(&a),
        vec![
            Portion {
                accounts: vec![1],
                amount_currency: d("0.01"),
                balance: d("0")
            },
            Portion {
                accounts: vec![2],
                amount_currency: d("0.01"),
                balance: d("0.05")
            }
        ]
    );
}

#[test]
fn rejects_invalid_drafts_and_requires_complete_allocations_at_posting() {
    for v in [
        allocation("amount", &[(&[1, 3], "1"), (&[3, 1], "2")]),
        allocation("amount", &[(&[1, 1], "1")]),
        allocation("percent", &[(&[-1], "100")]),
        allocation("percent", &[(&[1], "0.0000001")]),
        allocation("ratio", &[(&[1], "3")]),
        allocation("amount", &[(&[1], "-5")]),
        json!({"mode":"percent","rows":"oops"}),
    ] {
        assert!(validate_draft(&v).is_err(), "{v}");
    }
    let partial = allocation("percent", &[(&[1], "30")]);
    assert!(validate_draft(&partial).is_ok());
    assert!(allocate(Some(&partial), None, None, d("5"), d("5"), d("1"), d("1")).is_err());
    assert!(
        allocate(None, None, None, d("5"), d("5"), d("1"), d("1"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        allocate(None, None, Some(9), d("12"), d("12"), d("1"), d("1")).unwrap()[0].accounts,
        vec![9]
    );
}
