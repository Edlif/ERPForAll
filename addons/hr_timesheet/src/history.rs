// SPDX-License-Identifier: MIT OR Apache-2.0
//! Original employee time imported from another system. Operational approval, cost
//! allocation and billing workflows consume live entries only.
use erp_sdk::prelude::*;

#[model(
    name = "hr.timesheet.history",
    description = "Historical time entry",
    order = "work_date desc,id desc",
    company_access = direct(field = "company_id", branch = "exact", empty = "deny"),
    check_company_auto = true,
    constraints = [("_source_identity", "UNIQUE(company_id,source_system,source_key)", "This historical time entry has already been imported.")]
)]
pub struct HistoricalTime {
    #[field(text, required, string = "Activity")]
    pub name: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.company",
        required,
        ondelete = "restrict",
        index
    )]
    pub company_id: Option<RecId>,
    #[field(char, required, string = "Source system")]
    pub source_system: Option<Arc<str>>,
    #[field(char, required, string = "Source entry ID")]
    pub source_key: Option<Arc<str>>,
    #[field(char, required, string = "Source employee ID")]
    pub source_employee: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "hr.employee",
        ondelete = "restrict",
        check_company,
        index
    )]
    pub employee_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "project.project",
        ondelete = "restrict",
        check_company,
        index
    )]
    pub project_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "project.task",
        ondelete = "restrict",
        check_company,
        index
    )]
    pub task_id: Option<RecId>,
    #[field(date, required, index, string = "Work date")]
    pub work_date: Option<Date>,
    #[field(float, digits = 0, required, string = "Signed hours")]
    pub hours: Decimal,
    #[field(char, string = "Source approval status")]
    pub review_status: Option<Arc<str>>,
    #[field(char, string = "Source billing status")]
    pub billing_status: Option<Arc<str>>,
    #[field(char, string = "Source invoice ID")]
    pub source_invoice: Option<Arc<str>>,
    #[field(char, string = "Source correction of")]
    pub source_correction: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.currency",
        related = "company_id.currency_id",
        readonly
    )]
    pub currency_id: Option<RecId>,
    #[field(float, digits = 0, string = "Source amount in company currency")]
    pub source_amount: Decimal,
    /// Keeps original actors, approvals, project identities and allocations when they
    /// cannot be represented by a current native relationship.
    #[field(text, required, string = "Source evidence")]
    pub evidence: Option<Arc<str>>,
}

// The bulk loader checks create and write ACLs up front, even on an initial insertion.
// Verified history is append-only through the loader and direct RPCs alike.
#[methods(HistoricalTime, addon = "hr_timesheet")]
impl HistoricalTime {
    #[method(override)]
    async fn write(
        this: &RecordSet<HistoricalTime>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        let _ = (this, tx, vals, sup);
        Err(Error::validation(
            "Imported timesheet history is immutable.",
        ))
    }

    #[method(override)]
    async fn unlink(
        this: &RecordSet<HistoricalTime>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<()> {
        let _ = (this, tx, sup);
        Err(Error::validation(
            "Imported timesheet history is immutable.",
        ))
    }
}
