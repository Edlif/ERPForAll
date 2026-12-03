// SPDX-License-Identifier: MIT OR Apache-2.0
//! Weekly project time, approvals and labour costs.
erp_sdk::addon!(
    name = "hr_timesheet",
    depends = ["base", "web", "hr", "project", "analytic"]
);
mod actions;
mod entry;
mod history;
mod models;
mod valuation;
mod week;

#[cfg(test)]
mod tests {
    use super::week::{day, monday};
    #[test]
    fn week_uses_employee_civil_dates_across_month_and_year_boundaries() {
        assert_eq!(monday(day("2027-01-03").unwrap()).to_string(), "2026-12-28");
        assert_eq!(monday(day("2027-01-04").unwrap()).to_string(), "2027-01-04");
        assert!(day("2026-11-30x").is_err());
        assert!(day("2026-02-30").is_err());
    }
}
