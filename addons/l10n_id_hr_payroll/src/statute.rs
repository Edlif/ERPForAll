// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whole-rupiah calculations. All products use widening integer arithmetic.
#[path = "rates.rs"]
mod rates;
use rates::{TER_A, TER_B, TER_C};

type Calc<T> = std::result::Result<T, &'static str>;

pub fn nonnegative(value: i64) -> Calc<i64> {
    if value < 0 {
        Err("Payroll base must be nonnegative.")
    } else {
        Ok(value)
    }
}

pub fn ratio(value: i64, num: i64, den: i64, round: bool) -> Calc<i64> {
    if den <= 0 {
        return Err("A positive denominator is required.");
    }
    let product = i128::from(nonnegative(value)?) * i128::from(nonnegative(num)?);
    i64::try_from((product + if round { i128::from(den / 2) } else { 0 }) / i128::from(den))
        .map_err(|_| "Amount exceeds the supported rupiah range.")
}

pub fn ter_category(status: &str) -> Calc<&'static str> {
    match status {
        "TK/0" | "TK/1" | "K/0" => Ok("A"),
        "TK/2" | "TK/3" | "K/1" | "K/2" => Ok("B"),
        "K/3" => Ok("C"),
        _ => Err("Choose a supported domestic PTKP status (TK/0–TK/3 or K/0–K/3)."),
    }
}

pub fn monthly_rate(status: &str, gross: i64) -> Calc<i64> {
    nonnegative(gross)?;
    let rates = match ter_category(status)? {
        "A" => TER_A,
        "B" => TER_B,
        _ => TER_C,
    };
    Ok(rates[..rates.partition_point(|(bound, _)| gross > *bound)]
        .last()
        .map_or(0, |(_, rate)| *rate))
}

pub fn monthly_tax(status: &str, gross: i64) -> Calc<i64> {
    ratio(gross, monthly_rate(status, gross)?, 10_000, false)
}

fn progressive_tax(taxable: i64) -> Calc<i64> {
    let mut remaining = nonnegative(taxable)?;
    let mut times_hundred = 0_i128;
    for (width, rate) in [
        (60_000_000, 5),
        (190_000_000, 15),
        (250_000_000, 25),
        (4_500_000_000, 30),
        (i64::MAX, 35),
    ] {
        let amount = remaining.min(width);
        times_hundred += i128::from(amount) * rate;
        remaining -= amount;
    }
    i64::try_from(times_hundred / 100).map_err(|_| "Tax exceeds the supported rupiah range.")
}

pub struct AnnualCalculation {
    pub office_expense: i64,
    pub ptkp: i64,
    pub taxable: i64,
    pub tax: i64,
}

pub fn annual_calculation(
    status: &str,
    gross: i64,
    months: i64,
    allowable_deductions: i64,
) -> Calc<AnnualCalculation> {
    monthly_rate(status, 0)?;
    if !(1..=12).contains(&months) {
        return Err("Number of employment months must be between 1 and 12.");
    }
    let dependants = i64::from(status.as_bytes()[status.len() - 1] - b'0');
    let exempt = 54_000_000 + (dependants + i64::from(status.starts_with("K/"))) * 4_500_000;
    let office = ratio(gross, 5, 100, false)?.min(months * 500_000);
    let taxable = (gross - office)
        .saturating_sub(nonnegative(allowable_deductions)?)
        .saturating_sub(exempt)
        .max(0);
    let taxable = taxable / 1_000 * 1_000;
    Ok(AnnualCalculation {
        office_expense: office,
        ptkp: exempt,
        taxable,
        tax: progressive_tax(taxable)?,
    })
}

#[cfg(test)]
fn last_period_tax(status: &str, gross: i64, months: i64, deductions: i64, paid: i64) -> Calc<i64> {
    annual_calculation(status, gross, months, deductions)?
        .tax
        .checked_sub(paid)
        .ok_or("Annual withholding overflow.")
}

/// PP 68/2009 arts. 2 and 4. Applies to lump-sum severance paid within two calendar years.
pub fn severance_tax(amount: i64, cumulative_before: i64) -> Calc<i64> {
    nonnegative(amount)?;
    nonnegative(cumulative_before)?;
    let through = cumulative_before
        .checked_add(amount)
        .ok_or("Severance base overflow.")?;
    fn tax(mut remaining: i64) -> i128 {
        let mut accrued = 0;
        for (width, rate) in [
            (50_000_000, 0),
            (50_000_000, 5),
            (400_000_000, 15),
            (i64::MAX, 25),
        ] {
            let slab = remaining.min(width);
            accrued += i128::from(slab) * rate;
            remaining -= slab;
        }
        accrued / 100
    }
    i64::try_from(tax(through) - tax(cumulative_before)).map_err(|_| "Severance tax overflow.")
}

pub fn nonemployee_tax(gross: i64) -> Calc<i64> {
    progressive_tax(nonnegative(gross)? / 2)
}

pub fn daily_tax(gross: i64, days: i64) -> Calc<i64> {
    if days <= 0 {
        return Err("Provide the number of days paid.");
    }
    let amount = i128::from(nonnegative(gross)?);
    if amount <= 450_000 * i128::from(days) {
        Ok(0)
    } else if amount <= 2_500_000 * i128::from(days) {
        ratio(gross, 50, 10_000, false)
    } else {
        // A non-monthly piece/week payment uses the average daily gross, then the daily tax
        // multiplied by paid days. Apply brackets to that daily base, not the whole payment.
        let mut remaining = amount;
        let mut tax = 0_i128;
        for (width, rate) in [
            (60_000_000_i64, 5),
            (190_000_000, 15),
            (250_000_000, 25),
            (4_500_000_000, 30),
            (i64::MAX, 35),
        ] {
            let bracket = remaining.min(i128::from(width) * i128::from(days) * 2);
            tax += bracket * rate;
            remaining -= bracket;
        }
        i64::try_from(tax / 200).map_err(|_| "Daily withholding overflow.")
    }
}

/// March-to-February periods. Expired schedules fail until the next published ceiling is added.
pub fn pension_cap(date: &str) -> Calc<i64> {
    match date {
        d if ("2023-03-01".."2024-03-01").contains(&d) => Ok(9_559_600),
        d if ("2024-03-01".."2025-03-01").contains(&d) => Ok(10_042_300),
        d if ("2025-03-01".."2026-03-01").contains(&d) => Ok(10_547_400),
        d if ("2026-03-01".."2027-03-01").contains(&d) => Ok(11_086_300),
        _ => Err("No verified BPJS pension wage ceiling for this contribution month."),
    }
}

pub fn contribution(wage: i64, floor: i64, ceiling: i64, basis_points: i64) -> Calc<i64> {
    if nonnegative(floor)? > ceiling {
        return Err("BPJS minimum exceeds wage ceiling.");
    }
    ratio(
        nonnegative(wage)?.clamp(floor, ceiling),
        basis_points,
        10_000,
        true,
    )
}

/// Duration as thousandths of a month lets the employer preserve approved fractional tenure.
pub fn service_pay(base: i64, months_milli: i64, thr: bool) -> Calc<i64> {
    nonnegative(months_milli)?;
    if months_milli < 1000 {
        return Ok(0);
    }
    ratio(
        base,
        if thr {
            months_milli.min(12_000)
        } else {
            months_milli
        },
        12_000,
        true,
    )
}

/// PP 35/2021 arts. 31–32. A weekday's first hour is 1.5x. The six-day
/// short holiday is a public holiday on the shortest scheduled working day.
pub fn overtime(wage: i64, minutes: i64, day: &str) -> Calc<i64> {
    nonnegative(wage)?;
    let (first_minutes, first_half_rate, second_half_rate, max_minutes) = match day {
        "weekday" => (60, 3, 4, 240),
        "holiday5" => (8 * 60, 4, 6, 12 * 60),
        "holiday6" => (7 * 60, 4, 6, 11 * 60),
        "short6" => (5 * 60, 4, 6, 9 * 60),
        _ => return Err("Unknown Indonesian overtime day type."),
    };
    if !(0..=max_minutes).contains(&minutes) {
        return Err("Overtime exceeds the statutory hours for the selected day type.");
    }
    let first = minutes.min(first_minutes);
    let rest = minutes - first;
    let second = if day == "weekday" { rest } else { rest.min(60) };
    let units = first * first_half_rate + second * second_half_rate + (rest - second) * 8;
    ratio(wage, units, 173 * 60 * 2, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statutory_severance_brackets_accumulate_prior_instalments() {
        assert_eq!(severance_tax(50_000_000, 0).unwrap(), 0);
        assert_eq!(severance_tax(75_000_000, 25_000_000).unwrap(), 2_500_000);
        assert_eq!(severance_tax(20_000_000, 490_000_000).unwrap(), 4_000_000);
        assert!(severance_tax(1, i64::MAX).is_err());
    }

    #[test]
    fn every_annex_bracket_has_an_inclusive_upper_limit() {
        for (status, rates) in [("TK/0", TER_A), ("TK/2", TER_B), ("K/3", TER_C)] {
            let mut previous = 0;
            for &(limit, rate) in rates {
                assert_eq!(monthly_rate(status, limit).unwrap(), previous);
                assert_eq!(monthly_rate(status, limit + 1).unwrap(), rate);
                previous = rate;
            }
        }
    }

    #[test]
    fn regular_and_december_reconcile_to_official_pp58_example() {
        assert_eq!(monthly_tax("K/0", 10_000_000).unwrap(), 200_000);
        assert_eq!(
            last_period_tax("K/0", 120_000_000, 12, 1_200_000, 2_200_000).unwrap(),
            515_000
        );
        assert_eq!(
            last_period_tax("TK/0", 18_000_000, 2, 0, 300_000).unwrap(),
            -300_000
        );
    }

    #[test]
    fn ter_upper_thresholds_are_inclusive_for_each_ptkp_category() {
        for (status, edge) in [("TK/0", 5_400_000), ("K/2", 6_200_000), ("K/3", 6_600_000)] {
            assert_eq!(monthly_rate(status, edge).unwrap(), 0);
            assert_eq!(monthly_rate(status, edge + 1).unwrap(), 25);
            assert_eq!(monthly_rate(status, 2_000_000_000).unwrap(), 3_400);
        }
        assert!(monthly_rate("unconfigured", 5_000_000).is_err());
    }

    #[test]
    fn employer_and_employee_caps_follow_contribution_month() {
        assert_eq!(pension_cap("2026-02-28").unwrap(), 10_547_400);
        assert_eq!(pension_cap("2026-03-01").unwrap(), 11_086_300);
        assert_eq!(pension_cap("2024-03-01").unwrap(), 10_042_300);
        assert!(pension_cap("2027-03-01").is_err());
        assert_eq!(
            contribution(15_000_000, 4_500_000, 12_000_000, 400).unwrap(),
            480_000
        );
        assert_eq!(
            contribution(1_000_000, 4_500_000, 12_000_000, 100).unwrap(),
            45_000
        );
    }

    #[test]
    fn temporary_pay_daily_average_and_freelancers_follow_separate_branches() {
        assert_eq!(daily_tax(900_000, 2).unwrap(), 0);
        assert_eq!(daily_tax(1_000_000, 2).unwrap(), 5_000);
        assert_eq!(daily_tax(5_200_000, 2).unwrap(), 130_000);
        assert_eq!(nonemployee_tax(20_000_000).unwrap(), 500_000);
    }

    #[test]
    fn overtime_weekdays_holidays_and_short_day_use_173_hourly_divisor() {
        let wage = 17_300_000;
        assert_eq!(overtime(wage, 120, "weekday").unwrap(), 350_000);
        assert_eq!(overtime(wage, 600, "holiday5").unwrap(), 2_300_000);
        assert_eq!(overtime(wage, 540, "holiday6").unwrap(), 2_100_000);
        assert_eq!(overtime(wage, 420, "short6").unwrap(), 1_700_000);
        assert!(overtime(wage, 960, "holiday5").is_err());
    }

    #[test]
    fn allowances_apply_at_one_and_twelve_months() {
        assert_eq!(service_pay(6_000_000, 0, true).unwrap(), 0);
        assert_eq!(service_pay(6_000_000, 6_000, true).unwrap(), 3_000_000);
        assert_eq!(service_pay(6_000_000, 24_000, true).unwrap(), 6_000_000);
        assert_eq!(service_pay(6_000_000, 24_000, false).unwrap(), 12_000_000);
    }
}
