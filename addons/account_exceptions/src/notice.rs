// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a journal entry, invoice or bill shows of its exceptions: a notice of what waits for a
//! review, and a button that counts and opens all of them.

use std::collections::BTreeMap;

use erp_addon_account::moves::AccountMove;
use erp_addon_account::smart_buttons::{domain_action, leaf, the_one};
use erp_sdk::prelude::*;
use erp_sdk::views::{FIELD_WIDGETS, WidgetDecl};

use crate::counted;

#[erp_sdk::__private::linkme::distributed_slice(FIELD_WIDGETS)]
#[linkme(crate = erp_sdk::__private::linkme)]
static NOTICE_WIDGET: WidgetDecl = WidgetDecl::new("account_exceptions.notice", &["text"]);

/// The index serves the search for the bills that pay to a changed bank account (`banks`). The one
/// `account` has on the field also leads to every customer invoice that names the account. Its
/// types are those of `banks::BILLS`.
#[extend(
    AccountMove,
    addon = "account_exceptions",
    indexes = [(
        "_exception_bill_bank",
        "(partner_bank_id) WHERE move_type IN ('in_invoice', 'in_receipt')"
    )]
)]
pub struct DocumentExceptions {
    /// What waits for a review, in words; empty when nothing does.
    #[field(
        text,
        compute = "_compute_exceptions",
        groups = "account.group_account_readonly",
        string = "Exceptions to Review"
    )]
    pub exception_notice: Option<Arc<str>>,
    /// The decided and the closed ones too, so that they stay within reach of the document.
    #[field(
        integer,
        compute = "_compute_exceptions",
        groups = "account.group_account_readonly",
        string = "Exceptions"
    )]
    pub exception_count: i32,
}

#[methods(AccountMove, addon = "account_exceptions")]
impl DocumentExceptions {
    /// Only a posted document has something to show; the others cost no query. The check and the
    /// review write exceptions by SQL and drop these values when they do (`store`).
    #[compute(depends = ["state"], depends_context = ["lang", "tz", "uid", "allowed_company_ids"])]
    async fn _compute_exceptions(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
        out: &mut Assign<'_, AccountMove>,
    ) -> Result<()> {
        let states = this.mapped(tx, AccountMove::STATE).await?;
        // a form that is being edited holds a copy of the posted document
        let posted: Vec<Option<i64>> = this
            .as_records()
            .rec_ids()
            .iter()
            .zip(states)
            .map(|(id, state)| {
                let id = id.as_real().or(id.origin())?;
                (state.as_deref() == Some("posted")).then_some(id.get())
            })
            .collect();
        let ids: Vec<i64> = posted.iter().flatten().copied().collect();
        let of_these = Domain::field("move_id")?.in_(ids.clone());
        let exceptions = this.env().records("account.exception")?;
        // by document: all exceptions, and those that wait for a review
        let mut counts: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
        if !ids.is_empty() {
            let groups = exceptions
                ._read_group(
                    tx,
                    ReadGroup::new(of_these.clone())
                        .groupby(["move_id", "state"])
                        .aggregates(["__count"]),
                )
                .await?;
            for row in 0..groups.len() {
                let (Some(document), GroupValue::Str(state), GroupValue::Int(count)) = (
                    groups.column(0)[row].record_id(),
                    &groups.column(1)[row],
                    &groups.column(2)[row],
                ) else {
                    return Err(Error::invariant("A group of exceptions has no document."));
                };
                let sums = counts.entry(document.get()).or_default();
                sums.0 += count;
                if &**state == "open" {
                    sums.1 += count;
                }
            }
        }
        let mut summaries: BTreeMap<i64, Cell> = BTreeMap::new();
        if counts.values().any(|(_, open)| *open > 0) {
            // in the order of the review: the most certain one of a document comes first
            let open = exceptions
                .search(
                    tx,
                    &Domain::and([of_these, Domain::field("state")?.eq("open")]),
                )
                .await?;
            let documents = open.cells(tx, "move_id").await?;
            for (document, summary) in documents.into_iter().zip(open.cells(tx, "summary").await?) {
                if let Cell::Id(document) = document {
                    summaries.entry(document).or_insert(summary);
                }
            }
        }
        for (index, document) in posted.into_iter().enumerate() {
            let (all, open) = document
                .and_then(|id| counts.get(&id))
                .copied()
                .unwrap_or_default();
            let notice = match document.and_then(|id| summaries.get(&id)) {
                Some(Cell::Str(summary)) => Some(Arc::<str>::from(format!(
                    "{} to review. {summary} The entry is not blocked.",
                    counted(open, "exception", "exceptions")
                ))),
                _ => None,
            };
            out.set(index, DocumentExceptions::EXCEPTION_NOTICE, notice)?;
            out.set(
                index,
                DocumentExceptions::EXCEPTION_COUNT,
                i32::try_from(all).map_err(|_| Error::invariant("Too many exceptions."))?,
            )?;
        }
        Ok(())
    }

    /// Opens the exceptions of this document, or the only one.
    #[method]
    #[rpc(effect = read)]
    async fn action_view_exceptions(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let records = this.as_records();
        let document = the_one(records, tx).await?;
        domain_action(
            tx,
            records,
            "Exceptions",
            "account.exception",
            Vec::new(),
            vec![leaf("move_id", "=", Value::Int(document))],
        )
        .await
    }
}
