// SPDX-License-Identifier: MIT OR Apache-2.0
//! Presentation of native dimensions on vendor bills. Posting validates eligibility independently.
use crate::moves::{AccountMove, AccountMoveLine};
use erp_sdk::client_actions::ClientActionDecl;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Map, Value as Json};

#[extend(AccountMove, addon = "account")]
pub struct BillDimensionMoveEditor {
    /// Whether the bill's company has opted into posting native ledger dimensions.
    #[field(
        boolean,
        related = "company_id.native_bill_dimensions",
        readonly = true
    )]
    pub native_bill_dimensions: bool,
    /// Only financial journal items, including historical entries created before this feature.
    #[field(one2many, comodel = "account.move.line", inverse_name = "move_id",
        domain = [("bill_commercial_only", "!=", true)], readonly = true, copy = false, string="Journal Items")]
    pub posting_line_ids: Vec<RecId>,
}

#[extend(AccountMoveLine, addon = "account")]
pub struct BillDimensionLineEditor {
    /// Drives both the standalone form and virtual one-to-many editor.
    #[field(boolean, compute = "_compute_bill_dimension_eligible", readonly = true)]
    pub bill_dimension_eligible: bool,
    /// A draft may retain an assignment after its expense account or the company setting changes.
    #[field(boolean, compute = "_compute_bill_dimension_eligible", readonly = true)]
    pub bill_dimension_clear_only: bool,
}

#[methods(AccountMoveLine, addon = "account")]
impl BillDimensionLineEditor {
    #[compute(depends = ["move_id.state", "move_id.move_type", "move_id.native_bill_dimensions", "account_id.internal_group", "display_type", "bill_commercial_only", "bill_dimension_allocation"])]
    async fn _compute_bill_dimension_eligible(
        this: &RecordSet<AccountMoveLine>,
        tx: &mut Transaction,
        out: &mut Assign<'_, AccountMoveLine>,
    ) -> Result<()> {
        for (index, line) in this.iter().enumerate() {
            let records = line.as_records();
            let parent = records.related(tx, "move_id").await?;
            let account = records.related(tx, "account_id").await?;
            // Historical analytic distributions are not evidence of native GL postings. A
            // posted assignment stays readable even if the company later disables the feature.
            let recorded = matches!(
                records.cell(tx, "bill_commercial_only").await?,
                Cell::Bool(true)
            );
            let draft = !parent.is_empty()
                && !matches!(parent.cell(tx, "state").await?, Cell::Str(v) if v.as_ref() != "draft");
            let eligible = recorded
                || draft
                    && !account.is_empty()
                    && matches!(
                        parent.cell(tx, "native_bill_dimensions").await?,
                        Cell::Bool(true)
                    )
                    && matches!(parent.cell(tx, "move_type").await?, Cell::Str(v) if matches!(v.as_ref(), "in_invoice" | "in_refund"))
                    && matches!(records.cell(tx, "display_type").await?, Cell::Str(v) if v.as_ref() == "product")
                    && matches!(account.cell(tx, "internal_group").await?, Cell::Str(v) if v.as_ref() == "expense");
            out.set(
                index,
                BillDimensionLineEditor::BILL_DIMENSION_ELIGIBLE,
                eligible,
            )?;
            out.set(
                index, BillDimensionLineEditor::BILL_DIMENSION_CLEAR_ONLY,
                draft && !eligible && matches!(records.cell(tx, "bill_dimension_allocation").await?, Cell::Json(v) if !v.is_null()),
            )?;
        }
        Ok(())
    }
}

#[erp_sdk::__private::linkme::distributed_slice(erp_sdk::views::FIELD_WIDGETS)]
#[linkme(crate = erp_sdk::__private::linkme)]
static BILL_DIMENSIONS_WIDGET: erp_sdk::views::WidgetDecl =
    erp_sdk::views::WidgetDecl::new("account.bill_dimension_allocation", &["json", "text"]);

fn preview_id(params: &Map<String, Json>) -> Result<i64> {
    if params.len() == 1
        && let Some(id) = params
            .get("move_id")
            .and_then(Json::as_i64)
            .filter(|id| *id > 0)
    {
        return Ok(id);
    }
    Err(Error::validation(
        "Select a saved bill to preview its journal.",
    ))
}

fn declarations() -> Result<Vec<ClientActionDecl>> {
    Ok(vec![ClientActionDecl::new(
        "account.bill_journal_preview",
        "Journal Preview",
        |env, tx, params| {
            Box::pin(async move {
                let id = preview_id(params)?;
                let bill = env.records("account.move")?.browse([id])?;
                bill.check_access(tx, erp_sdk::Operation::Read).await?;
                if !matches!(bill.cell(tx, "state").await?, Cell::Str(state) if state.as_ref() == "draft")
                    || !matches!(bill.cell(tx, "move_type").await?, Cell::Str(kind) if matches!(kind.as_ref(), "in_invoice" | "in_refund"))
                    || !matches!(
                        bill.cell(tx, "native_bill_dimensions").await?,
                        Cell::Bool(true)
                    )
                {
                    return Err(Error::user(
                        "Select a draft vendor bill in a company with native bill dimensions enabled.",
                    ));
                }
                Ok(params.clone())
            })
        },
    )?])
}
erp_sdk::client_action_declarations!(declarations);

#[cfg(test)]
mod tests {
    use super::*;
    use erp_sdk::serde_json::json;
    #[test]
    fn preview_requires_one_saved_bill_id() {
        for invalid in [
            json!({}),
            json!({"move_id":0}),
            json!({"move_id":1, "company_id":3}),
        ] {
            assert!(preview_id(invalid.as_object().unwrap()).is_err());
        }
        assert_eq!(
            preview_id(json!({"move_id":42}).as_object().unwrap()).unwrap(),
            42
        );
    }
}
