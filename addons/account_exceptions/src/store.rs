// SPDX-License-Identifier: MIT OR Apache-2.0
//! Keeps what the check finds. A finding is known by its signature: found again it is brought up
//! to date while it waits for a review, left alone once a person decided, and closed when it is
//! no longer found.

use std::sync::LazyLock;

use erp_sdk::prelude::*;
use erp_sdk::serde_json::Value as Json;

use crate::db;
use crate::scan::Company;

/// What the check writes on a finding.
const EVIDENCE: [&str; 24] = [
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
    "basis_level",
    "basis_count",
    "basis_from",
    "ratio",
    "sigma",
    "measure",
    "accept_key",
];

const NOW: &str = "now() AT TIME ZONE 'UTC'";

/// Adds the history row of each finding of `rows` (`id`, `action`).
fn told(rows: &str) -> String {
    format!(
        "INSERT INTO account_exception_event \
           (exception_id, action, user_id, date, create_uid, create_date, write_uid, write_date) \
         SELECT id, action, $2, {NOW}, $2, {NOW}, $2, {NOW} FROM {rows}"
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
        told("stored")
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
/// corrected. Only of the `kinds` that were looked for.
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
                "e.move_id = ANY($3::int8[]) AND e.kind = ANY($4::text[]) \
                 AND e.signature <> ALL($5::text[])",
            ),
            &[&company.id, &uid, &entries, &kinds, &signatures],
        )
        .await?;
    after_closing(tx, closed).await
}

/// Closes the open findings of entries that are no longer posted or were taken back in full. The
/// reversal of a plain entry takes it back only within its month: an accrual that is reversed
/// the month after leaves its own month wrong.
pub(crate) async fn close_undone(tx: &mut Transaction, company: &Company) -> Result<()> {
    let uid = tx.env().uid();
    let closed = tx
        .execute(
            &closing(
                "NOT EXISTS (SELECT 1 FROM account_move m \
                   WHERE m.id = e.move_id AND m.state = 'posted' \
                     AND NOT EXISTS (SELECT 1 FROM account_move r \
                       WHERE r.full_reversal_of_id = m.id AND r.state = 'posted' \
                         AND (m.move_type <> 'entry' \
                              OR date_trunc('month', r.date) = date_trunc('month', m.date))))",
            ),
            &[&company.id, &uid],
        )
        .await?;
    after_closing(tx, closed).await
}

fn closing(condition: &str) -> String {
    format!(
        "WITH closed AS ( \
           UPDATE account_exception e SET state = 'closed', write_uid = $2, write_date = {NOW} \
           WHERE e.company_id = $1 AND e.state = 'open' AND {condition} \
           RETURNING e.id, 'closed' AS action) {}",
        told("closed")
    )
}

async fn after_closing(tx: &mut Transaction, closed: u64) -> Result<()> {
    if closed == 0 {
        return Ok(());
    }
    changed(tx).await
}

/// Drops the cached findings, and what the settings show of them.
async fn changed(tx: &mut Transaction) -> Result<()> {
    for model in ["account.exception", "account.exception.event"] {
        tx.invalidate_model(model, None).await?;
    }
    tx.invalidate_model("account.exception.config", Some(&["dashboard_card"]))
        .await
}
