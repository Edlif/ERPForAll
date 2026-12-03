// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_addon_hr_payroll::engine::{FormulaContext, formula, period_wage};
use erp_sdk::prelude::{Date, Decimal};
use std::str::FromStr;

#[allow(clippy::expect_used, reason = "literal decimal test fixtures")]
fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("test amount is a decimal")
}

#[test]
fn luau_receives_exact_money_and_can_use_prior_results() {
    let mut ctx = FormulaContext {
        wage: dec("9007199254740993.01"),
        ..Default::default()
    };
    ctx.inputs.insert("BONUS".into(), dec("0.10"));
    ctx.results.insert("DEDUCTION".into(), dec("-0.03"));
    assert_eq!(
        formula(
            "return money.add(wage, money.add(inputs.BONUS, results.DEDUCTION))",
            &ctx
        )
        .unwrap(),
        dec("9007199254740993.08")
    );
}

#[test]
fn formula_refuses_approximate_results_unresolved_inputs_and_host_access() {
    for text in [
        "return 0.1 + 0.2",
        "return inputs.UNKNOWN",
        "return env.search('hr.employee')",
        "return money.div('1','0')",
    ] {
        assert!(formula(text, &FormulaContext::default()).is_err(), "{text}");
    }
}

#[test]
fn prorates_monthly_wage_by_eligible_calendar_days_across_months() {
    let d = |y, m, day| Date::from_ymd(y, m, day).unwrap();
    assert_eq!(
        period_wage(dec("3100"), d(2024, 1, 30), d(2024, 2, 29)).unwrap(),
        dec("3300")
    );
}

#[test]
fn batch_luau_is_ordered_and_gives_every_employee_fresh_globals() {
    let people = (1..=512)
        .map(|i| FormulaContext {
            wage: Decimal::from(i),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    let rows = people.iter().collect::<Vec<_>>();
    let values = erp_addon_hr_payroll::engine::formula_batch(
        "local prior = seen; seen = wage; return money.add(prior or '0', wage)",
        &rows,
    )
    .unwrap();
    assert_eq!(values, people.iter().map(|p| p.wage).collect::<Vec<_>>());
}

#[test]
fn contract_values_preserve_rate_precision_and_currency_midpoints() {
    let mut data = FormulaContext::default();
    data.contract_values
        .insert("ROLE_RATE".into(), dec("7500.125625"));
    assert_eq!(
        formula("return money.mul(contract_values.ROLE_RATE,'8')", &data).unwrap(),
        dec("60001.005")
    );
    assert_eq!(
        formula("return money.round('1.005',2)", &data).unwrap(),
        dec("1.01")
    );
    assert_eq!(
        formula("return money.round('-1.005',2)", &data).unwrap(),
        dec("-1.01")
    );
}
