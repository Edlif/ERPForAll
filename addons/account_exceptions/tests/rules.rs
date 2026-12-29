// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where the rules of the check begin to raise a finding, and how sure they are of it.
#![allow(clippy::unwrap_used, reason = "tests")]

use erp_addon_account_exceptions::rules::{
    AccountFacts, AmountFacts, CopyFacts, Limits, Match, confidence, possible_copy,
    unusual_account, unusual_amount,
};
use erp_sdk::prelude::*;

fn dec(value: &str) -> Decimal {
    value.parse().unwrap()
}

fn limits(sensitivity: &str) -> Limits {
    Limits::of(sensitivity).unwrap()
}

/// A line of `ratio` times the usual value, `log` being the logarithm of that ratio.
fn line(basis: Match, count: i64, ratio: &str, log: &str, sigma: &str) -> AmountFacts {
    AmountFacts {
        basis,
        count,
        log: dec("8.5") + dec(log),
        median: dec("8.5"),
        sigma: dec(sigma),
        ratio: dec(ratio),
        measure: dec(ratio) * dec("100"),
        highest: dec("5000"),
        precedents: 0,
        accepted: false,
        impact: dec("500"),
    }
}

/// 2.5 times the usual price of 30 earlier lines.
fn plain() -> AmountFacts {
    line(Match::PartnerProduct, 30, "2.5", "0.916291", "0.1")
}

fn score(facts: &AmountFacts, sensitivity: &str) -> Option<i32> {
    unusual_amount(facts, &limits(sensitivity), Decimal::ZERO)
}

#[test]
fn an_amount_is_unusual_from_the_ratio_and_the_distance_of_the_sensitivity() {
    // (sensitivity, first ratio that counts, its logarithm, last one that does not)
    for (sensitivity, first, log, last) in [
        ("fewer", "2.0000", "0.693147", "1.9999"),
        ("standard", "1.5000", "0.405465", "1.4999"),
        ("more", "1.3500", "0.300105", "1.3499"),
    ] {
        let at = line(Match::PartnerProduct, 30, first, log, "0.1");
        assert!(score(&at, sensitivity).is_some(), "{sensitivity}");
        let below = line(Match::PartnerProduct, 30, last, log, "0.1");
        assert_eq!(score(&below, sensitivity), None, "{sensitivity}");
    }
    // the distance in spreads: 0.75 / 0.15 is 5, 0.75 / 0.150001 is less
    for (sensitivity, sigma, wider) in [
        ("fewer", "0.150000", "0.150001"),
        ("standard", "0.214285", "0.214286"),
        ("more", "0.250000", "0.250001"),
    ] {
        let at = line(Match::PartnerProduct, 30, "2.1170", "0.75", sigma);
        assert!(score(&at, sensitivity).is_some(), "{sensitivity}");
        let below = line(Match::PartnerProduct, 30, "2.1170", "0.75", wider);
        assert_eq!(score(&below, sensitivity), None, "{sensitivity}");
    }
    assert!(Limits::of("quiet").is_err());
}

#[test]
fn a_low_value_is_unusual_for_a_price_and_not_for_an_amount() {
    for basis in [Match::PartnerProduct, Match::Product] {
        assert!(score(&line(basis, 30, "0.5000", "-0.693147", "0.1"), "fewer").is_some());
        assert_eq!(
            score(&line(basis, 30, "0.5001", "-0.692947", "0.1"), "fewer"),
            None
        );
    }
    for basis in [Match::Partner, Match::Journal] {
        assert_eq!(
            score(&line(basis, 30, "0.0100", "-4.605170", "0.1"), "more"),
            None
        );
        assert!(score(&line(basis, 30, "2.5", "0.916291", "0.1"), "fewer").is_some());
    }
}

#[test]
fn a_value_that_occurred_before_or_was_accepted_is_not_unusual() {
    // two earlier ones, or three in a hundred when that is more
    for (count, enough) in [(8, 2), (66, 2), (67, 3), (100, 3), (101, 4)] {
        let seen = |precedents| AmountFacts {
            count,
            precedents,
            ..plain()
        };
        assert!(score(&seen(enough - 1), "fewer").is_some(), "{count}");
        assert_eq!(score(&seen(enough), "fewer"), None, "{count}");
    }
    let accepted = AmountFacts {
        accepted: true,
        ..plain()
    };
    assert_eq!(score(&accepted, "more"), None);
}

#[test]
fn too_little_history_and_a_small_difference_raise_nothing() {
    let short = AmountFacts {
        count: 7,
        ..plain()
    };
    assert_eq!(score(&short, "more"), None);
    let at = |least: &str| unusual_amount(&plain(), &limits("fewer"), dec(least));
    assert!(at("500").is_some());
    assert_eq!(at("500.01"), None);
}

#[test]
fn the_score_of_an_amount_grows_with_distance_history_and_a_slipped_zero() {
    use Match::{Journal, Partner, PartnerProduct, Product};
    for (basis, count, ratio, log, expected, label) in [
        // the worked cases of the rule
        (PartnerProduct, 30, "1.5000", "0.405465", 71, "medium"),
        (PartnerProduct, 30, "2.0000", "0.693147", 85, "high"),
        (Product, 8, "1.5000", "0.405465", 59, "low"),
        (Product, 8, "2.0000", "0.693147", 73, "medium"),
        // 88.5 is rounded up
        (Product, 8, "3.0000", "1.098612", 89, "high"),
        (Partner, 15, "2.0000", "0.693147", 76, "medium"),
        (Partner, 14, "2.0000", "0.693147", 73, "medium"),
        (PartnerProduct, 29, "2.0000", "0.693147", 81, "high"),
        (Journal, 30, "2.0000", "0.693147", 72, "medium"),
        // a slipped zero, up to 3% off, and a price typed ten times too low
        (Journal, 11, "10.0000", "2.302585", 91, "high"),
        (Journal, 11, "10.2900", "2.331173", 91, "high"),
        (Journal, 11, "10.3100", "2.333114", 81, "high"),
        (Product, 8, "0.1000", "-2.302585", 99, "high"),
        (PartnerProduct, 30, "10.0000", "2.302585", 100, "high"),
    ] {
        let found = score(&line(basis, count, ratio, log, "0.1"), "standard").unwrap();
        assert_eq!(found, expected, "{basis:?} {count} {ratio}");
        assert_eq!(confidence(found), label);
    }
    // more than ten times the highest value so far
    let above = AmountFacts {
        measure: dec("1000.01"),
        highest: dec("100"),
        ..line(Journal, 11, "4.0000", "1.386294", "0.3")
    };
    let at = AmountFacts {
        measure: dec("1000"),
        ..above.clone()
    };
    assert_eq!(score(&at, "standard"), Some(54));
    assert_eq!(score(&above, "standard"), Some(64));
    assert_eq!(
        [64, 65, 79, 80].map(confidence),
        ["low", "medium", "medium", "high"]
    );
}

#[test]
fn an_account_is_unusual_when_another_one_holds_the_history() {
    let facts = |count, usual, uses| AccountFacts {
        count,
        usual,
        uses,
        known: false,
    };
    let score =
        |facts: AccountFacts, sensitivity: &str| unusual_account(&facts, &limits(sensitivity));
    for (sensitivity, share) in [("fewer", 97), ("standard", 90), ("more", 80)] {
        assert!(score(facts(100, share, 0), sensitivity).is_some());
        assert_eq!(score(facts(100, share - 1, 0), sensitivity), None);
    }
    // only the widest setting looks at an account that was used now and then
    for sensitivity in ["fewer", "standard"] {
        assert_eq!(score(facts(100, 99, 1), sensitivity), None);
    }
    assert!(score(facts(100, 95, 5), "more").is_some());
    assert_eq!(score(facts(100, 94, 6), "more"), None);
    // the more lines on the usual account, the surer
    for (count, expected) in [(7, None), (8, Some(60)), (18, Some(80)), (30, Some(88))] {
        assert_eq!(score(facts(count, count, 0), "fewer"), expected);
    }
    // the partner is billed on this account for something else
    let known = AccountFacts {
        known: true,
        ..facts(100, 100, 0)
    };
    assert_eq!(score(known, "more"), None);
}

/// The later document, `days` from the earlier one, with the same lines.
fn copy(days: i32, rhythm: Option<i32>) -> CopyFacts<'static> {
    CopyFacts {
        days,
        rhythm,
        same_lines: true,
        references: ["", ""],
    }
}

#[test]
fn a_charge_that_comes_back_in_its_rhythm_is_no_copy() {
    // the vendor never charged this amount twice before
    assert_eq!(possible_copy(&copy(31, None)), Some(70));
    // the shortest distance so far, and the distance of this one
    for (rhythm, days, recurring) in [
        (31, 31, true),
        // a month of 28 days between months of 31
        (31, 28, true),
        (31, 27, false),
        (30, 27, true),
        (7, 7, true),
        (7, 6, false),
        (1, 1, true),
        (1, 0, false),
        (0, 0, true),
        (0, 5, true),
    ] {
        let score = possible_copy(&copy(days, Some(rhythm)));
        assert_eq!(score.is_none(), recurring, "{days} days after {rhythm}");
    }
}

#[test]
fn a_copy_is_as_sure_as_its_lines_its_date_and_its_number() {
    let score = |days: i32, same_lines: bool, references: [&str; 2]| {
        let facts = CopyFacts {
            days,
            rhythm: None,
            same_lines,
            references,
        };
        possible_copy(&facts).map(|score| (score, confidence(score)))
    };
    assert_eq!(score(0, true, ["", ""]), Some((90, "high")));
    assert_eq!(score(1, true, ["7", "7"]), Some((70, "medium")));
    for (references, alike) in [
        (["INV/77", "inv 77"], true),
        (["77", "INV-77"], true),
        (["INV-77-A", "INV77"], true),
        (["INV-77", "INV-78"], false),
        (["", ""], false),
        (["-", "INV-77"], false),
    ] {
        let expected = if alike { (70, "medium") } else { (50, "low") };
        assert_eq!(
            score(0, false, references),
            Some(expected),
            "{references:?}"
        );
        // a number says nothing on another day
        assert_eq!(score(1, false, references), Some((50, "low")));
    }
}
