// SPDX-License-Identifier: MIT OR Apache-2.0
//! The check itself: which posted entries a company still has to have read, in the order they were
//! posted, and how far it got (`account.exception.scan`).
//!
//! Every statement here is SQL that names its company. The job's user is therefore a member of no
//! company it checks and holds no accounting right; "Check now" checks its caller first.

use erp_addon_base::company_calendar::business_day_at;
use erp_sdk::jobs::{StepArgs, StepOutcome};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::json;
use erp_sdk::{BigInt, ErrorKind};

use crate::rules::Limits;
use crate::{banks, copies, db, detect, store};

/// How many days before the business date an entry may be dated to be checked.
pub(crate) const WINDOW_DAYS: i32 = 92;
/// A write becomes visible when its transaction commits, but carries the time that one started.
/// The 15 minutes let it commit before the check reads past that time: no transaction that posts
/// an entry or changes a bank account is expected to live longer.
const SETTLED: &str = "now() AT TIME ZONE 'UTC' - interval '15 minutes'";
/// Longest error kept on a company.
const ERROR_CHARS: usize = 2000;

/// How far the checks of a company got. The job writes it, by SQL; nobody else does.
#[model(
    name = "account.exception.scan",
    description = "Exception Check Progress",
    rec_name = "company_id",
    company_access = direct(field = "company_id", branch = "exact", empty = "deny"),
    constraints = [("_company", "UNIQUE (company_id)", "The checks of a company have one position.")]
)]
pub struct Scan {
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        readonly = true,
        index = false,
        ondelete = "cascade",
        string = "Company"
    )]
    pub company_id: Option<RecId>,
    /// When the last entry read was posted; empty to start again from the oldest date.
    #[field(datetime, readonly = true, string = "Read Up To")]
    pub mark: Option<DateTime>,
    /// The last entry read among those posted at `mark`.
    #[field(bigint, readonly = true, string = "Last Entry Read")]
    pub after_id: Option<BigInt>,
    /// Vendor bank accounts written until then are compared with their verified values.
    #[field(datetime, readonly = true, string = "Bank Accounts Read Up To")]
    pub bank_mark: Option<DateTime>,
    #[field(datetime, readonly = true, string = "Last Checked")]
    pub last_scan: Option<DateTime>,
    /// Why the last check of this company failed; empty after a good one.
    #[field(text, readonly = true, string = "Last Error")]
    pub last_error: Option<Arc<str>>,
}

/// A company to check, as [`companies`] reads it.
pub(crate) struct Company {
    pub(crate) id: i64,
    pub(crate) scan_from: Date,
    pub(crate) time_zone: String,
    now: DateTime,
    pub(crate) currency_id: i64,
    pub(crate) decimals: i32,
    pub(crate) limits: Limits,
    pub(crate) min_impact: Decimal,
    pub(crate) check_amount: bool,
    pub(crate) check_account: bool,
    check_duplicate: bool,
    check_bank: bool,
    pub(crate) excluded_journals: Vec<i64>,
}

/// Where the reading of a company goes on.
#[derive(Clone, Copy)]
pub(crate) struct Cursor {
    mark: Option<DateTime>,
    after: Option<i64>,
    /// Bank accounts written before it were compared; empty when none ever was.
    bank_mark: Option<DateTime>,
}

/// What one chunk of a company did.
pub(crate) struct Chunk {
    pub(crate) checked: i64,
    pub(crate) found: i64,
    from: Date,
    next: Cursor,
}

/// The companies whose settings match `condition` on the settings `c`, in id order.
pub(crate) async fn companies(
    tx: &mut Transaction,
    condition: &str,
    id: i64,
) -> Result<Vec<Company>> {
    tx.query(
        &format!(
            "SELECT c.company_id::int8, c.scan_from, r.tz::text, \
                    transaction_timestamp() AT TIME ZONE 'UTC', r.currency_id::int8, \
                    COALESCE(y.decimal_places, 2)::int4, c.sensitivity::text, \
                    COALESCE(c.min_impact, 0), c.check_amount IS TRUE, c.check_account IS TRUE, \
                    c.check_duplicate IS TRUE, c.check_bank IS TRUE, \
                    ARRAY(SELECT x.account_journal_id::int8 \
                          FROM account_exception_config_account_journal_rel x \
                          WHERE x.account_exception_config_id = c.id) \
             FROM account_exception_config c JOIN res_company r ON r.id = c.company_id \
             JOIN res_currency y ON y.id = r.currency_id \
             WHERE {condition} ORDER BY c.company_id"
        ),
        &[&id],
    )
    .await?
    .iter()
    .map(|row| {
        Ok(Company {
            id: row.try_get(0).map_err(db)?,
            scan_from: row.try_get(1).map_err(db)?,
            time_zone: row.try_get(2).map_err(db)?,
            now: row.try_get(3).map_err(db)?,
            currency_id: row.try_get(4).map_err(db)?,
            decimals: row.try_get(5).map_err(db)?,
            limits: Limits::of(row.try_get(6).map_err(db)?)?,
            min_impact: row.try_get(7).map_err(db)?,
            check_amount: row.try_get(8).map_err(db)?,
            check_account: row.try_get(9).map_err(db)?,
            check_duplicate: row.try_get(10).map_err(db)?,
            check_bank: row.try_get(11).map_err(db)?,
            excluded_journals: row.try_get(12).map_err(db)?,
        })
    })
    .collect()
}

/// Holds the company's position until the transaction ends, creating it for a company that was
/// never checked. `None` while another check of the company runs.
pub(crate) async fn lock(tx: &mut Transaction, company: &Company) -> Result<Option<Cursor>> {
    let uid = tx.env().uid();
    // without NOT EXISTS the insert would wait for the check that is writing the row
    tx.execute(
        "INSERT INTO account_exception_scan (company_id, create_uid, create_date, write_uid, write_date) \
         SELECT $1, $2, now() AT TIME ZONE 'UTC', $2, now() AT TIME ZONE 'UTC' \
         WHERE NOT EXISTS (SELECT 1 FROM account_exception_scan WHERE company_id = $1) \
         ON CONFLICT (company_id) DO NOTHING",
        &[&company.id, &uid],
    )
    .await?;
    let rows = tx
        .query(
            "SELECT mark, after_id, bank_mark FROM account_exception_scan WHERE company_id = $1 \
             FOR NO KEY UPDATE SKIP LOCKED",
            &[&company.id],
        )
        .await?;
    rows.first()
        .map(|row| {
            Ok(Cursor {
                mark: row.try_get(0).map_err(db)?,
                after: row.try_get(1).map_err(db)?,
                bank_mark: row.try_get(2).map_err(db)?,
            })
        })
        .transpose()
}

/// The entries of company `$1` dated from `$2` whose posting is after the cursor (`$3`, `$4`).
/// Posting stamps every item of the entry with the start of its transaction. The header's own
/// `write_date` would not do: a reference edited after posting moves it past the cursor while the
/// items stay behind it. `'posted'` is a literal so that the partial index on company and date
/// serves the read.
const POSTED_SINCE: &str = "SELECT l.move_id AS id, max(l.write_date) AS stamp \
     FROM account_move_line l \
     WHERE l.company_id = $1 AND l.parent_state = 'posted' AND l.date >= $2 \
       AND l.write_date >= COALESCE($3::timestamp, '-infinity') \
     GROUP BY l.move_id \
     HAVING $3::timestamp IS NULL OR (max(l.write_date), l.move_id) > ($3::timestamp, $4::int8)";

/// Reads the next `limit` entries of a company whose position the caller holds ([`lock`]) and
/// moves the position behind them: compares them with the history of the company, keeps what looks
/// wrong and closes what no longer does.
pub(crate) async fn chunk(
    tx: &mut Transaction,
    company: &Company,
    cursor: &Cursor,
    limit: i64,
) -> Result<Chunk> {
    let today = business_day_at(company.now, &company.time_zone)?.date;
    let from = company
        .scan_from
        .max(Date::from_days(today.days() - WINDOW_DAYS));
    let entries = tx
        .query(
            &format!(
                "SELECT id::int8, stamp FROM ({POSTED_SINCE}) e \
                 WHERE stamp <= {SETTLED} \
                 ORDER BY stamp, id LIMIT $5"
            ),
            &[&company.id, &from, &cursor.mark, &cursor.after, &limit],
        )
        .await?;
    let ids: Vec<i64> = entries
        .iter()
        .map(|row| row.try_get(0).map_err(db))
        .collect::<Result<_>>()?;
    let checked =
        i64::try_from(ids.len()).map_err(|_| Error::invariant("Too many entries in one step."))?;
    let mut found = if ids.is_empty() {
        0
    } else {
        let kinds: Vec<&str> = [
            ("amount", company.check_amount),
            ("account", company.check_account),
            ("duplicate", company.check_duplicate),
        ]
        .into_iter()
        .filter_map(|(kind, on)| on.then_some(kind))
        .collect();
        let mut findings = detect::unusual(tx, company, today, &ids).await?;
        if company.check_duplicate {
            findings.extend(copies::copies(tx, company, &ids).await?);
        }
        store::close_missing(tx, company, &ids, &kinds, &findings).await?;
        store::store(tx, company, findings).await?
    };
    // the last step of the company in this run
    let last = checked < limit;
    let banks_read = last && company.check_bank;
    if last {
        store::close_undone(tx, company).await?;
    }
    if banks_read {
        found += banks::changed(tx, company, cursor.bank_mark).await?;
    }
    let mut next = *cursor;
    if let Some(row) = entries.last() {
        next.after = Some(row.try_get(0).map_err(db)?);
        next.mark = Some(row.try_get(1).map_err(db)?);
    }
    let uid = tx.env().uid();
    tx.execute(
        &format!(
            "UPDATE account_exception_scan SET mark = $2, after_id = $3, last_error = NULL, \
                    bank_mark = CASE WHEN $5 THEN {SETTLED} ELSE bank_mark END, \
                    last_scan = now() AT TIME ZONE 'UTC', \
                    write_uid = $4, write_date = now() AT TIME ZONE 'UTC' \
             WHERE company_id = $1"
        ),
        &[&company.id, &next.mark, &next.after, &uid, &banks_read],
    )
    .await?;
    written(tx).await?;
    Ok(Chunk {
        checked,
        found,
        from,
        next,
    })
}

/// The entries left after `chunk`, the ones that have not settled yet included.
pub(crate) async fn waiting(tx: &mut Transaction, company: &Company, chunk: &Chunk) -> Result<i64> {
    let rows = tx
        .query(
            &format!("SELECT count(*)::int8 FROM ({POSTED_SINCE}) e"),
            &[
                &company.id,
                &chunk.from,
                &chunk.next.mark,
                &chunk.next.after,
            ],
        )
        .await?;
    rows.first()
        .ok_or_else(|| Error::invariant("A count returned no row."))?
        .try_get(0)
        .map_err(db)
}

/// Makes the next checks of the companies start from their oldest date again.
pub(crate) async fn restart(tx: &mut Transaction, companies: &[i64]) -> Result<()> {
    let uid = tx.env().uid();
    tx.execute(
        "UPDATE account_exception_scan SET mark = NULL, after_id = NULL, \
                write_uid = $2, write_date = now() AT TIME ZONE 'UTC' \
         WHERE company_id = ANY($1::int8[])",
        &[&companies, &uid],
    )
    .await?;
    written(tx).await
}

/// Drops the cached positions, and what the settings show of them.
async fn written(tx: &mut Transaction) -> Result<()> {
    tx.invalidate_model("account.exception.scan", None).await?;
    tx.invalidate_model(
        "account.exception.config",
        Some(&["last_scan", "last_error", "check_status"]),
    )
    .await
}

#[methods(Scan, addon = "account_exceptions")]
impl Scan {
    /// One bounded pass over the companies that are checked, in id order. A company that fails
    /// keeps the reason and does not hold the others back; the next hourly run tries it again. A
    /// company that is being checked by somebody else is left to that check.
    #[method]
    async fn _scan(
        _this: &RecordSet<Scan>,
        tx: &mut Transaction,
        args: StepArgs,
    ) -> Result<StepOutcome> {
        let seen = |key: &str| {
            args.progress
                .as_ref()
                .and_then(|progress| progress[key].as_i64())
                .unwrap_or(0)
        };
        let (mut company_id, mut checked, mut found) =
            (seen("company"), seen("checked"), seen("found"));
        let batch = erp_sdk::params::get_int(tx, &crate::ADDON, crate::SCAN_BATCH).await?;
        let mut left = batch;
        tx.flush().await?;
        for company in companies(
            tx,
            "c.enabled AND r.active AND c.company_id >= $1",
            company_id,
        )
        .await?
        {
            let Some(cursor) = lock(tx, &company).await? else {
                continue;
            };
            company_id = company.id;
            match tx
                .savepoint(async |tx| chunk(tx, &company, &cursor, left).await)
                .await
            {
                Ok(chunk) => {
                    checked += chunk.checked;
                    found += chunk.found;
                    left -= chunk.checked;
                }
                // the whole step runs again on a fresh snapshot
                Err(error) if error.kind() == ErrorKind::Concurrency => return Err(error),
                Err(error) => {
                    let reason: String = error.message().chars().take(ERROR_CHARS).collect();
                    let uid = tx.env().uid();
                    tx.execute(
                        "UPDATE account_exception_scan SET last_error = $2, \
                                write_uid = $3, write_date = now() AT TIME ZONE 'UTC' \
                         WHERE company_id = $1",
                        &[&company.id, &reason, &uid],
                    )
                    .await?;
                    written(tx).await?;
                }
            }
            if left == 0 {
                // this company may have more entries than the step could take
                break;
            }
        }
        let progress = json!({"company": company_id, "checked": checked, "found": found});
        let done = u64::try_from(batch - left)
            .map_err(|_| Error::invariant("A step read more entries than its batch."))?;
        Ok(if left == 0 {
            StepOutcome::more(progress, done, None)
        } else {
            StepOutcome::done(progress, done)
        })
    }
}
