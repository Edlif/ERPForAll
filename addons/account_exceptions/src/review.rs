// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a person does with a finding: decide, take the decision back, add a note, and open what
//! it is about. A decision changes the finding only; the entry is corrected in the usual way.
//!
//! People hold no right to write findings. Each method checks the group and that its caller may
//! read the finding, and then writes by SQL ([`store::review`]). "No action needed" teaches the
//! check, which looks up the findings that are in that state when it runs. For a changed bank
//! account it says that the account was verified, which the people who changed it cannot say; while
//! the change waits, nobody can say that it was corrected ([`banks::held`]).

use erp_addon_base::ir_actions::IrActionsServer;
use erp_addon_base::server_action::{ActionResult, RunnerCtx};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::json;
use erp_sdk::{BoxFuture, Operation};

use crate::finding::Exception;
use crate::store::{self, Step};
use crate::texts::Facts;
use crate::{banks, counted, db, notification, only_accounting_users};

/// Longest note, as the prompts of the form allow it.
const NOTE_CHARS: usize = 2000;

/// What the comparison of a finding was about.
const COMPARED: [&str; 10] = [
    "kind",
    "company_id",
    "move_type",
    "journal_id",
    "partner_id",
    "account_id",
    "product_id",
    "basis_level",
    "basis_from",
    "accept_key",
];

#[extend(IrActionsServer, addon = "account_exceptions")]
struct ReviewActions {
    #[field(
        selection,
        selection_add = [
            ("exception_corrected", "Mark exceptions as corrected"),
            ("exception_no_action", "Mark exceptions as no action needed"),
        ],
        ondelete = [("exception_corrected", "cascade"), ("exception_no_action", "cascade")]
    )]
    state: Option<Arc<str>>,
}

erp_addon_base::server_action_runner!(
    /// `exception_corrected`: marks the chosen exceptions as corrected.
    CORRECTED = { state: "exception_corrected", multi: true, run: correct_chosen }
);
erp_addon_base::server_action_runner!(
    /// `exception_no_action`: marks the chosen exceptions as no action needed.
    NO_ACTION = { state: "exception_no_action", multi: true, run: accept_chosen }
);

fn correct_chosen(ctx: RunnerCtx<'_>) -> BoxFuture<'_, Result<Option<ActionResult>>> {
    Box::pin(decide_chosen(ctx, Step::Corrected))
}

fn accept_chosen(ctx: RunnerCtx<'_>) -> BoxFuture<'_, Result<Option<ActionResult>>> {
    Box::pin(decide_chosen(ctx, Step::NoAction))
}

/// Decides on the chosen exceptions that wait for a review and tells how many they were.
async fn decide_chosen(mut ctx: RunnerCtx<'_>, step: Step) -> Result<Option<ActionResult>> {
    let chosen = ctx.records();
    only_accounting_users(ctx.tx(), chosen.env(), "review exceptions").await?;
    let readable = chosen.filtered_access(ctx.tx(), Operation::Read).await?;
    let held = banks::held(ctx.tx(), &readable, step).await?;
    let decidable = readable.ids().into_iter().filter(|id| !held.contains(id));
    let decidable = readable.browse(decidable)?;
    let done = store::review(ctx.tx(), &decidable, step, None).await?;
    let number =
        |len: usize| i64::try_from(len).map_err(|_| Error::invariant("Too many exceptions."));
    let held = number(held.len())?;
    if done == 0 {
        return Err(if held > 0 {
            banks::refusal(step)
        } else {
            Error::user("None of the chosen exceptions waits for a review.")
        });
    }
    let skipped = number(chosen.len())? - done - held;
    let mut message = counted(done, "exception", "exceptions");
    message.push_str(match step {
        Step::NoAction => {
            " marked as no action needed. The same patterns will not be flagged again. Reopen an \
             exception to undo this, unless it verified a bank account."
        }
        _ => " marked as corrected.",
    });
    if held > 0 {
        message.push_str(&format!(" {held} left out: "));
        message.push_str(match step {
            Step::NoAction => {
                "you changed the bank account or its contact yourself, so another accountant must \
                 confirm it with the vendor."
            }
            _ => {
                "the bank account still has values that nobody verified. Put the verified values \
                 back, or let another accountant confirm the new ones with No action needed."
            }
        });
    }
    if skipped > 0 {
        message.push_str(&format!(
            " {skipped} skipped: only an exception to review can be decided."
        ));
    }
    Ok(Some(ActionResult::new(notification(&message))?))
}

/// The text of a note without the blanks around it.
fn written(note: &str) -> Result<Option<&str>> {
    let note = note.trim();
    if note.chars().count() > NOTE_CHARS {
        return Err(Error::validation(format!(
            "A note has at most {NOTE_CHARS} characters."
        )));
    }
    Ok(Some(note).filter(|note| !note.is_empty()))
}

/// Takes one step on one exception for the caller; `refusal` answers when it is not in a state
/// for it.
async fn take(
    this: &RecordSet<Exception>,
    tx: &mut Transaction,
    step: Step,
    note: Option<&str>,
    refusal: &str,
) -> Result<()> {
    let exception = this.ensure_one()?.as_records();
    only_accounting_users(tx, this.env(), "review exceptions").await?;
    exception.check_access(tx, Operation::Read).await?;
    if step == Step::Reopened
        && let Some(reason) = store::stays_decided(tx, exception.int()?).await?
    {
        return Err(Error::user(reason));
    }
    if !banks::held(tx, exception, step).await?.is_empty() {
        return Err(banks::refusal(step));
    }
    if store::review(tx, exception, step, note).await? == 0 {
        return Err(Error::user(refusal));
    }
    Ok(())
}

const DECIDED: &str = "This exception no longer waits for a review. Reload the page to see what was \
                       decided, and reopen it to decide again.";

async fn shipped_view(tx: &mut Transaction, addon: &str, name: &str) -> Result<i64> {
    tx.query(
        "SELECT res_id::int8 FROM ir_model_data \
         WHERE module = $1 AND name = $2 AND model = 'ir.ui.view'",
        &[&addon, &name],
    )
    .await?
    .first()
    .ok_or_else(|| Error::invariant(format!("The view {addon}.{name} is missing.")))?
    .try_get(0)
    .map_err(db)
}

/// Opens the entry in `field` with the form of its type: the one of invoices or of journal
/// entries.
async fn open_entry(
    this: &RecordSet<Exception>,
    tx: &mut Transaction,
    field: &str,
    title: &str,
) -> Result<Value> {
    let exception = this.ensure_one()?.as_records();
    exception.check_access(tx, Operation::Read).await?;
    let entry = exception.related(tx, field).await?;
    let Some(id) = entry.ids().first().copied() else {
        return Err(Error::user("This exception has no other document."));
    };
    let form = match entry.cell(tx, "move_type").await? {
        Cell::Str(kind) if &*kind == "entry" => "view_move_form",
        _ => "view_invoice_form",
    };
    let view = shipped_view(tx, "account", form).await?;
    Ok(Value::Json(Arc::new(json!({
        "type": "ir.actions.act_window",
        "name": title,
        "res_model": "account.move",
        "res_id": id,
        "target": "current",
        "views": [[view, "form"]],
    }))))
}

#[methods(Exception, addon = "account_exceptions")]
impl Exception {
    /// The entry was wrong and is corrected.
    #[method]
    #[rpc(effect = write)]
    async fn action_mark_corrected(
        this: &RecordSet<Exception>,
        tx: &mut Transaction,
        prompt_value: Option<String>,
    ) -> Result<()> {
        let note = written(prompt_value.as_deref().unwrap_or_default())?;
        take(this, tx, Step::Corrected, note, DECIDED).await
    }

    /// The entry is right; `prompt_value` says why. The check learns from it.
    #[method]
    #[rpc(effect = write)]
    async fn action_no_action(
        this: &RecordSet<Exception>,
        tx: &mut Transaction,
        prompt_value: String,
    ) -> Result<()> {
        let note = written(&prompt_value)?;
        if note.is_none() {
            return Err(Error::validation("Say why this entry is correct."));
        }
        take(this, tx, Step::NoAction, note, DECIDED).await
    }

    /// Takes a decision back, and with it what the check learned from it.
    #[method]
    #[rpc(effect = write)]
    async fn action_reopen(this: &RecordSet<Exception>, tx: &mut Transaction) -> Result<()> {
        let refusal = "This exception already waits for a review.";
        take(this, tx, Step::Reopened, None, refusal).await
    }

    #[method]
    #[rpc(effect = write)]
    async fn action_add_note(
        this: &RecordSet<Exception>,
        tx: &mut Transaction,
        prompt_value: String,
    ) -> Result<()> {
        let note = written(&prompt_value)?;
        if note.is_none() {
            return Err(Error::validation("Enter a note."));
        }
        let refusal = "This is already the note of the exception.";
        take(this, tx, Step::Note, note, refusal).await
    }

    #[method]
    #[rpc(effect = read)]
    async fn action_open_document(
        this: &RecordSet<Exception>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        open_entry(this, tx, "move_id", "Document").await
    }

    /// Opens the earlier document that looks the same.
    #[method]
    #[rpc(effect = read)]
    async fn action_open_related(
        this: &RecordSet<Exception>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        open_entry(this, tx, "related_move_id", "Other Document").await
    }

    /// Opens the journal items that were compared with the line of the finding, and the line; for
    /// an unusual account by account.
    #[method]
    #[rpc(effect = read)]
    async fn action_open_similar(
        this: &RecordSet<Exception>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let exception = this.ensure_one()?.as_records();
        exception.check_access(tx, Operation::Read).await?;
        let facts = exception.read(tx, &COMPARED).await?;
        let facts = Facts(facts.into_iter().next().unwrap_or_default());
        let by_account = match facts.text("kind") {
            Some("amount") => false,
            Some("account") => true,
            _ => {
                return Err(Error::user(
                    "This exception does not come from a comparison with other entries.",
                ));
            }
        };
        let family = match facts.text("move_type").unwrap_or_default() {
            kind if kind.starts_with("in_") => json!(["in_invoice", "in_receipt", "in_refund"]),
            kind if kind.starts_with("out_") => {
                json!(["out_invoice", "out_receipt", "out_refund"])
            }
            _ => json!(["entry"]),
        };
        let entry = family == json!(["entry"]);
        let Some(Value::Date(since)) = facts.0.get("basis_from") else {
            return Err(Error::invariant("A comparison has no first day."));
        };
        let mut items = vec![
            json!(["company_id", "=", facts.id("company_id")]),
            json!(["parent_state", "=", "posted"]),
            json!(["display_type", "=", "product"]),
            json!(["date", ">=", since.to_string()]),
            json!(["move_id.move_type", "in", family]),
            json!(["move_id.full_reversal_of_id", "=", false]),
        ];
        let level = facts.text("basis_level").unwrap_or_default();
        if !by_account {
            items.push(json!(["account_id", "=", facts.id("account_id")]));
        }
        if matches!(level, "partner_product" | "partner") {
            let partner = facts.id("partner_id");
            items.push(json!(["partner_id.commercial_partner_id", "=", partner]));
        }
        if matches!(level, "partner_product" | "product") {
            items.push(json!(["product_id", "=", facts.id("product_id")]));
        } else if !entry {
            items.push(json!(["product_id", "=", false]));
        }
        if level == "journal" || entry && by_account {
            items.push(json!(["journal_id", "=", facts.id("journal_id")]));
        }
        if level == "journal" {
            // debits are compared with debits; the key ends in the sign
            let credit = facts
                .text("accept_key")
                .is_some_and(|key| key.ends_with(":-1"));
            items.push(json!(["balance", if credit { "<" } else { ">" }, 0]));
            items.push(json!(["partner_id", "=", false]));
        }
        let list = shipped_view(tx, "account_exceptions", "similar_list").await?;
        let item = shipped_view(tx, "account", "view_move_line_readonly_form").await?;
        let context = if by_account {
            json!({"create": false, "search_default_groupby_account": true})
        } else {
            json!({"create": false})
        };
        Ok(Value::Json(Arc::new(json!({
            "type": "ir.actions.act_window",
            "name": "Similar Entries",
            "res_model": "account.move.line",
            "target": "current",
            "views": [[list, "list"], [item, "form"]],
            "domain": items,
            "context": context,
        }))))
    }
}
