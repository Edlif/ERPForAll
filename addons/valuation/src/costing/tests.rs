// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use erp_sdk::money::parse_decimal;

fn d(n: i64) -> Decimal {
    Decimal::from(n)
}

fn layer(source_id: i64, quantity: i64, value: i64) -> Layer {
    Layer {
        source_id,
        quantity: d(quantity),
        value: d(value),
    }
}

#[test]
fn two_prices_distinguish_five_cost_policies() -> Result<()> {
    let one = d(1);
    let layers = [layer(11, 6, 600_000), layer(12, 10, 1_600_000)];
    let qty = d(16);
    let value = d(2_200_000);

    let fifo = issue(Method::Fifo, d(6), qty, value, &layers, &[], one)?;
    assert_eq!(fifo.allocations, [layers[0]]);
    assert_eq!(d(400_000) + fifo.value, d(1_000_000));
    assert_eq!(value - fifo.value, d(1_600_000));

    let avco = issue(Method::MovingAverage, d(6), qty, value, &[], &[], one)?;
    assert_eq!(d(400_000) + avco.value, d(1_225_000));
    assert_eq!(value - avco.value, d(1_375_000));

    let selected = [
        Selection {
            source_id: 11,
            quantity: d(2),
        },
        Selection {
            source_id: 12,
            quantity: d(4),
        },
    ];
    let unique = issue(Method::Specific, d(6), qty, value, &layers, &selected, one)?;
    assert_eq!(d(400_000) + unique.value, d(1_240_000));
    assert_eq!(
        unique.allocations,
        [layer(11, 2, 200_000), layer(12, 4, 640_000)]
    );

    let periodic = period_close(d(20), d(2_600_000), d(10), d(1_225_000), one)?;
    assert_eq!(periodic.issue_value, d(1_300_000));
    assert_eq!(periodic.closing_value, d(1_300_000));
    assert_eq!(periodic.issue_adjustment, d(75_000));

    let a = receipt(Method::Standard, d(10), d(1_000_000), Some(d(120_000)), one)?;
    let b = receipt(Method::Standard, d(10), d(1_600_000), Some(d(120_000)), one)?;
    let sold = issue(
        Method::Standard,
        d(10),
        d(20),
        a.inventory_value + b.inventory_value,
        &[],
        &[],
        one,
    )?;
    assert_eq!(a.variance + b.variance, d(200_000));
    assert_eq!(sold.value, d(1_200_000));
    Ok(())
}

#[test]
fn layer_returns_take_remaining_original_cost_even_after_price_changes() -> Result<()> {
    let cent = parse_decimal("0.01")?;
    let cost = parse_decimal("1.00")?;
    let third = return_issue(d(1), d(3), cost, cent)?;
    let second = return_issue(d(1), d(2), cost - third, cent)?;
    let last = return_issue(d(1), d(1), cost - third - second, cent)?;
    assert_eq!(third, parse_decimal("0.33")?);
    assert_eq!(second, parse_decimal("0.34")?);
    assert_eq!(third + second + last, cost);
    assert!(return_issue(d(2), d(1), cost, cent).is_err());
    Ok(())
}

#[test]
fn fifo_consumes_multiple_layers_in_supplied_financial_order() -> Result<()> {
    let layers = [layer(20, 2, 201), layer(5, 4, 404)];
    let sold = issue(Method::Fifo, d(5), d(6), d(605), &layers, &[], d(1))?;
    assert_eq!(sold.value, d(504));
    assert_eq!(sold.allocations, [layer(20, 2, 201), layer(5, 3, 303)]);
    Ok(())
}

#[test]
fn specific_cost_requires_exact_available_receipts() {
    let layers = [layer(11, 2, 10), layer(12, 4, 12)];
    let call = |sel: &[Selection]| issue(Method::Specific, d(2), d(6), d(22), &layers, sel, d(1));
    let selection = |source_id, n| Selection {
        source_id,
        quantity: d(n),
    };
    assert!(call(&[]).is_err());
    assert!(call(&[selection(11, 1), selection(11, 1)]).is_err());
    assert!(call(&[selection(11, 3)]).is_err());
    assert!(call(&[selection(11, 1)]).is_err());
    assert!(call(&[selection(999, 2)]).is_err());
    assert!(call(&[selection(11, -1), selection(12, 3)]).is_err());
}

#[test]
fn nrv_recovers_only_the_original_impairment_and_rechecks_the_basis() -> Result<()> {
    let write_down = nrv_adjustment(d(100_000), d(0), d(80_000), d(1))?;
    assert_eq!(write_down, d(20_000));
    assert_eq!(
        nrv_adjustment(d(100_000), write_down, d(110_000), d(1))?,
        d(-20_000)
    );
    assert_eq!(
        nrv_adjustment(d(100_000), write_down, d(85_000), d(1))?,
        d(-5_000)
    );
    assert!(nrv_adjustment(d(5), d(6), d(0), d(1)).is_err());
    Ok(())
}

#[test]
fn provisional_price_differences_and_period_close_preserve_total() -> Result<()> {
    let increment = parse_decimal("0.05")?;
    for delta in [parse_decimal("4.10")?, parse_decimal("-4.10")?] {
        let split = cost_adjustment(d(3), d(2), delta, increment)?;
        assert_eq!(split.inventory_value + split.consumed_value, delta);
        assert_eq!(split.inventory_value.abs(), parse_decimal("2.75")?);
    }
    let closed = period_close(d(3), d(10), d(3), d(11), d(1))?;
    assert_eq!(closed.issue_adjustment, d(-1));
    assert_eq!(closed.closing_value, Decimal::ZERO);
    assert!(period_close(d(1), d(3), d(2), d(1), d(1)).is_err());
    Ok(())
}

#[test]
fn rejects_inconsistent_inputs_before_posting() {
    let empty = &[];
    assert!(Method::parse("lifo").is_err());
    assert!(receipt(Method::Standard, d(1), d(1), None, d(1)).is_err());
    assert!(receipt(Method::Fifo, d(1), d(-1), None, d(1)).is_err());
    assert!(
        receipt(
            Method::Standard,
            Decimal::MAX,
            d(1),
            Some(Decimal::MAX),
            d(1)
        )
        .is_err()
    );
    assert!(issue(Method::MovingAverage, d(2), d(1), d(10), empty, &[], d(1)).is_err());
    assert!(
        issue(
            Method::Fifo,
            d(2),
            d(2),
            d(10),
            &[layer(9, 1, 5)],
            &[],
            d(1)
        )
        .is_err()
    );
    assert!(
        issue(
            Method::Fifo,
            d(1),
            d(2),
            d(10),
            &[layer(1, 1, 5), layer(1, 1, 5)],
            &[],
            d(1)
        )
        .is_err()
    );
    assert!(return_issue(d(1), d(1), d(10), d(0)).is_err());
}
