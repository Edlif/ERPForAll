// SPDX-License-Identifier: MIT OR Apache-2.0
use super::resolve::{AccountSet, Effective, Overrides};

#[test]
fn specific_rules_override_only_the_roles_they_supply() {
    let defaults = AccountSet {
        journal: Some(1),
        asset: Some(2),
        grni: Some(3),
        cogs: Some(4),
        adjustment: Some(5),
        variance: None,
        ..Default::default()
    };
    let mut profile = Effective::default();
    profile.apply(
        Overrides {
            accounts: AccountSet {
                cogs: Some(99),
                analytic: Some(100),
                ..Default::default()
            },
            method: None,
        },
        Some(9),
    );
    profile.apply(
        Overrides {
            accounts: defaults,
            method: Some("fifo".into()),
        },
        None,
    );
    let resolved = profile.finish(7, false, false, false).unwrap();
    assert_eq!(
        (
            resolved.journal_id,
            resolved.asset_id,
            resolved.grni_id,
            resolved.cogs_id
        ),
        (1, 2, 3, 99)
    );
    assert_eq!(resolved.method, "fifo");
    assert_eq!(resolved.analytic_account_id, Some(100));
    assert!(resolved.sources.contains(&("analytic", Some(9))));
}

#[test]
fn standard_cannot_post_without_a_variance_account() {
    let mut profile = Effective::default();
    profile.apply(
        Overrides {
            accounts: AccountSet {
                journal: Some(1),
                asset: Some(2),
                grni: Some(3),
                cogs: Some(4),
                adjustment: Some(5),
                variance: None,
                ..Default::default()
            },
            method: Some("standard".into()),
        },
        None,
    );
    assert!(profile.finish(1, false, false, false).is_err());
}

#[test]
fn a_live_cutover_needs_a_clean_boundary_and_an_opening_for_existing_inventory() {
    use super::validation::opening_allowed;
    assert!(opening_allowed(false, false, false, false).is_ok());
    assert!(opening_allowed(true, false, false, true).is_err());
    assert!(opening_allowed(true, false, true, false).is_err());
    assert!(opening_allowed(true, false, true, true).is_ok());
    assert!(opening_allowed(false, true, true, true).is_err());
}

#[test]
fn management_and_primary_scopes_preserve_source_ids() {
    let mut effective = Effective::default();
    effective.apply(
        Overrides {
            accounts: AccountSet {
                journal: Some(1),
                asset: Some(2),
                grni: Some(3),
                cogs: Some(4),
                adjustment: Some(5),
                extra: [Some(6), Some(7), Some(8), None, None],
                ..Default::default()
            },
            method: Some("average".into()),
        },
        Some(45),
    );
    let profile = effective.finish(8, true, true, false).unwrap();
    assert!(profile.per_site && profile.management && !profile.post_async);
    assert_eq!(profile.opening_id, Some(8));
    assert!(profile.sources.contains(&("nrv_allowance", Some(45))));
}

#[test]
fn frozen_policy_can_only_retire_earlier() {
    use super::validation::validate_end_dates;
    use erp_sdk::Date;
    let first = Date::from_ymd(2026, 12, 1).unwrap();
    let last = Date::from_ymd(2026, 12, 31).unwrap();
    assert!(validate_end_dates([None, Some(last)], first).is_ok());
    assert!(validate_end_dates([Some(first)], last).is_err());
}

#[test]
fn primary_retirement_waits_for_a_closed_day_and_no_carrying_balances() {
    use super::{resolve::require_admitting, validation::require_retirable};
    use erp_sdk::Date;
    let yesterday = Date::from_days(20);
    let today = Date::from_days(21);
    assert!(require_retirable(false, yesterday, today, false).is_ok());
    assert!(require_retirable(false, yesterday, today, true).is_err());
    assert!(require_retirable(false, today, today, false).is_err());
    assert!(require_retirable(true, yesterday, today, false).is_err());
    assert!(require_admitting(Some(yesterday)).is_err());
    assert!(require_admitting(None).is_ok());
}

#[test]
fn nonzero_method_changes_only_carry_the_same_pooled_valuation_basis() {
    for from in [
        "average",
        "periodic_average",
        "fifo",
        "standard",
        "specific",
    ] {
        for to in [
            "average",
            "periodic_average",
            "fifo",
            "standard",
            "specific",
        ] {
            let expected = from != to
                && [from, to]
                    .iter()
                    .all(|m| matches!(*m, "average" | "periodic_average"));
            assert_eq!(super::transition::supported_pair(from, to), expected);
        }
    }
}
