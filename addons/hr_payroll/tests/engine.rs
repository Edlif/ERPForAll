// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_addon_hr_payroll::engine::{FormulaContext, formula, formula_batch, period_wage};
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
    let values = formula_batch(
        "local prior = seen; seen = wage; return money.add(prior or '0', wage)",
        &rows,
    )
    .unwrap();
    assert_eq!(
        values,
        people.iter().map(|p| Ok(p.wage)).collect::<Vec<_>>()
    );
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

#[test]
fn a_failed_formula_says_where_and_which_codes_are_not_set() {
    let mut data = FormulaContext::default();
    data.contract_values.insert("HOURS".into(), dec("8"));
    let nil = "A value that is not set (nil) was used as an amount.";
    for (source, cause) in [
        (
            // a code with a default, a comment and a known code are not the problem
            "return money.sub(contract_values.POSITION, inputs.BONUS or '0')",
            format!(
                "money.sub: {nil} Not set: contract_values.POSITION. \
                 Enter contract values under Contract payroll values on the contract."
            ),
        ),
        (
            "-- inputs.OLD\nreturn money.mul(contract_values.HOURS, parameters[\"payroll.rate\"])",
            format!("money.mul: {nil} Not set: parameters[\"payroll.rate\"]."),
        ),
        (
            "return inputs.BONUS",
            format!("result: {nil} Not set: inputs.BONUS."),
        ),
        (
            "local days = 2\nreturn results.A + days",
            "line 2: attempt to perform arithmetic (add) on nil and number. Not set: results.A."
                .to_owned(),
        ),
        (
            "return money.div(contract_values.HOURS, inputs.DAYS or '0')",
            "money.div: Decimal overflow or division by zero.".to_owned(),
        ),
        (
            "return money.add(1, 2)",
            "money.add: An amount must be an exact decimal string.".to_owned(),
        ),
    ] {
        let error = formula(source, &data).unwrap_err().to_string();
        assert_eq!(
            error,
            format!("Payroll formula failed: {cause}"),
            "{source}"
        );
    }
}

#[test]
fn a_batch_fails_for_the_employees_concerned_and_shows_no_pay() {
    let mut people = ["7500000.50", "8000000", "9000000"].map(|wage| FormulaContext {
        wage: dec(wage),
        ..Default::default()
    });
    for index in [0, 2] {
        let values = &mut people[index].contract_values;
        values.insert("ROLE".into(), dec("1"));
    }
    let rows = people.iter().collect::<Vec<_>>();
    let outcomes = formula_batch("return money.add(wage, contract_values.ROLE)", &rows).unwrap();
    assert_eq!(outcomes[0], Ok(dec("7500001.50")));
    let cause = outcomes[1].as_ref().unwrap_err();
    assert!(cause.contains("Not set: contract_values.ROLE."), "{cause}");
    assert_eq!(outcomes[2], Ok(dec("9000001")));

    // the text of an error can hold pay: a batch hides it, a preview of a sample shows it
    let source = "error('Wage Rp' .. wage)";
    let hidden = "Payroll formula failed: line 1: Wage Rp#.".to_owned();
    assert_eq!(formula_batch(source, &rows[1..2]).unwrap(), [Err(hidden)]);
    let shown = formula(source, rows[1]).unwrap_err().to_string();
    assert_eq!(shown, "Payroll formula failed: line 1: Wage Rp8000000.");

    // a formula that does not end is not tried again for everybody
    assert!(formula_batch("while true do end", &rows).is_err());
}
