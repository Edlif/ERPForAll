// SPDX-License-Identifier: MIT OR Apache-2.0
//! Vendor bank accounts that changed while bills wait to be paid. Nothing keeps the history of a
//! bank account, so the check keeps the values it knows as verified (`account.exception.bank`) and
//! compares every account with them: its number, its holder, its owner, and the commercial entity
//! of its owner, which says whose account it is. A change waits there until a reviewer verifies it
//! or the known values come back.
//!
//! While it waits, every posted vendor bill or receipt that is still to be paid and could be paid
//! to the account has an open finding: those that name the account, and those of the entity it
//! belongs to, because a payment chooses its own bank account. Nobody takes such a finding off a
//! bill alone ([`held`]).
//!
//! The accounts are read once an hour, and only the last write of each is known. What happens in
//! between and is undone or paid before the next run is not seen, and no payment is looked at. The
//! user guide names these limits ("What the Check Does Not Find").

use std::sync::LazyLock;

use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};

use crate::rules::confidence;
use crate::scan::Company;
use crate::store::{self, NOW, Step};
use crate::{db, detect};

/// The documents that are paid to a bank account of the vendor. A statement that goes from an
/// account to its documents names them: the index for that (`notice`) holds these types only, and
/// another one leads to every customer invoice as well.
pub const BILLS: &str = "('in_invoice', 'in_receipt')";

/// The signature of the finding on bill `m` for the change that waits in `s`. It holds every value
/// that a reviewer verifies, and the time of the change: a decision covers neither another change
/// nor the same one made again.
const SIGNATURE: &str = "'bank:' || s.bank_id || ':' || m.id || ':' || \
     md5(concat(s.pending_number, '|', s.pending_holder, '|', s.pending_partner_id, '|', \
                s.pending_entity_id, '|', extract(epoch FROM s.changed_on)))";

/// The table of `writer_ids`: who wrote an account or moved its owner while a change waits.
const WRITERS: &str = "account_exception_bank_res_users_rel";

/// Why the caller cannot take `step` on a finding whose change waits ([`held`]).
pub(crate) fn refusal(step: Step) -> Error {
    if step == Step::NoAction {
        Error::access(
            "You changed this bank account or its contact yourself. Another accountant must \
             confirm it with the vendor.",
        )
    } else {
        Error::user(
            "This bank account still has values that nobody verified. Put the verified values back \
             and the exception closes by itself, or let another accountant confirm the new ones \
             with No action needed.",
        )
    }
}

/// Adds the bank accounts that the company does not know yet. The values they have are the
/// verified ones for an account that nobody wrote since the checks start, when the rule runs for
/// the first time, and for the account of a new vendor. An account that was added for a vendor
/// that already sent a bill, or was written again after a bill was entered, stays without verified
/// values, which makes it a change: what it was before is not known.
///
/// It does not matter who owns the account: a bill can also pay to an employee or a branch filed
/// under the company's own contact.
///
/// Items carry the time of the last posting only. A bill that went back to draft to pay to the
/// new account is therefore known by the day it was entered, when the vendor had an account then,
/// and else by the number that it keeps while it is a draft. Nothing on it says so any more once
/// it is posted again: the first account of a vendor is trusted when all of that happens between
/// two checks.
///
/// Parameters: company, user, the time up to which accounts were read, whether this is the first
/// time.
static ADDED: LazyLock<String> = LazyLock::new(|| {
    format!(
        "INSERT INTO account_exception_bank (company_id, bank_id, partner_id, entity_id, number, \
                holder, create_uid, create_date, write_uid, write_date) \
         SELECT $1, b.id, v.partner_id, v.entity_id, v.number, v.holder, $2, {NOW}, $2, {NOW} \
         FROM res_partner_bank b JOIN res_partner p ON p.id = b.partner_id \
         LEFT JOIN LATERAL ( \
           SELECT b.partner_id, p.commercial_partner_id AS entity_id, \
                  b.sanitized_account_number AS number, NULLIF(b.holder_name, '') AS holder \
           WHERE b.write_date < $3::timestamp OR NOT EXISTS ( \
             SELECT 1 FROM account_move m JOIN res_partner f ON f.id = m.partner_id \
             WHERE f.commercial_partner_id = p.commercial_partner_id AND m.company_id = $1 \
               AND m.move_type IN {BILLS} \
               AND (b.write_date > b.create_date AND m.create_date < b.write_date \
                    OR m.create_date < b.create_date \
                       AND (EXISTS (SELECT 1 FROM res_partner_bank o \
                                    JOIN res_partner h ON h.id = o.partner_id \
                                    WHERE h.commercial_partner_id = p.commercial_partner_id \
                                      AND o.create_date < b.create_date) \
                            OR m.state <> 'posted' AND m.name IS NOT NULL \
                            OR m.state = 'posted' \
                               AND EXISTS (SELECT 1 FROM account_move_line l \
                                           WHERE l.move_id = m.id AND l.date = m.date \
                                             AND l.write_date < b.create_date)))) \
         ) v ON true \
         WHERE ($4 OR b.write_date >= $3::timestamp) \
           AND NOT EXISTS (SELECT 1 FROM account_exception_bank s \
                           WHERE s.company_id = $1 AND s.bank_id = b.id)"
    )
});

/// Compares every account with its verified values. Those of an account that differs are kept as a
/// change, with the time and the user of the write; the change is dropped when the verified values
/// are back. A write that leaves the compared values alone (the order, the bank's name, archiving)
/// is no change.
///
/// The entity changes without a write of the account when its owner, or a contact above it, is
/// filed elsewhere. That stamps the owner as written by the same user, so the change then has the
/// time and the user of the later write of the two, the account or its owner. When the account has
/// another owner now, only the writer of the account counts: the new owner may have been written for
/// any other reason.
///
/// Everybody who is seen writing the account while a change waits, or moving its owner, is kept
/// until the change is verified or dropped. The check sees the last writer of each hour only, and
/// of an account it reads for the first time it cannot tell whether the owner was moved.
///
/// A change that no bill can be paid to, such as one of the account customers pay to, waits here
/// without a finding until there is such a bill or the verified values are back.
///
/// All accounts are read one after the other: a small table, once in a run. Parameters: company,
/// user, the time up to which accounts were read.
static CHANGED: LazyLock<String> = LazyLock::new(|| {
    let differs = |values: &str| {
        format!(
            "ROW(b.sanitized_account_number, NULLIF(b.holder_name, ''), b.partner_id, \
                 p.commercial_partner_id) IS DISTINCT FROM ROW({values})"
        )
    };
    let (new, unverified) = (
        differs("s.pending_number, s.pending_holder, s.pending_partner_id, s.pending_entity_id"),
        differs("s.number, s.holder, s.partner_id, s.entity_id"),
    );
    format!(
        "WITH seen AS ( \
           SELECT s.id, b.sanitized_account_number AS number, NULLIF(b.holder_name, '') AS holder, \
                  b.partner_id, p.commercial_partner_id AS entity_id, b.write_date, b.write_uid, \
                  o.moved_on, o.moved_by, {new} AS new, {unverified} AS unverified \
           FROM account_exception_bank s JOIN res_partner_bank b ON b.id = s.bank_id \
           JOIN res_partner p ON p.id = b.partner_id \
           LEFT JOIN LATERAL ( \
             SELECT p.write_date AS moved_on, p.write_uid AS moved_by \
             WHERE p.commercial_partner_id <> COALESCE(s.pending_entity_id, s.entity_id) \
               AND b.partner_id = COALESCE(s.pending_partner_id, s.partner_id)) o ON true \
           WHERE s.company_id = $1 AND (s.changed_on IS NOT NULL OR {unverified})), \
         kept AS ( \
           UPDATE account_exception_bank s \
           SET (pending_number, pending_holder, pending_partner_id, pending_entity_id, \
                changed_on, changed_by) = \
                 (SELECT c.number, c.holder, c.partner_id, c.entity_id, \
                         GREATEST(c.write_date, c.moved_on), \
                         CASE WHEN c.moved_on > c.write_date THEN c.moved_by ELSE c.write_uid END \
                  WHERE c.unverified), \
               write_uid = $2, write_date = {NOW} \
           FROM seen c WHERE s.id = c.id AND c.new), \
         dropped AS ( \
           DELETE FROM {WRITERS} w USING seen c \
           WHERE w.account_exception_bank_id = c.id AND NOT c.unverified) \
         INSERT INTO {WRITERS} (account_exception_bank_id, res_users_id) \
         SELECT c.id, w.uid FROM seen c CROSS JOIN LATERAL ( \
           VALUES (c.write_date, c.write_uid), (c.moved_on, c.moved_by)) w(written, uid) \
         WHERE c.unverified AND w.written >= $3::timestamp AND w.uid IS NOT NULL \
         ON CONFLICT DO NOTHING"
    )
});

/// Snapshot rows `s` with the vendor documents `m` that could be paid to their account while a
/// change waits: those that name the account (`named`), and all others of the entity it belongs to
/// now, because a payment can choose another account than its document.
///
/// shortcut: reads all vendor documents of a changed account or vendor, paid ones too; narrow it
/// when one vendor has very many
static REACHED: LazyLock<String> = LazyLock::new(|| {
    format!(
        "account_exception_bank s CROSS JOIN LATERAL ( \
           SELECT m.*, true AS named FROM account_move m \
           WHERE m.partner_bank_id = s.bank_id AND m.move_type IN {BILLS} \
           UNION ALL \
           SELECT m.*, false FROM res_partner v JOIN account_move m ON m.partner_id = v.id \
           WHERE v.commercial_partner_id = s.pending_entity_id AND m.move_type IN {BILLS} \
             AND m.partner_bank_id IS DISTINCT FROM s.bank_id) m"
    )
});

/// The posted bills with something to pay that an account with a change reaches, also one whose
/// credit note is not matched with it, because it can be paid again. They come as rows of
/// `account.exception`, each with its date, whether the account had verified values before, and
/// whether the bill names another account that is active. Amounts are texts, because a number of a
/// JSON value is read as a binary one.
///
/// Parameters: company, journals left out, least amount.
static BILLS_TO_PAY: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT jsonb_build_object( \
                  'kind', 'bank', 'signature', {SIGNATURE}, \
                  'move_id', m.id, 'move_type', m.move_type, 'journal_id', m.journal_id, \
                  'date', m.date, 'partner_id', p.commercial_partner_id, \
                  'amount', d.total::text, 'impact', d.due::text, 'partner_bank_id', s.bank_id, \
                  'bank_named', m.named, 'bank_number', s.pending_number, \
                  'bank_previous', s.number, \
                  'changed_on', s.changed_on, 'changed_by', s.changed_by), \
                m.date, s.number IS NOT NULL, NOT m.named AND b.active IS TRUE \
         FROM {} JOIN res_partner p ON p.id = m.partner_id \
         LEFT JOIN res_partner_bank b ON b.id = m.partner_bank_id \
         CROSS JOIN LATERAL ( \
           SELECT abs(sum(l.balance)) AS total, \
                  abs(sum(CASE WHEN l.full_reconcile_id IS NULL \
                               THEN COALESCE(o.amount_residual, l.balance) ELSE 0 END)) AS due \
           FROM account_move_line l LEFT JOIN account_open_item o ON o.line_id = l.id \
           WHERE l.move_id = m.id AND l.date = m.date AND l.display_type = 'payment_term') d \
         WHERE s.company_id = $1 AND s.changed_on IS NOT NULL \
           AND m.company_id = s.company_id AND m.state = 'posted' \
           AND m.payment_state IN ('not_paid', 'partial', 'blocked') \
           AND m.journal_id <> ALL($2::int8[]) AND d.due >= $3 \
         ORDER BY m.id",
        *REACHED
    )
});

/// Compares the bank accounts with their verified values, keeps a finding on each bill that could
/// be paid to a changed one ([`BILLS_TO_PAY`]) and closes the findings of changes that are gone,
/// or that cannot reach the bill any more. `mark` is the time up to which the last run read them;
/// the first time there is none, and it looks back to the day the checks start from. Returns how
/// many findings are new.
///
/// A finding stays open when its bill is paid before anybody looked: the money may have gone to an
/// account that nobody verified.
pub(crate) async fn changed(
    tx: &mut Transaction,
    company: &Company,
    mark: Option<DateTime>,
) -> Result<i64> {
    let uid = tx.env().uid();
    let since: DateTime = match mark {
        Some(mark) => mark,
        None => tx
            .query(
                "SELECT $1::date::timestamp AT TIME ZONE $2::text AT TIME ZONE 'UTC'",
                &[&company.scan_from, &company.time_zone],
            )
            .await?
            .first()
            .ok_or_else(|| Error::invariant("A date returned no row."))?
            .try_get(0)
            .map_err(db)?,
    };
    tx.execute(&ADDED, &[&company.id, &uid, &since, &mark.is_none()])
        .await?;
    tx.execute(&CHANGED, &[&company.id, &uid, &since]).await?;
    tx.invalidate_model("account.exception.bank", None).await?;
    let gone = format!(
        "e.kind = 'bank' AND NOT EXISTS ( \
           SELECT 1 FROM {} \
           WHERE s.company_id = e.company_id AND s.bank_id = e.partner_bank_id \
             AND s.changed_on IS NOT NULL AND m.id = e.move_id AND e.signature = {SIGNATURE})",
        *REACHED
    );
    let closed = tx
        .execute(&store::closing(&gone), &[&company.id, &uid])
        .await?;
    store::after_closing(tx, closed).await?;
    let found = tx
        .query(
            &BILLS_TO_PAY,
            &[&company.id, &company.excluded_journals, &company.min_impact],
        )
        .await?
        .iter()
        .map(|row| {
            let mut finding: Json = row.try_get(0).map_err(db)?;
            let known: bool = row.try_get(2).map_err(db)?;
            let another: bool = row.try_get(3).map_err(db)?;
            let mut score = if known { 90 } else { 70 };
            if another {
                score -= 20;
            }
            finding["period"] = json!(detect::period(row.try_get(1).map_err(db)?));
            finding["score"] = json!(score);
            finding["confidence"] = json!(confidence(score));
            Ok(finding)
        })
        .collect::<Result<Vec<Json>>>()?;
    store::store(tx, company, found).await
}

/// Those of the open `exceptions` on which the caller cannot take `step` because their change still
/// waits. Who wrote the account or moved its owner since cannot verify it, not even when somebody
/// else wrote it later. Nobody marks the change as corrected: a correction brings the verified
/// values back, and then the check closes the finding itself.
pub(crate) async fn held(
    tx: &mut Transaction,
    exceptions: &Records,
    step: Step,
) -> Result<Vec<i64>> {
    let everybody = match step {
        Step::Corrected => true,
        Step::NoAction if !exceptions.env().su() => false,
        Step::NoAction | Step::Reopened | Step::Note => return Ok(Vec::new()),
    };
    tx.query(
        &format!(
            "SELECT e.id::int8 FROM account_exception e JOIN account_move m ON m.id = e.move_id \
             JOIN account_exception_bank s \
               ON s.company_id = e.company_id AND s.bank_id = e.partner_bank_id \
             WHERE e.id = ANY($1::int8[]) AND e.kind = 'bank' AND e.state = 'open' \
               AND e.signature = {SIGNATURE} \
               AND ($3 OR EXISTS (SELECT 1 FROM {WRITERS} w \
                                  WHERE w.account_exception_bank_id = s.id AND w.res_users_id = $2))"
        ),
        &[&exceptions.ids(), &exceptions.env().uid(), &everybody],
    )
    .await?
    .iter()
    .map(|row| row.try_get(0).map_err(db))
    .collect()
}

/// What "No action needed" on the findings `decided` means for the bank accounts they are about:
/// the reviewer verified the changed values, so they are the known ones from now on, and the other
/// findings of the same change are settled with it. They may be on bills that the reviewer cannot
/// read; what was verified is the account, not the bill. A finding of an older change, opened once
/// more, verifies nothing.
pub(crate) async fn verify(tx: &mut Transaction, decided: &[i64]) -> Result<()> {
    let uid = tx.env().uid();
    tx.execute(
        &format!(
            "WITH change AS ( \
               SELECT DISTINCT ON (s.id) s.id, s.company_id, s.bank_id, \
                      split_part(e.signature, ':', 4) AS change, \
                      'The bank account was verified in the review of ' || m.name || '.' AS note \
               FROM account_exception e JOIN account_move m ON m.id = e.move_id \
               JOIN account_exception_bank s \
                 ON s.company_id = e.company_id AND s.bank_id = e.partner_bank_id \
               WHERE e.id = ANY($1::int8[]) AND e.kind = 'bank' AND s.changed_on IS NOT NULL \
                 AND e.signature = {SIGNATURE} \
               ORDER BY s.id, e.id), \
             verified AS ( \
               UPDATE account_exception_bank s \
               SET number = s.pending_number, holder = s.pending_holder, \
                   partner_id = s.pending_partner_id, entity_id = s.pending_entity_id, \
                   pending_number = NULL, pending_holder = NULL, pending_partner_id = NULL, \
                   pending_entity_id = NULL, changed_on = NULL, changed_by = NULL, \
                   write_uid = $2, write_date = {NOW} \
               FROM change c WHERE s.id = c.id), \
             settled AS ( \
               DELETE FROM {WRITERS} w USING change c WHERE w.account_exception_bank_id = c.id), \
             others AS ( \
               UPDATE account_exception e \
               SET state = 'valid', reviewed_by = $2, reviewed_on = {NOW}, note = c.note, \
                   write_uid = $2, write_date = {NOW} \
               FROM change c \
               WHERE e.company_id = c.company_id AND e.state = 'open' AND e.kind = 'bank' \
                 AND e.partner_bank_id = c.bank_id \
                 AND split_part(e.signature, ':', 4) = c.change \
               RETURNING e.id, 'no_action' AS action, e.note) {}",
            store::told("others", "note")
        ),
        &[&decided, &uid],
    )
    .await?;
    tx.invalidate_model("account.exception.bank", None).await
}
