// SPDX-License-Identifier: MIT OR Apache-2.0
//! The managed list of loss reasons and the dialog that records one on a lost deal.
use crate::{CrmLead, lifecycle};
use erp_sdk::prelude::*;
use erp_sdk::{Operation, serde_json::json};

/// One list for every company, so that reports compare the same reasons.
#[model(
    name = "crm.loss.reason", description = "Loss Reason", order = "sequence, name, id",
    constraints = [("_name_present", "CHECK (btrim(name) <> '')", "Enter a reason name.")],
    unique_indexes = [("_name_unique", "(lower(btrim(name)))", "This loss reason already exists.")]
)]
pub struct LossReason {
    #[field(char, required = true, size = 128, string = "Reason")]
    pub name: Option<Arc<str>>,
    #[field(integer, default = 10)]
    pub sequence: i32,
    #[field(boolean, default = true)]
    pub active: bool,
}

#[model(name = "crm.lose.wizard", description = "Mark Lost", kind = "transient", company_access = parent(edge = "lead_id"),
    transient_max_age_seconds = 7200, transient_max_count = 1000)]
pub struct LoseWizard {
    #[field(
        many2one,
        comodel = "crm.lead",
        required = true,
        readonly = true,
        string = "Deal"
    )]
    pub lead_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "crm.loss.reason",
        required = true,
        string = "Loss Reason"
    )]
    pub lost_reason_id: Option<RecId>,
    #[field(text)]
    pub note: Option<Arc<str>>,
}

#[methods(CrmLead, addon = "crm")]
impl CrmLead {
    /// Mark Lost on the form. The dialog then calls `action_lose` with the chosen reason.
    #[method]
    #[rpc(effect = read)]
    async fn action_open_lose_wizard(
        this: &RecordSet<CrmLead>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let lead = this.ensure_one()?.as_records();
        lead.check_access(tx, Operation::Write).await?;
        if lead.cell(tx, "state").await? != Cell::Str("open".into()) {
            return Err(Error::user(
                "Only an open lead or opportunity can be marked as lost.",
            ));
        }
        Ok(Value::Json(Arc::new(
            json!({"type":"ir.actions.act_window","name":"Mark Lost","res_model":"crm.lose.wizard","target":"new","views":[[false,"form"]],"context":{"default_lead_id":lead.int()?}}),
        )))
    }
}

#[methods(LoseWizard, addon = "crm")]
impl LoseWizard {
    #[method]
    #[rpc(effect = write)]
    async fn action_confirm(this: &RecordSet<LoseWizard>, tx: &mut Transaction) -> Result<()> {
        let wizard = this.ensure_one()?;
        wizard
            .as_records()
            .check_access(tx, Operation::Write)
            .await?;
        let lead = wizard.as_records().related(tx, "lead_id").await?;
        let reason = wizard.as_records().related(tx, "lost_reason_id").await?;
        let note = wizard.get(tx, Self::NOTE).await?;
        lead.with_env(lifecycle::clean_env(this.env()))
            .call(
                tx,
                "action_lose",
                (reason.int()?, note.map(|note| note.to_string())),
            )
            .await
    }
}
