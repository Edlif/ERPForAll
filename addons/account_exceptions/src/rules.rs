// SPDX-License-Identifier: MIT OR Apache-2.0
//! What counts as unusual or as a copy, and how sure the check is of it. Pure functions of the
//! facts that `history` and `copies` read.

use erp_sdk::prelude::*;

/// Fewest earlier lines that say what is usual.
pub const MIN_HISTORY: i64 = 8;

/// `mantissa / 10^scale`.
const fn dec(mantissa: u32, scale: u32) -> Decimal {
    Decimal::from_parts(mantissa, 0, 0, false, scale)
}

/// How far from the usual a line must be, by the setting "Findings".
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Distance from the median, in spreads.
    distance: Decimal,
    /// How many times the usual value, or that part of it.
    pub(crate) ratio: Decimal,
    /// The part of the earlier lines that the usual account holds.
    pub(crate) share: Decimal,
    /// The largest part that the line's own account may hold.
    rare: Decimal,
}

impl Limits {
    pub fn of(sensitivity: &str) -> Result<Self> {
        let (distance, ratio, share, rare) = match sensitivity {
            "fewer" => (dec(50, 1), dec(20, 1), dec(97, 2), Decimal::ZERO),
            "standard" => (dec(35, 1), dec(15, 1), dec(90, 2), Decimal::ZERO),
            "more" => (dec(30, 1), dec(135, 2), dec(80, 2), dec(5, 2)),
            other => {
                return Err(Error::programming(format!(
                    "account.exception.config: no limits for the setting {other}"
                )));
            }
        };
        Ok(Self {
            distance,
            ratio,
            share,
            rare,
        })
    }
}

/// What the compared lines have in common.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    PartnerProduct,
    Product,
    Partner,
    Journal,
}

impl Match {
    /// The value of the field "Compared With".
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::PartnerProduct => "partner_product",
            Self::Product => "product",
            Self::Partner => "partner",
            Self::Journal => "journal",
        }
    }
}

/// A line next to the earlier lines it is compared with. Logarithms and the spread have six
/// decimals and the ratio four, so that a limit is met or not on what is stored.
#[derive(Clone, Debug)]
pub struct AmountFacts {
    pub basis: Match,
    /// Lines compared with.
    pub count: i64,
    /// Natural logarithm of the line's value, and of the usual one.
    pub log: Decimal,
    pub median: Decimal,
    /// Spread of the logarithms.
    pub sigma: Decimal,
    /// The value divided by the usual one.
    pub ratio: Decimal,
    /// The value: a price for each unit, or an amount.
    pub measure: Decimal,
    /// The highest value compared with.
    pub highest: Decimal,
    /// Lines of earlier documents within 10% of the value.
    pub precedents: i64,
    /// A reviewer accepted this value.
    pub accepted: bool,
    /// The difference from the usual amount.
    pub impact: Decimal,
}

/// The score of a line whose amount is unusual.
pub fn unusual_amount(facts: &AmountFacts, limits: &Limits, least: Decimal) -> Option<i32> {
    let distance = (facts.log - facts.median).abs() / facts.sigma;
    let high = facts.ratio >= limits.ratio;
    // a price can be too low; small amounts next to larger ones are ordinary
    let low = matches!(facts.basis, Match::PartnerProduct | Match::Product)
        && facts.ratio * limits.ratio <= Decimal::ONE;
    let precedent = (dec(3, 2) * Decimal::from(facts.count))
        .ceil()
        .max(Decimal::TWO);
    if facts.count < MIN_HISTORY
        || distance < limits.distance
        || !(high || low)
        || Decimal::from(facts.precedents) >= precedent
        || facts.accepted
        || facts.impact < least
    {
        return None;
    }
    let mut score =
        Decimal::from(50) + Decimal::from(5) * (distance.min(Decimal::TEN) - dec(35, 1));
    score += Decimal::from(match facts.count {
        30.. => 10,
        15.. => 6,
        _ => 3,
    });
    score += Decimal::from(match facts.basis {
        Match::PartnerProduct => 8,
        Match::Product | Match::Partner => 3,
        Match::Journal => -5,
    });
    // a zero too many, or a decimal point in the wrong place
    let places = (facts.log - facts.median) / dec(2_302_585, 6);
    if !places.round().is_zero() && (places - places.round()).abs() <= dec(128, 4) {
        score += Decimal::TEN;
    }
    if facts.measure > Decimal::TEN * facts.highest {
        score += Decimal::TEN;
    }
    points(score)
}

/// The accounts that the lines like this one were posted to.
#[derive(Clone, Copy, Debug)]
pub struct AccountFacts {
    /// Lines compared with.
    pub count: i64,
    /// Those on the usual account, which is not the line's.
    pub usual: i64,
    /// Those of earlier documents on the line's account.
    pub uses: i64,
    /// The partner has earlier documents of this family on the line's account, whatever the
    /// product.
    pub known: bool,
}

/// The score of a line on an unusual account.
pub fn unusual_account(facts: &AccountFacts, limits: &Limits) -> Option<i32> {
    let count = Decimal::from(facts.count);
    if facts.count < MIN_HISTORY
        || Decimal::from(facts.usual) < limits.share * count
        || Decimal::from(facts.uses) > limits.rare * count
        || facts.known
    {
        return None;
    }
    let chance = Decimal::from(facts.uses + 1) / Decimal::from(facts.count + 2);
    points(Decimal::ONE_HUNDRED - Decimal::from(400) * chance)
}

/// A vendor document next to an earlier one of the same vendor and total.
#[derive(Clone, Copy, Debug)]
pub struct CopyFacts<'a> {
    /// Days between the dates of the two.
    pub days: i32,
    /// The fewest days between two charges of this amount before.
    pub rhythm: Option<i32>,
    /// Both have the same products, quantities and prices.
    pub same_lines: bool,
    /// The numbers of the vendor; empty for none.
    pub references: [&'a str; 2],
}

/// The score of a document that may be a second copy of the earlier one.
pub fn possible_copy(facts: &CopyFacts<'_>) -> Option<i32> {
    // A charge that comes back is no copy. The tenth less lets a month have 28 days after one of
    // 31.
    if facts.rhythm.is_some_and(|days| 10 * facts.days >= 9 * days) {
        return None;
    }
    let same_day = facts.days == 0;
    Some(if facts.same_lines && same_day {
        90
    } else if facts.same_lines || same_day && alike(facts.references) {
        70
    } else {
        50
    })
}

/// The letters and digits of one number are in the other one.
fn alike(references: [&str; 2]) -> bool {
    let [one, other] = references.map(|text| {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    });
    !one.is_empty() && !other.is_empty() && (one.contains(&other) || other.contains(&one))
}

/// From 0 to 100, half a point rounded up.
fn points(score: Decimal) -> Option<i32> {
    let score = (score + dec(5, 1))
        .floor()
        .clamp(Decimal::ZERO, Decimal::ONE_HUNDRED);
    i32::try_from(score).ok()
}

pub fn confidence(score: i32) -> &'static str {
    match score {
        80.. => "high",
        65.. => "medium",
        _ => "low",
    }
}
