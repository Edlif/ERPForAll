// SPDX-License-Identifier: MIT OR Apache-2.0
//! Vendor documents that may be a second copy of an earlier one: the same firm, currency and
//! total, dated close to each other.

use std::cmp::Reverse;
use std::sync::LazyLock;

use erp_sdk::Row;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};

use crate::db;
use crate::detect::period;
use crate::history::{doubted, firms};
use crate::rules::{CopyFacts, confidence, possible_copy};
use crate::scan::Company;

/// Most days between a document and its copy; a copy may come with the reminder a month later.
const COPY_DAYS: i32 = 31;
/// How long a charge that came back says that it will again: half a year.
const RHYTHM_DAYS: i32 = 183;

/// The posted vendor documents with the firm, currency and total of one of the entries, invoices
/// and receipts apart from credit notes; `charge` numbers these groups. A document that was taken
/// back in full is left out. The products, quantities and prices are read from the lines that a
/// person entered.
///
/// Parameters: company, entries, days before the first of the entries.
static CHARGES: LazyLock<String> = LazyLock::new(|| {
    let kinds = "('in_invoice', 'in_receipt', 'in_refund')";
    let (firms, wrong, accepted) = (
        firms("same"),
        doubted("duplicate", "'corrected'"),
        doubted("duplicate", "'valid'"),
    );
    format!(
        "WITH same AS MATERIALIZED ( \
           SELECT row_number() OVER () AS charge, p.commercial_partner_id AS partner_id, \
                  m.move_type = 'in_refund' AS credit, m.currency_id, m.amount_total, \
                  min(m.invoice_date) - $3::int4 AS since \
           FROM account_move m JOIN res_partner p ON p.id = m.partner_id \
           WHERE m.id = ANY($2::int8[]) AND m.move_type IN {kinds} AND m.amount_total > 0 \
           GROUP BY 2, 3, 4, 5) \
         SELECT s.charge, s.partner_id, m.id, m.move_type, m.journal_id, m.date, m.invoice_date, \
                COALESCE(m.ref, '') AS reference, m.id = ANY($2::int8[]) AS read, \
                m.full_reversal_of_id IS NOT NULL AS reversal, m.id IN {wrong} AS wrong, \
                m.id IN {accepted} AS accepted, COALESCE(i.lines, '') AS lines, \
                COALESCE(i.total, 0) AS total \
         FROM account_move m JOIN res_partner p ON p.id = m.partner_id \
         JOIN same s ON s.partner_id = p.commercial_partner_id \
                    AND s.credit = (m.move_type = 'in_refund') \
                    AND s.currency_id = m.currency_id AND s.amount_total = m.amount_total \
                    AND m.invoice_date >= s.since \
         CROSS JOIN LATERAL ( \
           SELECT string_agg(concat_ws(' ', COALESCE(l.product_id, 0), trim_scale(l.quantity), \
                                       trim_scale(l.price_unit)), \
                             '/' ORDER BY l.product_id, l.quantity, l.price_unit) \
                    FILTER (WHERE l.display_type = 'product') AS lines, \
                  sum(abs(l.balance)) FILTER (WHERE l.display_type = 'payment_term') AS total \
           FROM account_move_line l WHERE l.move_id = m.id AND l.date = m.date) i \
         WHERE m.company_id = $1 AND m.state = 'posted' AND m.move_type IN {kinds} \
           AND m.partner_id = {firms} \
           AND NOT EXISTS (SELECT 1 FROM account_move r \
                           WHERE r.full_reversal_of_id = m.id AND r.state = 'posted') \
         ORDER BY s.charge, m.id"
    )
});

struct Document {
    charge: i64,
    partner_id: i64,
    id: i64,
    move_type: String,
    journal_id: i64,
    date: Date,
    /// The day of the document itself.
    issued: i32,
    reference: String,
    /// One of the entries of this step.
    read: bool,
    /// The credit note for a whole document.
    reversal: bool,
    /// A reviewer found that it was a copy, or that it was none.
    wrong: bool,
    accepted: bool,
    lines: String,
    /// In the company currency.
    total: Decimal,
}

fn document(row: &Row) -> Result<Document> {
    let issued: Date = row.try_get("invoice_date").map_err(db)?;
    Ok(Document {
        charge: row.try_get("charge").map_err(db)?,
        partner_id: row.try_get("partner_id").map_err(db)?,
        id: row.try_get("id").map_err(db)?,
        move_type: row.try_get("move_type").map_err(db)?,
        journal_id: row.try_get("journal_id").map_err(db)?,
        date: row.try_get("date").map_err(db)?,
        issued: issued.days(),
        reference: row.try_get("reference").map_err(db)?,
        read: row.try_get("read").map_err(db)?,
        reversal: row.try_get("reversal").map_err(db)?,
        wrong: row.try_get("wrong").map_err(db)?,
        accepted: row.try_get("accepted").map_err(db)?,
        lines: row.try_get("lines").map_err(db)?,
        total: row.try_get("total").map_err(db)?,
    })
}

/// The nearest of the `earlier` documents that `later` may be a copy of. Two full credit notes
/// belong to two documents, so neither is a copy of the other.
fn original<'a>(later: &Document, earlier: &'a [Document]) -> Option<&'a Document> {
    earlier
        .iter()
        .filter(|other| !(later.reversal && other.reversal))
        .map(|other| ((later.issued - other.issued).abs(), other))
        .filter(|(days, _)| *days <= COPY_DAYS)
        .min_by_key(|(days, other)| (*days, Reverse(other.id)))
        .map(|(_, other)| other)
}

/// The fewest days between two of the `earlier` charges. One that was a mistake is no charge, and
/// two on one day are only a rhythm when a reviewer said so.
fn rhythm(later: &Document, earlier: &[Document]) -> Option<i32> {
    let mut charges: Vec<&Document> = earlier
        .iter()
        .filter(|other| !other.wrong && other.issued >= later.issued - RHYTHM_DAYS)
        .collect();
    charges.sort_by_key(|charge| (charge.issued, charge.id));
    charges
        .windows(2)
        .filter(|pair| pair[1].issued > pair[0].issued || pair[1].accepted)
        .map(|pair| pair[1].issued - pair[0].issued)
        .min()
}

/// The possible copies among the posted `entries` and the documents they are like, as rows of
/// `account.exception`. The one with the higher id is the copy. It may have been posted first, so
/// a pair is looked at when either of its two is among the entries.
pub(crate) async fn copies(
    tx: &mut Transaction,
    company: &Company,
    entries: &[i64],
) -> Result<Vec<Json>> {
    let documents: Vec<Document> = tx
        .query(
            &CHARGES,
            &[&company.id, &entries, &(COPY_DAYS + RHYTHM_DAYS)],
        )
        .await?
        .iter()
        .map(document)
        .collect::<Result<_>>()?;
    let mut found = Vec::new();
    for charge in documents.chunk_by(|one, next| one.charge == next.charge) {
        for (index, later) in charge.iter().enumerate() {
            let earlier = &charge[..index];
            let Some(other) = original(later, earlier) else {
                continue;
            };
            if !(later.read || other.read)
                || company.excluded_journals.contains(&later.journal_id)
                || later.total < company.min_impact
            {
                continue;
            }
            let Some(score) = possible_copy(&CopyFacts {
                days: (later.issued - other.issued).abs(),
                rhythm: rhythm(later, earlier),
                same_lines: !later.lines.is_empty() && later.lines == other.lines,
                references: [&later.reference, &other.reference],
            }) else {
                continue;
            };
            found.push(json!({
                "kind": "duplicate",
                "signature": format!("duplicate:{}:{}", later.id, other.id),
                "score": score,
                "confidence": confidence(score),
                "move_id": later.id,
                "move_type": later.move_type,
                "journal_id": later.journal_id,
                "date": later.date.to_string(),
                "period": period(later.date),
                "partner_id": later.partner_id,
                "related_move_id": other.id,
                "amount": later.total.to_string(),
                "impact": later.total.to_string(),
            }));
        }
    }
    Ok(found)
}
