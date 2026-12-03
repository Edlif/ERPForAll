// SPDX-License-Identifier: MIT OR Apache-2.0
//! Dated claims received from a previous system. Live reimbursement and posting never select these records.
use erp_sdk::ValueMap;
use erp_sdk::prelude::*;
mod ledger;
mod restore;
mod stream;

#[model(name="hr.expense.history", description="Historical expense report", order="date desc,id desc",
    company_access=direct(field="company_id",branch="exact",empty="deny"),
    constraints=[("_source","UNIQUE(company_id,source_system,source_key)","This historical expense report already exists."),("_move","UNIQUE(move_id)","This posted entry is already bound to a historical report."),
    ("_claimant","CHECK ((employee_id IS NOT NULL AND claimant_key IS NULL AND claimant_name IS NULL AND claimant_user_id IS NULL) OR (employee_id IS NULL AND NULLIF(BTRIM(claimant_key),'') IS NOT NULL AND NULLIF(BTRIM(claimant_name),'') IS NOT NULL))","Choose the original claimant or a company employee.")])]
pub struct Report {
    #[field(char, required)]
    pub name: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.company",
        required,
        index,
        ondelete = "restrict"
    )]
    pub company_id: Option<RecId>,
    #[field(many2one, comodel = "hr.employee", index, ondelete = "restrict")]
    pub employee_id: Option<RecId>,
    #[field(
        char,
        readonly,
        copy = false,
        string = "Original claimant ID",
        groups = "hr_expense.group_history_auditor,hr_expense.group_history_importer"
    )]
    pub claimant_key: Option<Arc<str>>,
    #[field(char, readonly, copy = false, string = "Original claimant")]
    pub claimant_name: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.users",
        ondelete = "restrict",
        index,
        readonly,
        copy = false,
        string = "Original claimant reader",
        groups = "hr_expense.group_history_auditor,hr_expense.group_history_importer"
    )]
    pub claimant_user_id: Option<RecId>,
    #[field(date, required)]
    pub date: Option<Date>,
    #[field(char, required)]
    pub source_system: Option<Arc<str>>,
    #[field(char, required)]
    pub source_key: Option<Arc<str>>,
    #[field(selection,selection=[("employee","Employee"),("company","Company")],required)]
    pub paid_by: Option<Arc<str>>,
    #[field(selection,selection=[("draft","Draft"),("submitted","Submitted"),("approved","Approved"),("posted","Posted"),("paid","Paid"),("reversed","Reversed"),("refused","Refused")],required)]
    pub state: Option<Arc<str>>,
    #[field(many2one, comodel = "res.currency", required, ondelete = "restrict")]
    pub company_currency_id: Option<RecId>,
    #[field(monetary, currency_field = "company_currency_id", required)]
    pub amount_company: Decimal,
    #[field(datetime, string = "Source approval time")]
    pub approved_at: Option<DateTime>,
    #[field(
        many2one,
        comodel = "res.users",
        ondelete = "restrict",
        string = "Original approver"
    )]
    pub approved_by_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.move",
        ondelete = "restrict",
        groups = "account.group_account_user,hr_expense.group_history_importer"
    )]
    pub move_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.move",
        ondelete = "restrict",
        groups = "account.group_account_user,hr_expense.group_history_importer"
    )]
    pub reversal_id: Option<RecId>,
    #[field(
        many2many,
        comodel = "account.partial.reconcile",
        relation = "hr_expense_history_partial_rel",
        column1 = "report_id",
        column2 = "partial_id",
        readonly,
        copy = false,
        groups = "account.group_account_user,hr_expense.group_history_importer"
    )]
    pub settlement_ids: Vec<RecId>,
    #[field(
        one2many,
        comodel = "hr.expense.history.item",
        inverse_name = "report_id",
        readonly,
        copy = false
    )]
    pub item_ids: Vec<RecId>,
    #[field(
        one2many,
        comodel = "hr.expense.history.receipt",
        inverse_name = "report_id",
        readonly,
        copy = false
    )]
    pub receipt_ids: Vec<RecId>,
    #[field(
        json,
        required,
        groups = "account.group_account_user,hr_expense.group_history_importer",
        readonly,
        copy = false
    )]
    pub original: Option<erp_sdk::serde_json::Value>,
}

#[methods(Report, addon = "hr_expense")]
impl Report {
    #[method]
    #[rpc(effect=read)]
    async fn action_open_receipts(this: &RecordSet<Report>, tx: &mut Transaction) -> Result<Value> {
        let report = this.as_records();
        let id = report.ensure_one()?.int()?;
        report.check_access(tx, erp_sdk::Operation::Read).await?;
        Ok(Value::Map(Arc::new(ValueMap::from([
            ("type".into(), Value::str("ir.actions.act_window")),
            ("name".into(), Value::str("Original receipts")),
            ("res_model".into(), Value::str("hr.expense.history.receipt")),
            ("target".into(), Value::str("current")),
            (
                "views".into(),
                Value::list([
                    Value::list([Value::False, Value::str("list")]),
                    Value::list([Value::False, Value::str("form")]),
                ]),
            ),
            (
                "domain".into(),
                Value::list([Value::list([
                    Value::str("report_id"),
                    Value::str("="),
                    Value::Int(id),
                ])]),
            ),
        ]))))
    }
}

#[model(name="hr.expense.history.item",description="Historical expense item",
    company_access=parent(edge="report_id"),constraints=[("_source","UNIQUE(report_id,source_key)","This report already contains the original item.")])]
pub struct Item {
    #[field(
        many2one,
        comodel = "hr.expense.history",
        required,
        index,
        ondelete = "restrict"
    )]
    pub report_id: Option<RecId>,
    #[field(char, required)]
    pub source_key: Option<Arc<str>>,
    #[field(char, required)]
    pub name: Option<Arc<str>>,
    #[field(date, required)]
    pub date: Option<Date>,
    #[field(many2one, comodel = "res.currency", required, ondelete = "restrict")]
    pub currency_id: Option<RecId>,
    #[field(monetary, required, currency_field = "currency_id")]
    pub amount: Decimal,
    #[field(many2one, comodel = "res.currency", required, ondelete = "restrict")]
    pub company_currency_id: Option<RecId>,
    #[field(monetary, required, currency_field = "company_currency_id")]
    pub amount_company: Decimal,
    #[field(
        many2many,
        comodel = "account.move.line",
        relation = "hr_expense_history_cost_rel",
        column1 = "item_id",
        column2 = "line_id",
        readonly,
        copy = false,
        groups = "account.group_account_user,hr_expense.group_history_importer"
    )]
    pub cost_line_ids: Vec<RecId>,
}

#[model(name="hr.expense.history.receipt",description="Historical expense receipt",company_access=parent(edge="report_id"),
    constraints=[("_source","UNIQUE(report_id,source_key)","This report already contains the original receipt."), ("_file", "UNIQUE(attachment_id)", "This file is already bound to an original receipt.")])]
pub struct Receipt {
    #[field(
        many2one,
        comodel = "hr.expense.history",
        required,
        index,
        ondelete = "restrict"
    )]
    pub report_id: Option<RecId>,
    #[field(many2one, comodel = "hr.expense.history.item", ondelete = "restrict")]
    pub item_id: Option<RecId>,
    #[field(char, required)]
    pub source_key: Option<Arc<str>>,
    #[field(char, required)]
    pub name: Option<Arc<str>>,
    #[field(char, required)]
    pub mimetype: Option<Arc<str>>,
    #[field(char, required)]
    pub sha256: Option<Arc<str>>,
    #[field(integer, required)]
    pub size: i32,
    #[field(boolean, default = false, readonly, string = "Original file verified")]
    pub content_verified: bool,
    #[field(
        many2one,
        comodel = "ir.attachment",
        string = "Original file",
        ondelete = "restrict",
        readonly,
        copy = false
    )]
    pub attachment_id: Option<RecId>,
    #[field(
        char,
        readonly,
        copy = false,
        groups = "hr_expense.group_history_importer"
    )]
    pub upload_identity: Option<Arc<str>>,
    #[field(binary)]
    pub content: Option<Blob>,
}

macro_rules! immutable {
    ($record:ident) => {
        #[methods($record, addon = "hr_expense")]
        impl $record {
            #[method(override)]
            async fn create(
                this: &RecordSet<$record>,
                tx: &mut Transaction,
                rows: Vec<RawVals>,
                sup: Super,
            ) -> Result<Records> {
                if !restore::trusted(this.env()) {
                    return Err(Error::access(
                        "Restore the complete original expense report.",
                    ));
                }
                sup.call(tx, this.as_records(), (rows,)).await
            }
            #[method(override)]
            async fn write(
                this: &RecordSet<$record>,
                tx: &mut Transaction,
                vals: RawVals,
                sup: Super,
            ) -> Result<()> {
                if !restore::trusted(this.env()) {
                    return Err(Error::validation("Original expense evidence is immutable."));
                }
                sup.call(tx, this.as_records(), (vals,)).await
            }
            #[method(override)]
            async fn unlink(
                this: &RecordSet<$record>,
                tx: &mut Transaction,
                sup: Super,
            ) -> Result<()> {
                let _ = (this, tx, sup);
                Err(Error::validation("Original expense evidence is immutable."))
            }
        }
    };
}
immutable!(Report);
immutable!(Item);
immutable!(Receipt);
