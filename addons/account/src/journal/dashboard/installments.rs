// SPDX-License-Identifier: MIT OR Apache-2.0
//! Share the eligibility of the journal totals and their document drilldowns.
use super::*;

fn document_conditions(kind: Kind) -> Result<[Json; 3]> {
    let types = match kind {
        Kind::Sale => ["out_invoice", "out_refund", "out_receipt"],
        Kind::Purchase => ["in_invoice", "in_refund", "in_receipt"],
        _ => return Err(Error::invariant("Expected a sales or purchase journal.")),
    };
    Ok([
        json!(["state", "=", "posted"]),
        json!(["move_type", "in", types]),
        json!(["payment_state", "in", ["not_paid", "partial"]]),
    ])
}

/// An unmatched item uses its booked amounts. A partially allocated item uses its
/// remaining amounts. A zero installment in an open component is already settled.
fn open_terms(before: Option<Date>) -> Result<Domain> {
    let projection = Domain::field("open_item_ids")?;
    let unmatched = projection.not_any(Domain::TRUE)
        & (Domain::field("balance")?.ne(0) | Domain::field("amount_currency")?.ne(0));
    let allocated = projection.any(
        Domain::field("amount_residual")?.ne(0) | Domain::field("amount_residual_currency")?.ne(0),
    );
    let mut domain = Domain::and([
        Domain::field("display_type")?.eq("payment_term"),
        Domain::field("full_reconcile_id")?.eq(false),
        unmatched | allocated,
    ]);
    if let Some(date) = before {
        domain = domain & Domain::field("date_maturity")?.lt(date.to_string());
    }
    Ok(domain)
}

pub(super) fn drill(journal: &Journal, before: Option<Date>) -> Result<Json> {
    let mut conditions = vec![json!(["journal_id", "=", journal.id])];
    conditions.extend(document_conditions(journal.kind)?);
    conditions.push(json!(["line_ids", "any", open_terms(before)?.to_json()?]));
    Ok(Json::Array(conditions))
}

pub(super) async fn totals(
    tx: &mut Transaction,
    env: &Env,
    journals: &[Journal],
    before: Option<Date>,
) -> Result<BTreeMap<i64, Sum>> {
    let mut headers = Vec::new();
    for kind in [Kind::Sale, Kind::Purchase] {
        let ids: Vec<_> = journals
            .iter()
            .filter(|j| j.kind == kind)
            .map(|j| j.id)
            .collect();
        if !ids.is_empty() {
            headers.push(
                Domain::field("journal_id")?.in_(ids)
                    & Domain::from_json(&json!(document_conditions(kind)?))?,
            );
        }
    }
    let terms = open_terms(before)? & Domain::field("move_id")?.any(Domain::or(headers));
    let booked = grouped(
        tx,
        env,
        "account.move.line",
        terms.clone(),
        &["journal_id"],
        &["move_id:count_distinct", "balance:sum"],
    )
    .await?;
    let mut sums = BTreeMap::new();
    for r in 0..booked.len() {
        sums.insert(
            group_id(&booked.column(0)[r], "journal")?,
            Sum {
                count: group_int(&booked.column(1)[r])?,
                amount: group_decimal(&booked.column(2)[r])?,
            },
        );
    }
    // Replace the booked portion of allocated terms with their residual in company
    // currency. Distinct document counts above already cover both kinds of installment.
    let allocated = grouped(
        tx,
        env,
        "account.open.item",
        Domain::field("line_id")?.any(terms),
        &["line_id.journal_id"],
        &["amount_residual:sum", "balance:sum"],
    )
    .await?;
    for r in 0..allocated.len() {
        let id = group_id(&allocated.column(0)[r], "journal")?;
        let sum = sums
            .get_mut(&id)
            .ok_or_else(|| Error::invariant("A residual has no visible journal item."))?;
        sum.amount +=
            group_decimal(&allocated.column(1)[r])? - group_decimal(&allocated.column(2)[r])?;
    }
    Ok(sums)
}
