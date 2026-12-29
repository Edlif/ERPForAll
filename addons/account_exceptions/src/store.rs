// SPDX-License-Identifier: MIT OR Apache-2.0
//! Keeps what the check finds and what a reviewer decides. A finding is known by its signature:
//! found again it is brought up to date while it waits for a review, left alone once a person
//! decided, and closed when it is no longer found.

use std::sync::LazyLock;

use erp_sdk::prelude::*;
use erp_sdk::serde_json::Value as Json;

use crate::scan::Company;
use crate::{banks, db};

/// What the check writes on a finding.
const EVIDENCE: [&str; 31] = [
    "kind",
    "signature",
    "confidence",
    "score",
    "move_id",
    "move_line_id",
    "move_type",
    "journal_id",
    "date",
    "period",
    "partner_id",
    "account_id",
    "product_id",
    "amount",
    "expected_amount",
    "impact",
    "expected_account_id",
    "related_move_id",
    "partner_bank_id",
    "bank_named",
    "bank_number",
    "bank_previous",
    "changed_on",
    "changed_by",
    "basis_level",
    "basis_count",
    "basis_from",
    "ratio",
    "sigma",
    "measure",
    "accept_key",
];

pub(crate) const NOW: &str = "now() AT TIME ZONE 'UTC'";

/// Whether the entry `m` was taken back in full. The reversal of a plain entry takes it back only
/// within its month: an accrual that is reversed the month after leaves its own month wrong.
pub(crate) const TAKEN_BACK: &str = "EXISTS (SELECT 1 FROM account_move r \
     WHERE r.full_reversal_of_id = m.id AND r.state = 'posted' \
       AND (m.move_type <> 'entry' OR date_trunc('month', r.date) = date_trunc('month', m.date)))";

/// Adds the history row of each finding of `rows` (`id`, `action`), with the SQL value `note`.
pub(crate) fn told(rows: &str, note: &str) -> String {
    format!(
        "INSERT INTO account_exception_event \
           (exception_id, action, note, user_id, date, \
            create_uid, create_date, write_uid, write_date) \
         SELECT id, action, {note}, $2, {NOW}, $2, {NOW}, $2, {NOW} FROM {rows}"
    )
}

static STORE: LazyLock<String> = LazyLock::new(|| {
    let columns = EVIDENCE.join(", ");
    let prefixed = |prefix: &str| {
        EVIDENCE
            .map(|column| format!("{prefix}.{column}"))
            .join(", ")
    };
    let (kept, found) = (prefixed("e"), prefixed("excluded"));
    format!(
        "WITH stored AS ( \
           INSERT INTO account_exception AS e (company_id, currency_id, state, {columns}, \
                  create_uid, create_date, write_uid, write_date) \
           SELECT $1, $3, 'open', {columns}, $2, {NOW}, $2, {NOW} \
           FROM jsonb_populate_recordset(NULL::account_exception, $4::jsonb) \
           ON CONFLICT (company_id, signature) WHERE state <> 'closed' \
           DO UPDATE SET ({columns}, write_uid, write_date) = ROW({found}, $2, {NOW}) \
              WHERE e.state = 'open' AND ROW({kept}) IS DISTINCT FROM ROW({found}) \
           RETURNING new.id, CASE WHEN old.id IS NULL THEN 'detected' ELSE 'updated' END AS action), \
         told AS ({} RETURNING action) \
         SELECT count(*) FILTER (WHERE action = 'detected') FROM told",
        told("stored", "NULL")
    )
});

/// Stores the findings, rows of `account.exception`, and returns how many are new.
pub(crate) async fn store(
    tx: &mut Transaction,
    company: &Company,
    found: Vec<Json>,
) -> Result<i64> {
    if found.is_empty() {
        return Ok(0);
    }
    let uid = tx.env().uid();
    let rows = tx
        .query(
            &STORE,
            &[&company.id, &uid, &company.currency_id, &Json::Array(found)],
        )
        .await?;
    changed(tx).await?;
    rows.first()
        .ok_or_else(|| Error::invariant("A count returned no row."))?
        .try_get(0)
        .map_err(db)
}

/// Closes the open findings of the checked `entries` that were not found again: the entry was
/// corrected, or the one it was compared with. Only of the `kinds` that were looked for.
pub(crate) async fn close_missing(
    tx: &mut Transaction,
    company: &Company,
    entries: &[i64],
    kinds: &[&str],
    found: &[Json],
) -> Result<()> {
    let signatures: Vec<&str> = found
        .iter()
        .filter_map(|finding| finding["signature"].as_str())
        .collect();
    let uid = tx.env().uid();
    let closed = tx
        .execute(
            &closing(
                "(e.move_id = ANY($3::int8[]) OR e.related_move_id = ANY($3::int8[])) \
                 AND e.kind = ANY($4::text[]) AND e.signature <> ALL($5::text[])",
            ),
            &[&company.id, &uid, &entries, &kinds, &signatures],
        )
        .await?;
    after_closing(tx, closed).await
}

/// Closes the open findings of entries that are no longer posted or were taken back in full, and
/// of copies whose original is. A credit note takes a bill off a changed bank account only while it
/// is matched with it: without the match the bill can be paid again.
pub(crate) async fn close_undone(tx: &mut Transaction, company: &Company) -> Result<()> {
    let uid = tx.env().uid();
    let stands = |entry: &str| {
        format!(
            "EXISTS (SELECT 1 FROM account_move m \
               WHERE m.id = e.{entry} AND m.state = 'posted' \
                 AND NOT ({TAKEN_BACK} \
                          AND (e.kind <> 'bank' OR m.payment_state = 'reversed')))"
        )
    };
    let closed = tx
        .execute(
            &closing(&format!(
                "(NOT {} OR e.kind = 'duplicate' AND NOT {})",
                stands("move_id"),
                stands("related_move_id")
            )),
            &[&company.id, &uid],
        )
        .await?;
    after_closing(tx, closed).await
}

/// Closes the open findings `e` of company `$1` that meet the condition, as user `$2`.
pub(crate) fn closing(condition: &str) -> String {
    format!(
        "WITH closed AS ( \
           UPDATE account_exception e SET state = 'closed', write_uid = $2, write_date = {NOW} \
           WHERE e.company_id = $1 AND e.state = 'open' AND {condition} \
           RETURNING e.id, 'closed' AS action) {}",
        told("closed", "NULL")
    )
}

pub(crate) async fn after_closing(tx: &mut Transaction, closed: u64) -> Result<()> {
    if closed == 0 {
        return Ok(());
    }
    changed(tx).await
}

/// What a person does with a finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Corrected,
    NoAction,
    Reopened,
    Note,
}

/// Takes the step on those of the `exceptions` that are in a state for it, adds it to their
/// history and returns how many they were. The caller has checked who asks. A step that was taken
/// already is not taken again, so a repeated request changes nothing. "No action needed" on a
/// changed bank account verifies the account ([`banks::verify`]).
pub(crate) async fn review(
    tx: &mut Transaction,
    exceptions: &Records,
    step: Step,
    note: Option<&str>,
) -> Result<i64> {
    let decided = |state: &str| {
        format!(
            "state = '{state}', reviewed_by = $2, reviewed_on = {NOW}, note = COALESCE($3, e.note)"
        )
    };
    let (change, when, action) = match step {
        Step::Corrected => (decided("corrected"), "e.state = 'open'", "corrected"),
        Step::NoAction => (decided("valid"), "e.state = 'open'", "no_action"),
        Step::Reopened => (
            "state = 'open', reviewed_by = NULL, reviewed_on = NULL".to_owned(),
            "e.state <> 'open'",
            "reopened",
        ),
        Step::Note => ("note = $3".to_owned(), "e.note IS DISTINCT FROM $3", "note"),
    };
    tx.flush().await?;
    let done: Vec<i64> = tx
        .query(
            &format!(
                "WITH reviewed AS ( \
                   UPDATE account_exception e SET {change}, write_uid = $2, write_date = {NOW} \
                   WHERE e.id = ANY($1::int8[]) AND {when} \
                   RETURNING e.id, '{action}' AS action) {} RETURNING exception_id::int8",
                told("reviewed", "$3::text")
            ),
            &[&exceptions.ids(), &exceptions.env().uid(), &note],
        )
        .await?
        .iter()
        .map(|row| row.try_get(0).map_err(db))
        .collect::<Result<_>>()?;
    if done.is_empty() {
        return Ok(0);
    }
    if step == Step::NoAction {
        banks::verify(tx, &done).await?;
    }
    changed(tx).await?;
    i64::try_from(done.len()).map_err(|_| Error::invariant("Too many exceptions."))
}

/// Why a finding cannot be opened again, whatever its caller may do: its mistake was recorded once
/// more after it was closed, or it verified a bank account, which later checks rely on.
pub(crate) async fn stays_decided(
    tx: &mut Transaction,
    exception: i64,
) -> Result<Option<&'static str>> {
    let rows = tx
        .query(
            "SELECT e.state::text FROM account_exception e \
             WHERE e.id = $1 AND (e.state = 'valid' AND e.kind = 'bank' \
                OR e.state = 'closed' AND EXISTS (SELECT 1 FROM account_exception o \
                     WHERE o.company_id = e.company_id AND o.signature = e.signature \
                       AND o.id <> e.id AND o.state <> 'closed'))",
            &[&exception],
        )
        .await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let state: &str = row.try_get(0).map_err(db)?;
    Ok(Some(if state == "valid" {
        "The bank account was verified, so this exception stays as it is. A later change raises a \
         new one."
    } else {
        "This was found again after it was closed. Review the newer exception."
    }))
}

/// Drops the cached findings, and what the settings and the documents show of them.
async fn changed(tx: &mut Transaction) -> Result<()> {
    for model in ["account.exception", "account.exception.event"] {
        tx.invalidate_model(model, None).await?;
    }
    tx.invalidate_model("account.exception.config", Some(&["dashboard_card"]))
        .await?;
    tx.invalidate_model(
        "account.move",
        Some(&["exception_notice", "exception_count"]),
    )
    .await
}
