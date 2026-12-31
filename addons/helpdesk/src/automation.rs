// SPDX-License-Identifier: MIT OR Apache-2.0
//! Follow up on assignment and resolve unanswered requests for teams that opt in.
use crate::models::Ticket;
use erp_addon_mail::ScheduleRequest;
use erp_sdk::{
    jobs::{HandlerRef, JobKindDecl, JobKindRequirement, Schedule, StepArgs, StepOutcome},
    prelude::*,
    script::{XmlId, env_ref},
};
use std::time::Duration;

const WORKER: &str = "helpdesk.user_waiting";
const KIND: &str = "helpdesk.resolve_waiting";
const BATCH: i64 = 100;
const ASSIGNMENT: &str = "helpdesk.activity_assignment";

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

// Match mail.activity's local-day calculation, including its UTC fallback for an unset zone.
fn assignment_date(zone: &Cell, at: DateTime) -> Result<Date> {
    let tz = match zone {
        Cell::Str(zone) if !zone.is_empty() => zone.as_ref(),
        _ => "UTC",
    };
    Date::context_today_at(tz, at)
}

/// The caller has locked the ticket and validated its final assignee. Only the
/// automated assignment follows the owner. An agent's own reminders are independent.
pub(crate) async fn assignment(tx: &mut Transaction, ticket: &Records) -> Result<()> {
    let company = ticket.related(tx, "company_id").await?.int()?;
    let mut context = erp_sdk::Context::new();
    context.set("allowed_company_ids", Value::list([Value::Int(company)]));
    let env = ticket.env().sudo(true).with_context_replaced(context);
    let ticket = ticket.with_env(env);
    let kinds = vec![ASSIGNMENT.to_owned()];
    if ticket.cell(tx, "state").await? == Cell::Str("resolved".into()) {
        ticket
            .call::<_, bool>(
                tx,
                "activity_feedback",
                (kinds, None::<i64>, None::<String>, Vec::<i64>::new(), true),
            )
            .await?;
        return Ok(());
    }
    // A transfer cancels the old reminder. Marking it done would credit the former owner.
    ticket
        .call::<_, bool>(tx, "activity_unlink", (kinds, None::<i64>, true))
        .await?;
    if let Cell::Id(uid) = ticket.cell(tx, "user_id").await? {
        let owner = ticket.env().records("res.users")?.browse([uid])?;
        let zone = owner.cell(tx, "tz").await?;
        let mut follow_up = ScheduleRequest::new();
        follow_up.activity_type_id =
            Some(configured(tx, ticket.env(), ASSIGNMENT, "mail.activity.type").await?);
        follow_up.user_id = Some(uid);
        follow_up.date_deadline = Some(assignment_date(
            &zone,
            tx.now().unwrap_or_else(DateTime::now),
        )?);
        ticket
            .call::<_, Option<Records>>(tx, "activity_schedule", (follow_up,))
            .await?
            .ok_or_else(|| Error::invariant("The ticket assignment could not be scheduled."))?;
    }
    Ok(())
}

/// Tell the new agent of `ticket` about it, after the caller's authorized change. This keeps the
/// caller's context, which says when an assignment is silent.
pub(crate) async fn tell_agent(tx: &mut Transaction, ticket: &Records) -> Result<()> {
    // a customer opens tickets that they cannot read as records, and a transfer can end access
    let ticket = ticket.sudo(true);
    if let Cell::Id(agent) = ticket.cell(tx, "user_id").await? {
        ticket
            .call::<_, ()>(tx, "_notify_assigned", (agent,))
            .await?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_today_follows_the_assignee_across_midnight() -> Result<()> {
        let at = DateTime::parse_odoo("2026-12-26 18:00:00")
            .ok_or_else(|| Error::invariant("Invalid test date."))?;
        assert_eq!(
            assignment_date(&Cell::Str("Asia/Jakarta".into()), at)?.to_string(),
            "2026-12-27"
        );
        assert_eq!(assignment_date(&Cell::Null, at)?.to_string(), "2026-12-26");
        Ok(())
    }
}
