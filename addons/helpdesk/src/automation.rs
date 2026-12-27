// SPDX-License-Identifier: MIT OR Apache-2.0
//! Follow up on assignment and resolve unanswered requests for teams that opt in.
use crate::models::Ticket;
use erp_sdk::{
    jobs::{HandlerRef, JobKindDecl, JobKindRequirement, Schedule, StepArgs, StepOutcome},
    prelude::*,
    script::{XmlId, env_ref},
};
use std::time::Duration;

const WORKER: &str = "helpdesk.user_waiting";
const KIND: &str = "helpdesk.resolve_waiting";
const BATCH: i64 = 100;

erp_sdk::jobs::register_job_kind!(
    RESOLVE_WAITING,
    JobKindDecl::new(
        "helpdesk",
        KIND,
        HandlerRef::Step {
            model: "helpdesk.ticket",
            method: "_resolve_waiting"
        }
    )
    .schedule(Schedule::every(Duration::from_secs(3600), WORKER))
);

/// Keep the registration in binaries that run the job queue.
pub fn job_kinds() -> &'static [JobKindRequirement] {
    std::hint::black_box(&RESOLVE_WAITING);
    const REQUIRED: [JobKindRequirement; 1] = [JobKindRequirement::new(KIND, "erp-addon-helpdesk")];
    &REQUIRED
}

async fn configured(tx: &mut Transaction, env: &Env, xmlid: &str, model: &str) -> Result<i64> {
    let key = XmlId::parse(xmlid).map_err(|e| Error::invariant(e.to_string()))?;
    env_ref(tx, env, &key, true)
        .await?
        .filter(|row| row.model_name() == model)
        .ok_or_else(|| Error::invariant(format!("Missing Helpdesk configuration: {xmlid}.")))?
        .int()
}

/// The caller has locked the ticket and validated its final assignee. Archive only the
/// automated assignment activity. An agent's own reminders are independent.
pub(crate) async fn assignment(tx: &mut Transaction, ticket: &Records) -> Result<()> {
    let company = ticket.related(tx, "company_id").await?.int()?;
    let mut context = erp_sdk::Context::new();
    context.set("allowed_company_ids", Value::list([Value::Int(company)]));
    let env = ticket.env().sudo(true).with_context_replaced(context);
    let kind = configured(
        tx,
        &env,
        "helpdesk.activity_assignment",
        "mail.activity.type",
    )
    .await?;
    let activities = env.records("mail.activity")?;
    let existing = activities
        .search(
            tx,
            &(Domain::field("res_model")?.eq("helpdesk.ticket")
                & Domain::field("res_id")?.eq(ticket.int()?)
                & Domain::field("activity_type_id")?.eq(kind)
                & Domain::field("automated")?.eq(true)
                & Domain::field("active")?.eq(true)),
        )
        .await?;
    if !existing.is_empty() {
        existing
            .write(tx, RawVals::new().set_cell("active", Cell::Bool(false)))
            .await?;
    }
    if let Cell::Id(uid) = ticket.cell(tx, "user_id").await?
        && ticket.cell(tx, "state").await? != Cell::Str("resolved".into())
    {
        let vals = RawVals::new()
            .set_cell("res_model", Cell::Str("helpdesk.ticket".into()))
            .set_cell("res_id", Cell::Id(ticket.int()?))
            .set_cell("user_id", Cell::Id(uid))
            .set_cell("activity_type_id", Cell::Id(kind))
            .set_cell("automated", Cell::Bool(true))
            .set_cell("date_deadline", Cell::Date(env.context_today()?));
        activities.create(tx, vec![vals]).await?;
    }
    Ok(())
}

#[methods(Ticket, addon = "helpdesk")]
impl Ticket {
    /// Only the scheduled worker selects tickets. It accepts no caller-provided IDs.
    /// Customer replies and the ordinary resolution action take the same ticket lock.
    #[method]
    async fn _resolve_waiting(
        this: &RecordSet<Ticket>,
        tx: &mut Transaction,
        _args: StepArgs,
    ) -> Result<StepOutcome> {
        if configured(tx, this.env(), WORKER, "res.users").await? != this.env().uid() {
            return Err(Error::access(
                "Only the Helpdesk scheduler can run this operation.",
            ));
        }
        tx.flush().await?;
        let rows = tx.query(
            "SELECT t.id::bigint, t.company_id::bigint FROM helpdesk_ticket t
             JOIN helpdesk_team team ON team.id=t.team_id AND team.company_id=t.company_id
             JOIN res_company c ON c.id=t.company_id
             WHERE t.active AND team.active AND c.active AND t.state='waiting'
               AND t.customer_replied IS NOT TRUE AND team.waiting_days BETWEEN 1 AND 365
               AND t.waiting_since <= (CURRENT_TIMESTAMP AT TIME ZONE 'UTC') - team.waiting_days * interval '1 day'
             ORDER BY t.waiting_since, t.id LIMIT $1 FOR NO KEY UPDATE OF t SKIP LOCKED",
            &[&BATCH],
        ).await?;
        let processed = rows.len() as u64;
        let invalid = || Error::invariant("Invalid waiting ticket.");
        for row in rows {
            let id: i64 = row.try_get(0).map_err(|_| invalid())?;
            let company: i64 = row.try_get(1).map_err(|_| invalid())?;
            let mut context = erp_sdk::Context::new();
            context.set("allowed_company_ids", Value::list([Value::Int(company)]));
            this.env()
                .sudo(true)
                .with_context_replaced(context)
                .records("helpdesk.ticket")?
                .browse([id])?
                .call::<_, ()>(tx, "action_resolve", ())
                .await?;
        }
        let progress = erp_sdk::serde_json::json!({"resolved": processed});
        Ok(if processed == BATCH as u64 {
            StepOutcome::more(progress, processed, None)
        } else {
            StepOutcome::done(progress, processed)
        })
    }
}
