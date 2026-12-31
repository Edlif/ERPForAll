// SPDX-License-Identifier: MIT OR Apache-2.0
//! `account.exception.config`: what is checked in a company, and the card of its open exceptions.

use std::collections::BTreeMap;

use erp_addon_base::company_calendar::business_days;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::json;
use erp_sdk::{Operation, ValueMap};

use crate::scan::{self, Scan, WINDOW_DAYS};
use crate::{SCAN_BATCH, counted, db, notification, only_accounting_users};

/// How many days back the checks of a company start when nobody chose a date.
const FIRST_DAYS: i32 = 14;
/// The list that every figure of the card opens.
const REVIEW_ACTION: &str = "account_exceptions.action_exception_review";

/// The detection settings of a company; creating them starts the hourly checks.
#[model(
    name = "account.exception.config",
    description = "Exception Detection",
    rec_name = "company_id",
    order = "company_id",
    check_company_auto = true,
    company_access = direct(field = "company_id", branch = "exact", empty = "deny"),
    constraints = [
        ("_company", "UNIQUE (company_id)", "Exception detection is already set up for this company."),
        ("_min_impact", "CHECK (min_impact >= 0)", "Ignore below cannot be negative.")
    ]
)]
pub struct Config {
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "cascade",
        string = "Company"
    )]
    pub company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.currency",
        related = "company_id.currency_id",
        string = "Currency"
    )]
    pub currency_id: Option<RecId>,
    #[field(boolean, default = true, string = "Check entries")]
    pub enabled: bool,
    /// Entries dated earlier are not checked. An earlier date reads the older entries again.
    #[field(date, required = true, string = "Check entries from")]
    pub scan_from: Option<Date>,
    #[field(
        selection,
        selection = [("fewer", "Fewer"), ("standard", "Standard"), ("more", "More")],
        required = true,
        default = "fewer",
        string = "Findings"
    )]
    pub sensitivity: Option<Arc<str>>,
    #[field(
        monetary,
        currency_field = "currency_id",
        default = 0,
        string = "Ignore below"
    )]
    pub min_impact: Decimal,
    #[field(boolean, default = true, string = "Unusual amount")]
    pub check_amount: bool,
    #[field(boolean, default = true, string = "Unusual account")]
    pub check_account: bool,
    #[field(boolean, default = true, string = "Possible duplicate")]
    pub check_duplicate: bool,
    #[field(boolean, default = true, string = "Vendor bank account changed")]
    pub check_bank: bool,
    #[field(
        many2many,
        comodel = "account.journal",
        check_company = true,
        string = "Journals not checked"
    )]
    pub excluded_journal_ids: Vec<RecId>,
    #[field(datetime, compute = "_compute_progress", string = "Last checked")]
    pub last_scan: Option<DateTime>,
    /// Shown to everybody who reads the settings. It names what failed, such as a table or a time
    /// zone; the values of a row are in the details of a database error, which are left out.
    #[field(text, compute = "_compute_progress", string = "Last error")]
    pub last_error: Option<Arc<str>>,
    /// The last check in words, for the overview.
    #[field(text, compute = "_compute_progress", string = "Last check")]
    pub check_status: Option<Arc<str>>,
    /// The card of the overview: contract v1 of the `dashboard_card` widget.
    #[field(text, compute = "_compute_dashboard_card", string = "Exceptions")]
    pub dashboard_card: Option<Arc<str>>,
}

/// The permanent lock date of the company, the strictest one above it included.
async fn hard_lock(tx: &mut Transaction, company: i64) -> Result<Option<Date>> {
    // every posting shows these dates to its caller, who may not read the companies above
    let rows = tx
        .query(
            "SELECT max(a.hard_lock_date) FROM res_company c JOIN res_company a \
             ON a.id = ANY(string_to_array(rtrim(c.parent_path, '/'), '/')::int8[]) \
             WHERE c.id = $1",
            &[&company],
        )
        .await?;
    match rows.first() {
        Some(row) => row.try_get(0).map_err(db),
        None => Ok(None),
    }
}

async fn business_date(tx: &mut Transaction, env: &Env, company: i64) -> Result<Date> {
    business_days(tx, env, &[company])
        .await?
        .get(&company)
        .map(|day| day.date)
        .ok_or_else(|| Error::missing(format!("Company {company} is unavailable.")))
}

fn days_before(date: Date, days: i32) -> Date {
    Date::from_days(date.days() - days)
}

/// The sentence about the last check, with the time in the zone `tz`. A check that fails does not
/// move `last`.
fn check_status(last: Option<DateTime>, failed: bool, tz: &str) -> Result<String> {
    let last = match last {
        Some(at) => {
            let at = at
                .to_timezone(tz)
                .ok_or_else(|| Error::validation(format!("Unknown time zone '{tz}'.")))?;
            let (hour, minute, ..) = at.time();
            Some(format!("{} {hour:02}:{minute:02}", at.date()))
        }
        None => None,
    };
    Ok(match (last, failed) {
        (Some(at), false) => format!("Last checked {at}."),
        (Some(at), true) => format!("The last check failed. Last good check: {at}."),
        (None, false) => "Not checked yet.".to_owned(),
        (None, true) => "The last check failed. Not checked yet.".to_owned(),
    })
}

/// `(company, enabled, scan_from)` of each record: what decides whether older entries are due.
async fn starts(
    tx: &mut Transaction,
    this: &RecordSet<Config>,
) -> Result<Vec<(Option<RecId>, bool, Option<Date>)>> {
    let companies = this.mapped(tx, Config::COMPANY_ID).await?;
    let enabled = this.mapped(tx, Config::ENABLED).await?;
    let from = this.mapped(tx, Config::SCAN_FROM).await?;
    Ok(companies
        .into_iter()
        .zip(enabled)
        .zip(from)
        .map(|((company, enabled), from)| (company, enabled, from))
        .collect())
}

#[methods(Config, addon = "account_exceptions")]
impl Config {
    /// The active company, checked from two weeks ago, or from its permanent lock date when that
    /// is later.
    #[method(override)]
    async fn default_get(
        this: &RecordSet<Config>,
        tx: &mut Transaction,
        names: Vec<String>,
        sup: Super,
    ) -> Result<ValueMap> {
        let mut values: ValueMap = sup.call(tx, this.as_records(), (names.clone(),)).await?;
        let company = match values.get("company_id") {
            Some(Value::Int(id)) => Some(*id),
            _ => this.env().company_id()?,
        };
        let Some(company) = company else {
            return Ok(values);
        };
        let wants = |name: &str| names.iter().any(|n| n == name);
        if wants("company_id") {
            values.insert("company_id".to_owned(), Value::Int(company));
        }
        if wants("scan_from") && !values.contains_key("scan_from") {
            let today = business_date(tx, this.env(), company).await?;
            tx.flush().await?;
            let from = days_before(today, FIRST_DAYS);
            let from = hard_lock(tx, company)
                .await?
                .map_or(from, |lock| lock.max(from));
            values.insert("scan_from".to_owned(), Value::Date(from));
        }
        Ok(values)
    }

    /// An earlier start, and turning the checks on, read the entries from the start again.
    #[method(override)]
    async fn write(
        this: &RecordSet<Config>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        if !["company_id", "enabled", "scan_from"]
            .iter()
            .any(|name| vals.contains(name))
        {
            return sup.call(tx, this.as_records(), (vals,)).await;
        }
        let before = starts(tx, this).await?;
        let (): () = sup.call(tx, this.as_records(), (vals,)).await?;
        let restarted: Vec<i64> = before
            .into_iter()
            .zip(starts(tx, this).await?)
            .filter(|((company, enabled, from), after)| {
                after.0 != *company || (after.1 && !enabled) || after.2 < *from
            })
            .filter_map(|(_, (company, ..))| company.map(|id| id.get()))
            .collect();
        if restarted.is_empty() {
            return Ok(());
        }
        tx.flush().await?;
        scan::restart(tx, &restarted).await
    }

    #[constrains("company_id", "scan_from")]
    async fn _check_scan_from(this: &RecordSet<Config>, tx: &mut Transaction) -> Result<()> {
        tx.flush().await?;
        for (company, _, from) in starts(tx, this).await? {
            let (Some(company), Some(from)) = (company, from) else {
                continue; // both are required, which is reported on its own
            };
            let earliest = days_before(
                business_date(tx, this.env(), company.get()).await?,
                WINDOW_DAYS,
            );
            if from < earliest {
                return Err(Error::validation(format!(
                    "Entries can be checked up to {WINDOW_DAYS} days back. Choose {earliest} or a \
                     later date."
                ))
                .with_fields(["scan_from"]));
            }
            if let Some(lock) = hard_lock(tx, company.get())
                .await?
                .filter(|lock| from < *lock)
            {
                return Err(Error::validation(format!(
                    "The entries up to {lock} are locked permanently and can no longer be \
                     corrected. Choose {lock} or a later date."
                ))
                .with_fields(["scan_from"]));
            }
        }
        Ok(())
    }

    /// The job writes the position of a company by SQL and drops these values when it does.
    #[compute(depends = ["company_id"], depends_context = ["uid", "allowed_company_ids", "tz"])]
    async fn _compute_progress(
        this: &RecordSet<Config>,
        tx: &mut Transaction,
        out: &mut Assign<'_, Config>,
    ) -> Result<()> {
        let companies = this.mapped(tx, Config::COMPANY_ID).await?;
        let scans = this
            .env()
            .model::<Scan>()?
            .search(tx, &Domain::field("company_id")?.in_(real_ids(&companies)))
            .await?;
        let checked = scans.mapped(tx, Scan::COMPANY_ID).await?;
        let last = scans.mapped(tx, Scan::LAST_SCAN).await?;
        let errors = scans.mapped(tx, Scan::LAST_ERROR).await?;
        for (index, company) in companies.iter().enumerate() {
            let scan = company.and_then(|id| checked.iter().position(|c| *c == Some(id)));
            let last = scan.and_then(|i| last[i]);
            let error = scan.and_then(|i| errors[i].clone());
            let status = check_status(last, error.is_some(), this.env().tz())?;
            out.set(index, Config::LAST_SCAN, last)?;
            out.set(index, Config::LAST_ERROR, error)?;
            out.set(index, Config::CHECK_STATUS, Some(Arc::<str>::from(status)))?;
        }
        Ok(())
    }

    /// The open exceptions of each company: one figure for each kind and one for those with a
    /// high confidence, all from one grouped read under the reader's own rights. "High confidence"
    /// is English only, like the sentences of `texts`.
    #[compute(depends = ["company_id"], depends_context = ["uid", "allowed_company_ids", "lang"])]
    async fn _compute_dashboard_card(
        this: &RecordSet<Config>,
        tx: &mut Transaction,
        out: &mut Assign<'_, Config>,
    ) -> Result<()> {
        let companies = this.mapped(tx, Config::COMPANY_ID).await?;
        let currencies = this.mapped(tx, Config::CURRENCY_ID).await?;
        let groups = this
            .env()
            .records("account.exception")?
            ._read_group(
                tx,
                ReadGroup::new(Domain::and([
                    Domain::field("company_id")?.in_(real_ids(&companies)),
                    Domain::field("state")?.eq("open"),
                ]))
                .groupby(["company_id", "kind", "confidence"])
                .aggregates(["__count", "impact:sum"]),
            )
            .await?;
        let lang = this.env().lang().unwrap_or("en_US").to_owned();
        let kinds = tx
            .selection_labels_for_lang("account.exception", "kind", &lang)
            .await?;
        // by company and by the condition of the figure
        let mut open: BTreeMap<(i64, &str, Arc<str>), (i64, Decimal)> = BTreeMap::new();
        for row in 0..groups.len() {
            let company = groups.column(0)[row]
                .record_id()
                .ok_or_else(|| Error::invariant("An exception has no company."))?
                .get();
            let count = match &groups.column(3)[row] {
                GroupValue::Int(count) => *count,
                other => return Err(unexpected("count", other)),
            };
            let impact = match &groups.column(4)[row] {
                GroupValue::Decimal(impact) => *impact,
                GroupValue::Null | GroupValue::False => Decimal::ZERO,
                other => return Err(unexpected("impact", other)),
            };
            for (column, field) in [(1, "kind"), (2, "confidence")] {
                let GroupValue::Str(value) = &groups.column(column)[row] else {
                    return Err(unexpected(field, &groups.column(column)[row]));
                };
                let sum = open.entry((company, field, value.clone())).or_default();
                sum.0 += count;
                sum.1 += impact;
            }
        }
        for (index, company) in companies.iter().enumerate() {
            let Some(company) = company.filter(|id| !id.is_new()) else {
                continue; // settings that are not saved yet have no exceptions
            };
            let stat = |label: &str, field: &'static str, value: &str| {
                let (count, impact) = open
                    .get(&(company.get(), field, value.into()))
                    .copied()
                    .unwrap_or_default();
                json!({
                    "label": label,
                    "count": count,
                    "amount": impact.to_string(),
                    "currency_id": currencies[index].map(|id| id.get()),
                    "action": REVIEW_ACTION,
                    "domain": [
                        ["company_id", "=", company.get()],
                        ["state", "=", "open"],
                        [field, "=", value],
                    ],
                    "context": {},
                    "tone": if field == "confidence" && count > 0 { "warning" } else { "neutral" },
                })
            };
            let mut stats: Vec<_> = kinds
                .iter()
                .map(|(kind, label)| stat(label, "kind", kind))
                .collect();
            stats.push(stat("High confidence", "confidence", "high"));
            let card = json!({"v": 1, "buttons": [], "stats": stats, "chart": null});
            out.set(
                index,
                Config::DASHBOARD_CARD,
                Some(Arc::<str>::from(card.to_string())),
            )?;
        }
        Ok(())
    }

    /// Checks the next entries of the company now, with the code of the hourly job.
    #[method]
    #[rpc(effect = write)]
    async fn action_check_now(this: &RecordSet<Config>, tx: &mut Transaction) -> Result<Value> {
        let config = this.ensure_one()?;
        only_accounting_users(tx, this.env(), "check entries").await?;
        config
            .as_records()
            .check_access(tx, Operation::Read)
            .await?;
        if !config.get(tx, Config::ENABLED).await? {
            return Err(Error::user("Turn on Check entries first."));
        }
        let limit = erp_sdk::params::get_int(tx, &crate::ADDON, SCAN_BATCH).await?;
        tx.flush().await?;
        let companies = scan::companies(tx, "c.id = $1", config.as_records().int()?).await?;
        let company = companies
            .first()
            .ok_or_else(|| Error::missing("These settings no longer exist."))?;
        let Some(cursor) = scan::lock(tx, company).await? else {
            return Err(Error::user("A check is running, try again in a minute."));
        };
        let chunk = scan::chunk(tx, company, &cursor, limit).await?;
        let waiting = scan::waiting(tx, company, &chunk).await?;
        let mut message = format!(
            "Checked {}, {} found.",
            counted(chunk.checked, "entry", "entries"),
            counted(chunk.found, "exception", "exceptions"),
        );
        if waiting > 0 {
            message.push_str(&format!(
                " About {} still waiting; the hourly check continues.",
                counted(waiting, "entry is", "entries are"),
            ));
        }
        Ok(Value::Json(Arc::new(notification(&message))))
    }
}

fn real_ids(records: &[Option<RecId>]) -> Vec<i64> {
    records
        .iter()
        .flatten()
        .filter(|id| !id.is_new())
        .map(|id| id.get())
        .collect()
}

fn unexpected(what: &str, value: &GroupValue) -> Error {
    Error::invariant(format!("The {what} of a group of exceptions is {value:?}."))
}
