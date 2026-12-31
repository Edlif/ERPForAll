// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sentences of a finding, built from its stored facts when somebody reads them, with numbers
//! in the reader's format. The sentences are English only: the server has no translation of code
//! strings yet.

use std::collections::BTreeMap;

use erp_addon_base::company_calendar::business_day_at;
use erp_addon_base::format_float;
use erp_sdk::Operation;
use erp_sdk::prelude::*;

use crate::db;
use crate::finding::Exception;

const FACTS: [&str; 20] = [
    "kind",
    "currency_id",
    "move_id",
    "move_line_id",
    "move_type",
    "partner_id",
    "account_id",
    "expected_account_id",
    "related_move_id",
    "partner_bank_id",
    "amount",
    "expected_amount",
    "ratio",
    "basis_level",
    "basis_count",
    "bank_named",
    "bank_number",
    "bank_previous",
    "changed_on",
    "changed_by",
];

/// The stored facts of one finding; a link reads as its target's id and name.
pub(crate) struct Facts(pub(crate) BTreeMap<String, Value>);

impl Facts {
    pub(crate) fn text(&self, field: &str) -> Option<&str> {
        match self.0.get(field) {
            Some(Value::Str(text)) if !text.is_empty() => Some(text),
            _ => None,
        }
    }

    pub(crate) fn id(&self, field: &str) -> Option<i64> {
        match self.0.get(field) {
            Some(Value::List(link)) => match link.first() {
                Some(Value::Int(id)) => Some(*id),
                _ => None,
            },
            _ => None,
        }
    }

    /// The name of a link, or `missing` when it is empty.
    fn name<'a>(&'a self, field: &str, missing: &'a str) -> &'a str {
        match self.0.get(field) {
            Some(Value::List(link)) => match link.get(1) {
                Some(Value::Str(name)) if !name.is_empty() => name,
                _ => missing,
            },
            _ => missing,
        }
    }

    fn number(&self, field: &str) -> Decimal {
        match self.0.get(field) {
            Some(Value::Decimal(number)) => *number,
            Some(Value::Int(number)) => Decimal::from(*number),
            _ => Decimal::ZERO,
        }
    }

    fn party(&self) -> &'static str {
        match self.text("move_type") {
            Some(kind) if kind.starts_with("in_") => "vendor",
            Some(kind) if kind.starts_with("out_") => "customer",
            _ => "partner",
        }
    }

    /// What the compared entries share with this one.
    fn basis(&self) -> String {
        match self.text("basis_level") {
            Some("partner_product") => format!("this {} and product", self.party()),
            Some("product") => "this product".to_owned(),
            Some("journal") => "this account and journal".to_owned(),
            _ => format!("this {}", self.party()),
        }
    }

    fn line(&self) -> String {
        match self.name("move_line_id", "").lines().next() {
            Some(label) => format!("Line \"{label}\""),
            None => "A line".to_owned(),
        }
    }
}

/// How the reader writes numbers, and the currencies of the findings.
struct Numbers {
    grouping: String,
    thousands: String,
    point: String,
    /// Decimals, symbol, and whether the symbol comes first.
    currencies: BTreeMap<i64, (usize, String, bool)>,
}

impl Numbers {
    async fn load(tx: &mut Transaction, env: &Env, currencies: &[i64]) -> Result<Self> {
        let language = env
            .lang()
            .filter(|code| !code.is_empty())
            .unwrap_or("en_US");
        let rows = tx
            .query(
                "SELECT grouping::text, COALESCE(thousands_sep, '')::text, decimal_point::text \
                 FROM res_lang WHERE code = $1::text",
                &[&language],
            )
            .await?;
        let row = rows.first().ok_or_else(|| {
            Error::validation(format!("The language {language} is not installed."))
        })?;
        let mut numbers = Self {
            grouping: row.try_get(0).map_err(db)?,
            thousands: row.try_get(1).map_err(db)?,
            point: row.try_get(2).map_err(db)?,
            currencies: BTreeMap::new(),
        };
        for row in tx
            .query(
                "SELECT id::int8, COALESCE(decimal_places, 2)::int4, COALESCE(symbol, name)::text, \
                        position = 'before' \
                 FROM res_currency WHERE id = ANY($1::int8[])",
                &[&currencies],
            )
            .await?
        {
            let decimals: i32 = row.try_get(1).map_err(db)?;
            let first: Option<bool> = row.try_get(3).map_err(db)?;
            numbers.currencies.insert(
                row.try_get(0).map_err(db)?,
                (
                    usize::try_from(decimals)
                        .map_err(|_| Error::invariant("Invalid currency decimals."))?,
                    row.try_get(2).map_err(db)?,
                    first.unwrap_or(false),
                ),
            );
        }
        Ok(numbers)
    }

    fn plain(&self, number: Decimal, decimals: usize) -> Result<String> {
        format_float(
            number
                .to_string()
                .parse()
                .map_err(|_| Error::invariant("A finding holds an invalid number."))?,
            decimals,
            &self.grouping,
            &self.thousands,
            &self.point,
        )
    }

    /// The amount in the company currency, its parts joined by a no-break space.
    fn money(&self, facts: &Facts, field: &str) -> Result<String> {
        let (decimals, symbol, first) = facts
            .id("currency_id")
            .and_then(|id| self.currencies.get(&id))
            .ok_or_else(|| Error::invariant("A finding has no currency."))?;
        let number = self.plain(facts.number(field), *decimals)?;
        Ok(if *first {
            format!("{symbol}\u{a0}{number}")
        } else {
            format!("{number}\u{a0}{symbol}")
        })
    }

    /// `12.2`, `1.35` or `0.083`: as many decimals as say something.
    fn factor(&self, ratio: Decimal) -> Result<String> {
        let short = if ratio >= Decimal::TEN {
            ratio.round_dp(1)
        } else if ratio >= Decimal::ONE {
            ratio.round_dp(2)
        } else {
            ratio.round_sf(2).unwrap_or(ratio)
        }
        .normalize();
        self.plain(
            short,
            usize::try_from(short.scale())
                .map_err(|_| Error::invariant("Invalid number of decimals."))?,
        )
    }
}

/// The last four characters of an account number.
fn ending(number: &str) -> String {
    let skipped = number.chars().count().saturating_sub(4);
    number.chars().skip(skipped).collect()
}

/// The short reason and the full summary of one finding.
fn sentences(
    facts: &Facts,
    numbers: &Numbers,
    bank: Option<&str>,
    changed: Option<Date>,
) -> Result<(String, String)> {
    let count = facts.number("basis_count");
    let used = format!("({count} entries)");
    Ok(match facts.text("kind") {
        Some("amount") => {
            let usual = format!(
                "{} times the usual {}",
                numbers.factor(facts.number("ratio"))?,
                numbers.money(facts, "expected_amount")?,
            );
            (
                format!("{usual} {used}"),
                format!(
                    "{} is {}: {usual} for {} {used}.",
                    facts.line(),
                    numbers.money(facts, "amount")?,
                    facts.basis(),
                ),
            )
        }
        Some("account") => {
            let usual = facts.name("expected_account_id", "another account");
            (
                format!("Usually {usual} {used}"),
                format!(
                    "{} is posted to {}. The usual account for {} is {usual} {used}.",
                    facts.line(),
                    facts.name("account_id", "an account"),
                    facts.basis(),
                ),
            )
        }
        Some("duplicate") => {
            let (party, other) = (
                facts.party(),
                facts.name("related_move_id", "another document"),
            );
            (
                format!("Same {party} and total as {other}"),
                format!(
                    "{} has the same {party}, currency and total ({}) as {other}. Check whether \
                     the same document was entered twice.",
                    facts.name("move_id", "This document"),
                    numbers.money(facts, "amount")?,
                ),
            )
        }
        Some("bank") => {
            let number = ending(facts.text("bank_number").unwrap_or_default());
            let (event, reason, detail) = match facts.text("bank_previous") {
                None => (
                    "was added or changed",
                    format!("New or changed account ending in {number}"),
                    format!("It ends in {number}, and no earlier number is known."),
                ),
                Some(before) if Some(before) == facts.text("bank_number") => (
                    "has another holder or owner since a change",
                    format!("Other holder or owner, account ending in {number}"),
                    format!("It ends in {number}."),
                ),
                Some(before) => {
                    let before = ending(before);
                    (
                        "changed",
                        format!("Number ends in {number}, before in {before}"),
                        format!("The number ends in {number}, before it ended in {before}."),
                    )
                }
            };
            let bank = bank.map(|name| format!(" at {name}")).unwrap_or_default();
            let on = changed.map(|day| format!(" on {day}")).unwrap_or_default();
            let by = match facts.name("changed_by", "") {
                "" => String::new(),
                name => format!(" by {name}"),
            };
            let document = if matches!(facts.0.get("bank_named"), Some(Value::Bool(true))) {
                "This document names it as the recipient bank."
            } else {
                "This document does not name the account, but a payment can still choose it."
            };
            (
                reason,
                format!(
                    "The bank account of {}{bank} {event}{on}{by}. {detail} {document} Confirm the \
                     account with the vendor through a known contact before you pay.",
                    facts.name("partner_id", "the vendor"),
                ),
            )
        }
        other => {
            return Err(Error::programming(format!(
                "account.exception: no sentence for the type {other:?}"
            )));
        }
    })
}

#[methods(Exception, addon = "account_exceptions")]
impl Exception {
    #[compute(depends = ["kind", "move_id"], depends_context = ["lang"])]
    async fn _compute_display_name(
        this: &RecordSet<Exception>,
        tx: &mut Transaction,
        out: &mut Assign<'_, Exception>,
    ) -> Result<()> {
        let lang = this.env().lang().unwrap_or("en_US").to_owned();
        let labels: BTreeMap<String, String> = tx
            .selection_labels_for_lang("account.exception", "kind", &lang)
            .await?
            .into_iter()
            .collect();
        let documents = this.as_records().read(tx, &["move_id", "kind"]).await?;
        for (index, facts) in documents.into_iter().map(Facts).enumerate() {
            let kind = facts.text("kind").unwrap_or_default();
            let label = labels.get(kind).map_or(kind, String::as_str);
            let name = format!("{} - {label}", facts.name("move_id", "Document"));
            out.set(index, Exception::DISPLAY_NAME, Some(Arc::<str>::from(name)))?;
        }
        Ok(())
    }

    #[compute(depends = [
        "kind", "currency_id", "move_id", "move_line_id", "move_type", "partner_id", "account_id",
        "expected_account_id", "related_move_id", "partner_bank_id", "amount", "expected_amount",
        "ratio", "basis_level", "basis_count", "bank_named", "bank_number", "bank_previous",
        "changed_on", "changed_by"
    ], depends_context = ["lang", "tz", "uid", "allowed_company_ids"])]
    async fn _compute_texts(
        this: &RecordSet<Exception>,
        tx: &mut Transaction,
        out: &mut Assign<'_, Exception>,
    ) -> Result<()> {
        let rows: Vec<Facts> = this
            .as_records()
            .read(tx, &FACTS)
            .await?
            .into_iter()
            .map(Facts)
            .collect();
        let currencies: Vec<i64> = rows
            .iter()
            .filter_map(|row| row.id("currency_id"))
            .collect();
        let numbers = Numbers::load(tx, this.env(), &currencies).await?;
        let banks = this
            .env()
            .records("res.partner.bank")?
            .browse(rows.iter().filter_map(|row| row.id("partner_bank_id")))?
            .filtered_access(tx, Operation::Read)
            .await?;
        let banks: BTreeMap<i64, Cell> = banks
            .ids()
            .into_iter()
            .zip(banks.cells(tx, "bank_name").await?)
            .collect();
        for (index, facts) in rows.iter().enumerate() {
            let bank = match facts.id("partner_bank_id").and_then(|id| banks.get(&id)) {
                Some(Cell::Str(name)) if !name.is_empty() => Some(&**name),
                _ => None,
            };
            let changed = match facts.0.get("changed_on") {
                Some(Value::DateTime(at)) => Some(business_day_at(*at, this.env().tz())?.date),
                _ => None,
            };
            let (reason, summary) = sentences(facts, &numbers, bank, changed)?;
            out.set(index, Exception::REASON, Some(Arc::<str>::from(reason)))?;
            out.set(index, Exception::SUMMARY, Some(Arc::<str>::from(summary)))?;
        }
        Ok(())
    }
}
