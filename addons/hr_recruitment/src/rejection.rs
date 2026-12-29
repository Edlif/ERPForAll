// SPDX-License-Identifier: MIT OR Apache-2.0
//! Why HR turns an application down: a managed list of reasons and the dialog that records one.
use super::{
    applicant::{Applicant, Rejection, advance},
    *,
};
use erp_sdk::serde_json::json;

/// One list for every company, so that reports compare the same reasons.
#[model(
    name = "hr.applicant.reject.reason", description = "Rejection Reason", order = "sequence, name, id",
    constraints = [("_name_present", "CHECK (btrim(name) <> '')", "Enter a reason.")],
    unique_indexes = [("_name_unique", "(lower(btrim(name)))", "This rejection reason already exists.")]
)]
pub struct RejectReason {
    #[field(char, required, size = 128, string = "Reason")]
    pub name: Option<Arc<str>>,
    #[field(integer, default = 10)]
    pub sequence: i32,
    #[field(boolean, default = true)]
    pub active: bool,
}

#[model(
    name = "hr.applicant.reject.wizard",
    description = "Reject Application",
    kind = "transient",
    company_access = parent(edge = "applicant_id"),
    transient_max_age_seconds = 7_200,
    transient_max_count = 500
)]
pub struct RejectWizard {
    #[field(
        many2one,
        comodel = "hr.applicant",
        required,
        readonly,
        string = "Application"
    )]
    pub applicant_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "hr.applicant.reject.reason",
        required,
        string = "Rejection reason"
    )]
    pub reject_reason_id: Option<RecId>,
    #[field(text)]
    pub note: Option<Arc<str>>,
}

#[methods(Applicant, addon = "hr_recruitment")]
impl Applicant {
    /// Reject on the form. The dialog then calls `action_reject` with the chosen reason.
    #[method]
    #[rpc(effect=read)]
    async fn action_open_reject_wizard(
        this: &RecordSet<Applicant>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        require_hr(tx, this.env()).await?;
        let applicant = this.ensure_one()?.as_records();
        applicant.check_access(tx, Operation::Write).await?;
        if matches!(state(tx, applicant).await?.as_ref(), "hired" | "rejected") {
            return Err(Error::user(
                "Only an application in progress can be rejected.",
            ));
        }
        Ok(Value::Json(Arc::new(json!({
            "type": "ir.actions.act_window",
            "name": "Reject Application",
            "res_model": "hr.applicant.reject.wizard",
            "target": "new",
            "views": [[false, "form"]],
            "context": {"default_applicant_id": applicant.int()?}
        }))))
    }

    /// `reject_reason_id` is an active record of `hr.applicant.reject.reason`, `note` an optional
    /// explanation. Repeating the call with the same reason changes nothing, also when that reason
    /// is archived by then, and keeps the first note.
    #[method]
    #[rpc(effect=write)]
    async fn action_reject(
        this: &RecordSet<Applicant>,
        tx: &mut Transaction,
        reject_reason_id: i64,
        note: Option<String>,
    ) -> Result<()> {
        require_hr(tx, this.env()).await?;
        let reason = this
            .env()
            .records("hr.applicant.reject.reason")?
            .browse([reject_reason_id])?;
        reason.check_access(tx, Operation::Read).await?;
        let archived = reason.cell(tx, "active").await? != Cell::Bool(true);
        let note = note.as_deref().unwrap_or_default().trim();
        if note.chars().count() > 500 {
            return Err(Error::validation("Shorten the note to 500 characters."));
        }
        let note = (!note.is_empty()).then(|| note.into());
        let rejection = Rejection {
            reason: reject_reason_id,
            archived,
            note,
        };
        advance(tx, this.as_records(), "rejected", Some(rejection)).await
    }
}

#[methods(RejectWizard, addon = "hr_recruitment")]
impl RejectWizard {
    #[method]
    #[rpc(effect=write)]
    async fn action_confirm(this: &RecordSet<RejectWizard>, tx: &mut Transaction) -> Result<()> {
        let dialog = this.ensure_one()?;
        dialog
            .as_records()
            .check_access(tx, Operation::Write)
            .await?;
        let applicant = dialog.as_records().related(tx, "applicant_id").await?;
        let reason = dialog.as_records().related(tx, "reject_reason_id").await?;
        let note = dialog.get(tx, Self::NOTE).await?;
        applicant
            .call(
                tx,
                "action_reject",
                (reason.int()?, note.map(|note| note.to_string())),
            )
            .await
    }
}
