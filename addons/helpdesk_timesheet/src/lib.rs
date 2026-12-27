// SPDX-License-Identifier: MIT OR Apache-2.0
//! Track ticket work on the same entries as the follow-up project.
erp_sdk::addon!(
    name = "helpdesk_timesheet",
    depends = ["base", "hr_timesheet", "helpdesk_project"]
);
use erp_sdk::{Operation, prelude::*, serde_json::json};
erp_sdk::model_ref!(Ticket = "helpdesk.ticket");
erp_sdk::model_ref!(Entry = "hr.timesheet.entry");
erp_sdk::model_ref!(Team = "helpdesk.team");

#[extend(Team, addon = "helpdesk_timesheet")]
pub struct TeamTime {
    #[field(
        many2one,
        comodel = "project.project",
        ondelete = "restrict",
        groups = "project.group_project_user",
        string = "Default timesheet project",
        help = "Use this project for tickets without a follow-up. An unavailable default blocks logging instead of charging internal time."
    )]
    pub timesheet_project_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "project.task",
        ondelete = "restrict",
        groups = "project.group_project_user",
        string = "Default timesheet task"
    )]
    pub timesheet_task_id: Option<RecId>,
}

#[methods(Team, addon = "helpdesk_timesheet")]
impl TeamTime {
    #[onchange("timesheet_project_id")]
    async fn _onchange_timesheet_project(
        this: &RecordSet<Team>,
        tx: &mut Transaction,
    ) -> Result<OnchangeResult> {
        let team = this.as_records();
        let task = team.related(tx, "timesheet_task_id").await?;
        if !task.is_empty() {
            let project = team.cell(tx, "timesheet_project_id").await?;
            if project == Cell::Null || task.cell(tx, "project_id").await? != project {
                return Ok(OnchangeResult::none().value("timesheet_task_id", Value::False));
            }
        }
        Ok(OnchangeResult::none())
    }

    #[constrains("timesheet_project_id", "timesheet_task_id")]
    async fn _check_time_defaults(this: &RecordSet<Team>, tx: &mut Transaction) -> Result<()> {
        for team in this.as_records().iter() {
            let project = team.related(tx, "timesheet_project_id").await?;
            let task = team.related(tx, "timesheet_task_id").await?;
            check_defaults(tx, &team, &project, &task).await?;
        }
        Ok(())
    }
}

async fn check_defaults(
    tx: &mut Transaction,
    team: &Records,
    project: &Records,
    task: &Records,
) -> Result<()> {
    let company = team.cell(tx, "company_id").await?;
    for work in [project, task] {
        if work.is_empty() {
            continue;
        }
        work.check_access(tx, Operation::Read).await?;
        let owner = work.cell(tx, "company_id").await?;
        if owner != Cell::Null && owner != company {
            return Err(Error::validation(
                "Choose timesheet work in the support team's company.",
            ));
        }
    }
    if !task.is_empty()
        && (project.is_empty() || task.cell(tx, "project_id").await? != Cell::Id(project.int()?))
    {
        return Err(Error::validation(
            "Choose a timesheet task on the team's default project.",
        ));
    }
    Ok(())
}

/// Explicit follow-ups and team defaults are equally subject to the ticket's customer scope.
/// Recheck when logging because projects, tasks and contact ownership can change.
async fn validate_time_customer(
    tx: &mut Transaction,
    ticket: &Records,
    work: &Records,
) -> Result<()> {
    if !work.is_empty() && !work.related(tx, "partner_id").await?.is_empty() {
        ticket
            .call::<_, ()>(tx, "_helpdesk_validate_document", (work.clone(),))
            .await?;
    }
    Ok(())
}

/// Ticket-specific work takes precedence. On teams that require a project, a missing role
/// or inaccessible explicit link is a refusal, never permission to book another project.
async fn time_target(tx: &mut Transaction, ticket: &Records) -> Result<Option<Records>> {
    let team = ticket.related(tx, "team_id").await?;
    // Only inspect whether the policy is enabled. All project and task reads use the caller.
    let configured = matches!(
        team.sudo(true).cell(tx, "timesheet_project_id").await?,
        Cell::Id(_)
    );
    if !tx
        .has_group(ticket.env(), "project.group_project_user")
        .await?
    {
        if configured {
            return Err(Error::access(
                "Project access is required to log time for this team.",
            ));
        }
        return Ok(None);
    }
    for field in ["followup_task_id", "followup_project_id"] {
        let work = ticket.related(tx, field).await?;
        if !work.is_empty() && (configured || work.has_access(tx, Operation::Read).await?) {
            work.check_access(tx, Operation::Read).await?;
            validate_time_customer(tx, ticket, &work).await?;
            if field == "followup_task_id" {
                let project = work.related(tx, "project_id").await?;
                if configured && project.is_empty() {
                    return Err(Error::validation(
                        "Link the follow-up task to a project before logging time.",
                    ));
                }
                if let Cell::Id(linked) = ticket.cell(tx, "followup_project_id").await?
                    && work.cell(tx, "project_id").await? != Cell::Id(linked)
                {
                    return Err(Error::validation(
                        "The follow-up task belongs to another project.",
                    ));
                }
                // The time service accepts assigned tasks on private projects. Never
                // read a hidden project or fall back to a different one.
                if !project.is_empty()
                    && (configured || project.has_access(tx, Operation::Read).await?)
                {
                    project.check_access(tx, Operation::Read).await?;
                    validate_time_customer(tx, ticket, &project).await?;
                }
            }
            return Ok(Some(work));
        }
    }
    if !configured {
        return Ok(None);
    }
    let project = team.related(tx, "timesheet_project_id").await?;
    let task = team.related(tx, "timesheet_task_id").await?;
    check_defaults(tx, &team, &project, &task).await?;
    validate_time_customer(tx, ticket, &project).await?;
    validate_time_customer(tx, ticket, &task).await?;
    Ok(Some(if task.is_empty() { project } else { task }))
}

#[extend(Ticket, addon = "helpdesk_timesheet")]
pub struct TicketTime {}
#[methods(Ticket, addon = "helpdesk_timesheet")]
impl TicketTime {
    #[method]
    #[rpc(effect=read)]
    async fn action_log_time(this: &RecordSet<Ticket>, tx: &mut Transaction) -> Result<Value> {
        this.as_records().check_access(tx, Operation::Read).await?;
        Ok(Value::Json(Arc::new(
            json!({"type":"ir.actions.client","tag":"hr_timesheet.weekly","name":"Log ticket time","params":{"source":"helpdesk.ticket","source_id":this.as_records().int()?}}),
        )))
    }
}
#[extend(Entry, addon = "helpdesk_timesheet")]
pub struct TicketEntry {
    #[field(
        many2one,
        comodel = "helpdesk.ticket",
        ondelete = "restrict",
        index = true,
        string = "Support ticket",
        groups = "helpdesk.group_helpdesk_agent"
    )]
    pub ticket_id: Option<RecId>,
}
#[methods(Entry, addon = "helpdesk_timesheet")]
impl TicketEntry {
    #[method(override)]
    async fn _timesheet_source(
        this: &RecordSet<Entry>,
        tx: &mut Transaction,
        model: String,
        id: i64,
        sup: Super,
    ) -> Result<RawVals> {
        if model != "helpdesk.ticket" {
            return sup.call(tx, this.as_records(), (model, id)).await;
        }
        let env = this.env();
        if !tx.has_group(env, "helpdesk.group_helpdesk_agent").await? {
            return Err(Error::access("Ticket time is for support agents."));
        }
        let ticket = env.records("helpdesk.ticket")?.browse([id])?;
        ticket.check_access(tx, Operation::Read).await?;
        let c = tx
            .companies(env)
            .await?
            .first()
            .map(|id| id.get())
            .ok_or_else(|| Error::access("Select a company."))?;
        if ticket.cell(tx, "company_id").await? != Cell::Id(c) {
            return Err(Error::access("Choose a ticket in the current company."));
        }
        let source: RawVals = if let Some(work) = time_target(tx, &ticket).await? {
            let target = (work.model_name().to_owned(), work.int()?);
            sup.call(tx, this.as_records(), target).await?
        } else {
            RawVals::new()
        };
        Ok(source.set_cell("ticket_id", Cell::Id(id)))
    }
    #[method(override)]
    async fn _timesheet_copy_source(
        this: &RecordSet<Entry>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<RawVals> {
        let source: RawVals = sup.call(tx, this.as_records(), ()).await?;
        Ok(source.set_cell("ticket_id", this.as_records().cell(tx, "ticket_id").await?))
    }
}
