// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;

#[model(name="hr.leave.history.request",description="Historical leave request",rec_name="source_key",
    company_access=direct(field="company_id",branch="exact",empty="deny"),check_company_auto=true,order="start_on desc,id desc",
    constraints=[("_origin","UNIQUE(company_id,source,source_key)","This historical leave request already exists.")])]
pub struct History {
    #[field(char, required)]
    source: Option<Arc<str>>,
    #[field(char, required, string = "Source request")]
    source_key: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.company",
        required,
        ondelete = "restrict",
        index
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "hr.employee",
        required,
        ondelete = "restrict",
        check_company,
        index
    )]
    employee_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "hr.leave.type",
        required,
        ondelete = "restrict",
        check_company,
        index
    )]
    type_id: Option<RecId>,
    #[field(date, required)]
    start_on: Option<Date>,
    #[field(date, required)]
    end_on: Option<Date>,
    #[field(char, required, string = "Original status")]
    source_state: Option<Arc<str>>,
    #[field(selection,required,selection=[("draft","Draft"),("pending","Pending"),("approved","Approved"),("declined","Declined"),("cancelled","Cancelled")])]
    state: Option<Arc<str>>,
    #[field(integer, required, string = "Original duration (minutes)")]
    minutes: i32,
    #[field(text, required, string = "Documentary evidence")]
    evidence: Option<Arc<str>>,
    #[field(
        text,
        required,
        groups = "hr.group_hr_manager",
        string = "Frozen import"
    )]
    payload: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "hr.leave.history.activation",
        ondelete = "restrict",
        index,
        readonly
    )]
    activation_id: Option<RecId>,
    #[field(
        one2many,
        comodel = "hr.leave.history.decision",
        inverse_name = "request_id",
        readonly
    )]
    decision_ids: Vec<RecId>,
    #[field(
        one2many,
        comodel = "hr.leave.history.debit",
        inverse_name = "request_id",
        readonly
    )]
    debit_ids: Vec<RecId>,
}

#[model(name="hr.leave.history.decision",description="Original leave decision",rec_name="source_key",company_access=parent(edge="request_id"),order="decided_at,id",
    constraints=[("_origin","UNIQUE(request_id,source_key)","This original leave decision is already recorded.")])]
pub struct Decision {
    #[field(
        many2one,
        comodel = "hr.leave.history.request",
        required,
        ondelete = "restrict",
        index
    )]
    request_id: Option<RecId>,
    #[field(char, required, string = "Source decision")]
    source_key: Option<Arc<str>>,
    #[field(char, required, string = "Original previous status")]
    from_state: Option<Arc<str>>,
    #[field(char, required, string = "Original resulting status")]
    to_state: Option<Arc<str>>,
    #[field(datetime, required, string = "Original decision (UTC)")]
    decided_at: Option<DateTime>,
    #[field(char, required, string = "Source actor reference")]
    source_actor: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.users",
        ondelete = "restrict",
        string = "Linked decision maker"
    )]
    actor_id: Option<RecId>,
}

#[model(name="hr.leave.history.debit",description="Original daily leave consumption",rec_name="day",company_access=parent(edge="request_id"),order="day",
    constraints=[("_date","UNIQUE(request_id,day)","Record one total per leave day."),("_minutes","CHECK(minutes>0)","Consumed minutes must be positive.")])]
pub struct Debit {
    #[field(
        many2one,
        comodel = "hr.leave.history.request",
        required,
        ondelete = "restrict",
        index
    )]
    request_id: Option<RecId>,
    #[field(date, required)]
    day: Option<Date>,
    #[field(integer, required)]
    minutes: i32,
    #[field(text, required, string = "Source evidence")]
    evidence: Option<Arc<str>>,
}

#[model(name="hr.leave.history.activation",description="Leave entitlement reconciliation",rec_name="source_key",company_access=direct(field="company_id",branch="exact",empty="deny"),check_company_auto=true,order="as_of desc,id desc",
    constraints=[("_origin","UNIQUE(company_id,source,source_key)","This entitlement reconciliation has already been applied.")])]
pub struct Activation {
    #[field(char, required)]
    source: Option<Arc<str>>,
    #[field(char, required, string = "Source reconciliation")]
    source_key: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.company",
        required,
        ondelete = "restrict",
        index
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "hr.employee",
        required,
        ondelete = "restrict",
        check_company,
        index
    )]
    employee_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "hr.leave.type",
        required,
        ondelete = "restrict",
        check_company,
        index
    )]
    type_id: Option<RecId>,
    #[field(date, required)]
    as_of: Option<Date>,
    #[field(integer, required, string = "Verified remaining minutes")]
    remaining_minutes: i32,
    #[field(text, required, string = "Source balance evidence")]
    evidence: Option<Arc<str>>,
    #[field(
        text,
        required,
        groups = "hr.group_hr_manager",
        string = "Frozen import"
    )]
    payload: Option<Arc<str>>,
    #[field(
        one2many,
        comodel = "hr.leave.history.request",
        inverse_name = "activation_id",
        readonly
    )]
    request_ids: Vec<RecId>,
    #[field(
        one2many,
        comodel = "hr.leave.history.grant",
        inverse_name = "activation_id",
        readonly
    )]
    grant_ids: Vec<RecId>,
}

#[model(name="hr.leave.history.grant",description="Original allocation receipt",rec_name="source_key",company_access=direct(field="company_id",branch="exact",empty="deny",parent="activation_id"),
    constraints=[("_origin","UNIQUE(company_id,source,source_key)","This original entitlement was already applied."),("_allocation","UNIQUE(allocation_id)","This native allocation already has an original receipt.")])]
pub struct Grant {
    #[field(
        many2one,
        comodel = "hr.leave.history.activation",
        required,
        ondelete = "restrict",
        index
    )]
    activation_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.company",
        required,
        ondelete = "restrict",
        index
    )]
    company_id: Option<RecId>,
    #[field(char, required)]
    source: Option<Arc<str>>,
    #[field(char, required, string = "Source allocation")]
    source_key: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "hr.leave.allocation",
        required,
        ondelete = "restrict"
    )]
    allocation_id: Option<RecId>,
    #[field(text, required, string = "Source allocation evidence")]
    evidence: Option<Arc<str>>,
}
