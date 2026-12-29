// SPDX-License-Identifier: MIT OR Apache-2.0
//! `project.update`: periodic status reports (On Track, At Risk, Off Track, On Hold, Done)
//! with progress percentage and summary notes that feed the parent project's health badge.

use erp_sdk::prelude::*;
use erp_sdk::{SearchOptions, ValueMap};

use crate::MailThread;

/// A periodic status update on a project.
#[model(
    name = "project.update",
    description = "Project Update",
    inherit = [MailThread],
    order = "date desc, id desc",
    company_access = direct(field = "company_id", branch = "exact", empty = "allow")
)]
pub struct ProjectUpdate {
    /// Short headline for the update.
    #[field(char, required = true, index = true, string = "Title")]
    pub name: Option<Arc<str>>,
    /// The project being reported on.
    #[field(
        many2one,
        comodel = "project.project",
        required = true,
        ondelete = "cascade",
        index = true,
        string = "Project"
    )]
    pub project_id: Option<RecId>,
    /// Health indicator.
    #[field(
        selection,
        selection = [
            ("on_track", "On Track"),
            ("at_risk", "At Risk"),
            ("off_track", "Off Track"),
            ("on_hold", "On Hold"),
            ("done", "Done")
        ],
        default = "on_track",
        required = true,
        index = true,
        tracking = true,
        string = "Status"
    )]
    pub status: Option<Arc<str>>,
    /// Completion progress percentage (0 to 100).
    #[field(integer, default = 0, string = "Progress (%)")]
    pub progress: i32,
    /// Author of the update.
    #[field(
        many2one,
        comodel = "res.users",
        ondelete = "set null",
        index = true,
        string = "Author"
    )]
    pub user_id: Option<RecId>,
    /// Date of the status update.
    #[field(date, required = true, index = true, string = "Date")]
    pub date: Option<Date>,
    /// Rich summary of accomplishments, blockers, and next steps.
    #[field(html, string = "Summary")]
    pub description: Option<Arc<str>>,
    /// Mirrors `project_id.company_id`.
    #[field(
        many2one,
        comodel = "res.company",
        // the project decides the company: its picker offers those of every active company
        depends = ["project_id.company_id"],
        index = true,
        readonly = true,
        string = "Company"
    )]
    pub company_id: Option<RecId>,
}

fn as_id(cell: &Cell, field: &str) -> Result<Option<i64>> {
    match cell {
        Cell::Id(id) => Ok(Some(*id)),
        Cell::Null | Cell::Bool(false) => Ok(None),
        other => Err(Error::validation(format!(
            "{field} must be a record id or empty, not {other:?}."
        ))
        .with_fields([field])),
    }
}

fn check_progress(vals: &RawVals) -> Result<()> {
    let Some(cell) = vals.get("progress") else {
        return Ok(());
    };
    let value = match cell {
        Cell::Int(v) => *v,
        Cell::Null => return Ok(()),
        other => {
            return Err(Error::validation(format!(
                "Progress (%) must be an integer between 0 and 100, not {other:?}."
            ))
            .with_fields(["progress"]));
        }
    };
    if !(0..=100).contains(&value) {
        return Err(
            Error::validation("Progress (%) must be between 0 and 100.").with_fields(["progress"])
        );
    }
    Ok(())
}

async fn project_company_cell(env: &Env, tx: &mut Transaction, project_id: i64) -> Result<Cell> {
    let project = env
        .sudo(true)
        .records("project.project")?
        .browse([project_id])?;
    match project.cell(tx, "company_id").await? {
        Cell::Id(id) => Ok(Cell::Id(id)),
        Cell::Null | Cell::Bool(false) => Ok(Cell::Null),
        other => Err(Error::internal(format!(
            "project.project.company_id returned unexpected cell {other:?}"
        ))),
    }
}

/// Sync each affected project's `last_update_status` and `last_update_progress` from its latest update.
async fn sync_project_health(env: &Env, tx: &mut Transaction, project_ids: &[i64]) -> Result<()> {
    for &pid in project_ids {
        let latest = env
            .sudo(true)
            .records("project.update")?
            .search_with(
                tx,
                &Domain::field("project_id")?.eq(pid),
                &SearchOptions::new().order("date desc, id desc").limit(1),
            )
            .await?;
        let vals = if let Some(rec) = latest.iter().next() {
            let status = rec.cell(tx, "status").await?;
            let progress = rec.cell(tx, "progress").await?;
            RawVals::new()
                .set_cell("last_update_status", status)
                .set_cell("last_update_progress", progress)
        } else {
            RawVals::new()
                .set_cell("last_update_status", Cell::Str("to_define".into()))
                .set_cell("last_update_progress", Cell::Int(0))
        };
        env.sudo(true)
            .records("project.project")?
            .browse([pid])?
            .write(tx, vals)
            .await?;
    }
    Ok(())
}

#[methods(ProjectUpdate, addon = "project")]
impl ProjectUpdate {
    #[method(override)]
    async fn default_get(
        this: &RecordSet<ProjectUpdate>,
        tx: &mut Transaction,
        fields: Vec<String>,
        sup: Super,
    ) -> Result<ValueMap> {
        let mut vals: ValueMap = sup.call(tx, this.as_records(), (fields.clone(),)).await?;
        let env = this.env();
        if fields.iter().any(|f| f == "date") && !vals.contains_key("date") {
            let today = Date::context_today_at(env.tz(), DateTime::now())
                .map_err(|e| Error::internal(e.message().to_owned()))?;
            vals.insert("date".into(), Value::Date(today));
        }
        if fields.iter().any(|f| f == "user_id") && !vals.contains_key("user_id") {
            vals.insert("user_id".into(), Value::Int(env.uid()));
        }
        Ok(vals)
    }

    #[method(override)]
    async fn create(
        this: &RecordSet<ProjectUpdate>,
        tx: &mut Transaction,
        mut vals_list: Vec<RawVals>,
        sup: Super,
    ) -> Result<Records> {
        let env = this.env();
        let today = Date::context_today_at(env.tz(), DateTime::now())
            .map_err(|e| Error::internal(e.message().to_owned()))?;
        let uid = env.uid();
        let mut affected = Vec::new();
        for vals in &mut vals_list {
            check_progress(vals)?;
            if !vals.contains("date") {
                vals.insert("date".into(), Cell::Date(today));
            }
            if !vals.contains("user_id") {
                vals.insert("user_id".into(), Cell::Id(uid));
            }
            if let Some(pid) = vals
                .get("project_id")
                .and_then(|c| as_id(c, "project_id").ok().flatten())
            {
                let company = project_company_cell(env, tx, pid).await?;
                vals.insert("company_id".into(), company);
                if !affected.contains(&pid) {
                    affected.push(pid);
                }
            }
        }
        let created: Records = sup.call(tx, this.as_records(), (vals_list,)).await?;
        sync_project_health(env, tx, &affected).await?;
        Ok(created)
    }

    #[method(override)]
    async fn write(
        this: &RecordSet<ProjectUpdate>,
        tx: &mut Transaction,
        mut vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        check_progress(&vals)?;
        let env = this.env();
        let mut affected = Vec::new();
        for rec in this.as_records().iter() {
            if let Some(pid) = as_id(&rec.cell(tx, "project_id").await?, "project_id")?
                && !affected.contains(&pid)
            {
                affected.push(pid);
            }
        }
        if let Some(cell) = vals.get("project_id")
            && let Some(pid) = as_id(cell, "project_id")?
        {
            let company = project_company_cell(env, tx, pid).await?;
            vals.insert("company_id".into(), company);
            if !affected.contains(&pid) {
                affected.push(pid);
            }
        }
        sup.call(tx, this.as_records(), (vals,)).await?;
        sync_project_health(env, tx, &affected).await?;
        Ok(())
    }

    #[method(override)]
    async fn unlink(
        this: &RecordSet<ProjectUpdate>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<()> {
        let env = this.env();
        let mut affected = Vec::new();
        for rec in this.as_records().iter() {
            if let Some(pid) = as_id(&rec.cell(tx, "project_id").await?, "project_id")?
                && !affected.contains(&pid)
            {
                affected.push(pid);
            }
        }
        sup.call(tx, this.as_records(), ()).await?;
        sync_project_health(env, tx, &affected).await?;
        Ok(())
    }
}
