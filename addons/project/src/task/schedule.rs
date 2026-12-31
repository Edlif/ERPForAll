// SPDX-License-Identifier: MIT OR Apache-2.0
//! A task can carry one timed assignment. Only published windows reserve a slot.
use super::*;
use erp_addon_mail::{Body, PostRequest, Posted};

/// A batch can move only some of its tasks to a new time. Do not release
/// unchanged slots, including when a form resubmits the original values.
pub(super) async fn changed_windows(
    tx: &mut Transaction,
    tasks: &Records,
    vals: &RawVals,
) -> Result<BTreeSet<i64>> {
    if vals.get("state").is_some_and(is_closed)
        || matches!(vals.get("active"), Some(Cell::Bool(false)))
    {
        return Ok(tasks.ids().into_iter().collect());
    }
    let mut changed = BTreeSet::new();
    for field in [
        "scheduled_start",
        "scheduled_end",
        "project_id",
        "company_id",
    ] {
        if let Some(value) = vals.get(field) {
            for (id, old) in tasks.ids().into_iter().zip(tasks.cells(tx, field).await?) {
                if old != *value {
                    changed.insert(id);
                }
            }
        }
    }
    Ok(changed)
}

/// Called after an authorized write. The caller may have lost access by moving
/// or reassigning the task. Only the server-owned publication flag is reset.
pub(super) async fn invalidate(
    tx: &mut Transaction,
    tasks: &Records,
    changed: BTreeSet<i64>,
) -> Result<()> {
    if changed.is_empty() {
        return Ok(());
    }
    let changed = tasks.sudo(true).browse(changed)?;
    let flags = changed.cells(tx, "schedule_published").await?;
    let published = changed.browse(
        changed
            .ids()
            .into_iter()
            .zip(flags)
            .filter_map(|(id, flag)| (flag == Cell::Bool(true)).then_some(id)),
    )?;
    if !published.is_empty() {
        published
            .write_base(
                tx,
                RawVals::new().set_cell("schedule_published", Cell::Bool(false)),
            )
            .await?;
    }
    Ok(())
}

pub(super) async fn window(
    tx: &mut Transaction,
    task: &Records,
) -> Result<Option<(DateTime, DateTime)>> {
    match (
        task.cell(tx, "scheduled_start").await?,
        task.cell(tx, "scheduled_end").await?,
    ) {
        (Cell::Null | Cell::Bool(false), Cell::Null | Cell::Bool(false)) => Ok(None),
        (Cell::DateTime(start), Cell::DateTime(end)) if start < end => Ok(Some((start, end))),
        _ => Err(Error::validation(
            "Set both scheduled times, with the end after the start, or clear both.",
        )
        .with_fields(["scheduled_start", "scheduled_end"])),
    }
}

pub(super) async fn publish(tx: &mut Transaction, tasks: &Records) -> Result<()> {
    let env = tasks.env();
    if !tx.has_group(env, "project.group_project_manager").await? {
        return Err(Error::access(
            "Only project managers can publish schedules.",
        ));
    }
    tasks.check_access(tx, Operation::Read).await?;
    tasks.check_access(tx, Operation::Write).await?;
    tx.savepoint(async |tx| {
        tx.flush().await?;
        let mut windows = BTreeMap::new();
        let mut projects = BTreeSet::new();
        for task in tasks.iter() {
            if task.cell(tx, "schedule_published").await? == Cell::Bool(true) {
                continue;
            }
            let Some(project) = field_id(tx, &task, "project_id").await? else {
                return Err(Error::validation(
                    "Choose a project before publishing a schedule.",
                ));
            };
            if task.cell(tx, "active").await? != Cell::Bool(true)
                || is_closed(&task.cell(tx, "state").await?)
            {
                return Err(Error::validation(
                    "Only open, active tasks can be scheduled.",
                ));
            }
            let times = window(tx, &task)
                .await?
                .ok_or_else(|| Error::validation("Set the scheduled start and end first."))?;
            windows.insert(task.int()?, times);
            projects.insert(project);
        }
        if windows.is_empty() {
            return Ok(());
        }
        let ids: Vec<_> = windows.keys().copied().collect();
        let projects: Vec<_> = projects.into_iter().collect();
        env.records("project.project")?
            .browse(projects.iter().copied())?
            .check_access(tx, Operation::Read)
            .await?;
        // Fence edits to the same task and competing publications on different tasks
        // in its project. A stale snapshot must retry before any message is committed.
        publish_row_versions(tx, TASK_FENCE, &ids, "task").await?;
        fence(tx, &projects).await?;
        let mut recipients = recipients(tx, &ids).await?;
        if recipients.len() != ids.len() {
            return Err(Error::validation(
                "Assign the task before publishing its schedule.",
            ));
        }
        tasks
            .browse(ids)?
            .write_base(
                tx,
                RawVals::new().set_cell("schedule_published", Cell::Bool(true)),
            )
            .await?;
        for (id, (start, end)) in windows {
            let mut request =
                PostRequest::new(Body::Text(format!("Scheduled from {start} to {end} UTC.")));
            request.subject = Some("Schedule published".to_owned());
            request.partner_ids = recipients
                .remove(&id)
                .ok_or_else(|| Error::invariant("Missing schedule recipients."))?;
            tasks
                .browse([id])?
                .call::<_, Posted>(tx, "message_post", (request,))
                .await?;
        }
        Ok(())
    })
    .await
}

/// Check the whole selection, including collisions between two as-yet unpublished
/// tasks. Only a yes/no answer about other assignments crosses the task boundary.
async fn recipients(tx: &mut Transaction, ids: &[i64]) -> Result<BTreeMap<i64, Vec<i64>>> {
    let rows = tx
        .query(
            "SELECT t.id::bigint, p.id::bigint, EXISTS (
            SELECT 1 FROM project_task_user_rel b JOIN project_task other ON other.id=b.task_id
            WHERE b.user_id=a.user_id AND other.project_id=t.project_id AND other.id<>t.id
              AND other.active AND (other.schedule_published OR other.id=ANY($1::bigint[]))
              AND other.scheduled_start<t.scheduled_end AND other.scheduled_end>t.scheduled_start
         )
         FROM project_task t JOIN project_task_user_rel a ON a.task_id=t.id
         LEFT JOIN res_users u ON u.id=a.user_id AND u.active AND NOT u.share
         LEFT JOIN res_partner p ON p.id=u.partner_id AND p.active AND (
            t.company_id IS NULL OR EXISTS (SELECT 1 FROM res_company_users_rel c
                WHERE c.user_id=u.id AND c.cid=t.company_id))
         WHERE t.id=ANY($1::bigint[]) ORDER BY t.id, a.user_id",
            &[&ids],
        )
        .await?;
    let invalid = |error| Error::db(format!("Scheduled assignees: {error}"));
    let mut result = BTreeMap::<i64, Vec<i64>>::new();
    for row in rows {
        let task: i64 = row.try_get(0).map_err(invalid)?;
        let partner: Option<i64> = row.try_get(1).map_err(invalid)?;
        let partner = partner.ok_or_else(|| {
            Error::validation("Assign only active internal users of the task's company.")
        })?;
        if row.try_get::<_, bool>(2).map_err(invalid)? {
            return Err(Error::validation(
                "An assignee has overlapping scheduled work in this project.",
            ));
        }
        result.entry(task).or_default().push(partner);
    }
    Ok(result)
}
