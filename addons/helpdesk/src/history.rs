// SPDX-License-Identifier: MIT OR Apache-2.0
//! Restore dated service cases without restarting routing or the SLA clock.
mod open_clock;
use crate::Ticket;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{self, Value as Json};
use erp_sdk::{Context, Operation, serde::Deserialize};
use open_clock::OpenClock;
use std::collections::BTreeSet;

const RESTORING: &str = "__helpdesk_original_restore";

pub(crate) fn restoring(env: &Env) -> bool {
    env.su() && env.context().get(RESTORING) == Some(Value::Bool(true))
}

struct Original {
    source: String,
    key: String,
    reference: String,
    name: String,
    description: Option<String>,
    company_id: i64,
    team_id: i64,
    stage_id: i64,
    type_id: Option<i64>,
    original_stage: String,
    partner_id: Option<i64>,
    organization_id: Option<i64>,
    user_id: Option<i64>,
    priority: String,
    active: Option<bool>,
    portal_named_only: Option<bool>,
    opened_at: String,
    resolved_at: Option<String>,
    service_clock: Option<OpenClock>,
    first_response_at: Option<String>,
    response_due_at: Option<String>,
    resolution_due_at: Option<String>,
    events: Vec<OriginalEvent>,
}

struct OriginalEvent {
    key: String,
    kind: String,
    at: String,
    actor_id: Option<i64>,
    author_partner_id: Option<i64>,
}

pub(crate) struct OriginalFields(serde_json::Map<String, Json>);

impl OriginalFields {
    pub(crate) fn open(value: Json) -> Result<Self> {
        match value {
            Json::Object(fields) => Ok(Self(fields)),
            _ => Err(Error::validation("Expected an original ticket object.")),
        }
    }
    pub(crate) fn take<T: for<'de> Deserialize<'de>>(&mut self, field: &str) -> Result<T> {
        serde_json::from_value(self.0.remove(field).unwrap_or(Json::Null))
            .map_err(|_| Error::validation(format!("Invalid original ticket field {field}.")))
    }
    pub(crate) fn finish(self) -> Result<()> {
        if let Some(field) = self.0.keys().next() {
            return Err(Error::validation(format!(
                "Unknown original ticket field {field}."
            )));
        }
        Ok(())
    }
}

impl Original {
    fn parse(value: Json) -> Result<Self> {
        let mut f = OriginalFields::open(value)?;
        let events: Option<Vec<Json>> = f.take("events")?;
        let mut observed = Vec::new();
        for event in events.into_iter().flatten() {
            let mut e = OriginalFields::open(event)?;
            observed.push(OriginalEvent {
                key: e.take("key")?,
                kind: e.take("kind")?,
                at: e.take("at")?,
                actor_id: e.take("actor_id")?,
                author_partner_id: e.take("author_partner_id")?,
            });
            e.take::<Option<String>>("previous")?;
            e.take::<Option<String>>("value")?;
            e.finish()?;
        }
        let original = Self {
            source: f.take("source")?,
            key: f.take("key")?,
            reference: f.take("reference")?,
            name: f.take("name")?,
            description: f.take("description")?,
            company_id: f.take("company_id")?,
            team_id: f.take("team_id")?,
            stage_id: f.take("stage_id")?,
            type_id: f.take("type_id")?,
            original_stage: f.take("original_stage")?,
            partner_id: f.take("partner_id")?,
            organization_id: f.take("organization_id")?,
            user_id: f.take("user_id")?,
            priority: f.take("priority")?,
            active: f.take("active")?,
            portal_named_only: f.take("portal_named_only")?,
            opened_at: f.take("opened_at")?,
            resolved_at: f.take("resolved_at")?,
            service_clock: f
                .take::<Option<Json>>("service_clock")?
                .map(OpenClock::parse)
                .transpose()?,
            first_response_at: f.take("first_response_at")?,
            response_due_at: f.take("response_due_at")?,
            resolution_due_at: f.take("resolution_due_at")?,
            events: observed,
        };
        // The immutable envelope retains rich source text. The ticket itself displays plain text.
        f.take::<Option<String>>("original_description_html")?;
        f.finish()?;
        Ok(original)
    }
}

fn timestamp(raw: &str) -> Result<DateTime> {
    DateTime::parse_odoo(raw)
        .filter(|v| v.to_string() == raw)
        .ok_or_else(|| {
            Error::validation("Use an original UTC timestamp in YYYY-MM-DD HH:MM:SS format.")
        })
}

impl Original {
    fn values(&self, evidence: Json, open: bool, observed: DateTime) -> Result<RawVals> {
        if open != self.service_clock.is_some() || open == self.resolved_at.is_some() {
            return Err(Error::validation(
                "A completed case requires a resolution time. An open case requires its original service clock and no final resolution.",
            ));
        }
        if [
            &self.source,
            &self.key,
            &self.reference,
            &self.name,
            &self.original_stage,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
            || !matches!(self.priority.as_str(), "0" | "1" | "2" | "3")
        {
            return Err(Error::validation(
                "Enter the source, original identity, reference, stage, subject and a supported priority.",
            ));
        }
        let opened = timestamp(&self.opened_at)?;
        let resolved = self.resolved_at.as_deref().map(timestamp).transpose()?;
        if resolved.is_some_and(|at| at < opened) {
            return Err(Error::validation(
                "Resolution predates the original opening.",
            ));
        }
        let mut seen = BTreeSet::new();
        for event in &self.events {
            let at = timestamp(&event.at)?;
            if at < opened
                || (open && at > observed)
                || (resolved.is_some_and(|t| at > t)
                    && !matches!(event.kind.as_str(), "team" | "assignee"))
            {
                return Err(Error::validation(
                    "Original events must follow opening. Only a team or assignee observation may follow final resolution.",
                ));
            }
            if event.key.trim().is_empty()
                || event.kind.trim().is_empty()
                || !seen.insert(&event.key)
            {
                return Err(Error::validation(
                    "Each original event needs a unique identity and a kind.",
                ));
            }
        }
        let mut vals = RawVals::new()
            .set_cell("original_source", Cell::Str(self.source.as_str().into()))
            .set_cell("original_key", Cell::Str(self.key.as_str().into()))
            .set_cell("original_history", Cell::Json(Arc::new(evidence)))
            .set_cell("reference", Cell::Str(self.reference.as_str().into()))
            .set_cell("name", Cell::Str(self.name.as_str().into()))
            .set_cell("company_id", Cell::Id(self.company_id))
            .set_cell("team_id", Cell::Id(self.team_id))
            .set_cell("stage_id", Cell::Id(self.stage_id))
            .set_cell(
                "state",
                Cell::Str(
                    self.service_clock
                        .as_ref()
                        .map_or("resolved", |clock| clock.state.as_str())
                        .into(),
                ),
            )
            .set_cell("priority", Cell::Str(self.priority.as_str().into()))
            .set_cell("opened_at", Cell::DateTime(opened));
        if let Some(at) = resolved {
            vals.insert("resolved_at".into(), Cell::DateTime(at));
        }
        if let Some(clock) = &self.service_clock {
            clock.apply(self, &mut vals, observed)?;
        }
        if let Some(active) = self.active {
            vals.insert("active".into(), Cell::Bool(active));
        }
        if let Some(named) = self.portal_named_only {
            vals.insert("portal_named_only".into(), Cell::Bool(named));
        }
        if let Some(s) = &self.description {
            vals.insert("description".into(), Cell::Str(s.as_str().into()));
        }
        for (field, id) in [
            ("partner_id", self.partner_id),
            ("organization_id", self.organization_id),
            ("user_id", self.user_id),
            ("type_id", self.type_id),
        ] {
            if let Some(id) = id {
                vals.insert(field.into(), Cell::Id(id));
            }
        }
        for (field, s) in [
            ("first_response_at", &self.first_response_at),
            ("response_due_at", &self.response_due_at),
            ("resolution_due_at", &self.resolution_due_at),
        ] {
            if let Some(s) = s {
                let at = timestamp(s)?;
                if at < opened || (field == "first_response_at" && resolved.is_some_and(|t| at > t))
                {
                    return Err(Error::validation(
                        "Original response and deadlines must follow the opening; first response must occur before resolution.",
                    ));
                }
                vals.insert(field.into(), Cell::DateTime(at));
            }
        }
        Ok(vals)
    }
}

async fn related(tx: &mut Transaction, env: &Env, model: &str, id: i64) -> Result<Records> {
    if id <= 0 {
        return Err(Error::validation(
            "An original record points to an invalid related ID.",
        ));
    }
    let record = env.records(model)?.browse([id])?;
    record.check_access(tx, Operation::Read).await?;
    if record.exists(tx).await?.is_empty() {
        return Err(Error::validation(
            "An original ticket relation does not exist.",
        ));
    }
    Ok(record)
}

#[methods(Ticket, addon = "helpdesk")]
impl Ticket {
    /// Keep the received header and dated observations together. A repeated identical envelope
    /// returns the same record. A conflicting original must be reconciled at its source.
    #[method]
    #[rpc(effect=write,model)]
    async fn restore_closed_history(
        this: &RecordSet<Ticket>,
        tx: &mut Transaction,
        original: String,
    ) -> Result<i64> {
        restore(this, tx, original, false).await
    }

    /// Adopt the explicitly mapped live stage and current SLA cycle of a case still in service.
    #[method]
    #[rpc(effect=write,model)]
    async fn restore_open_history(
        this: &RecordSet<Ticket>,
        tx: &mut Transaction,
        original: String,
    ) -> Result<i64> {
        restore(this, tx, original, true).await
    }
}

async fn restore(
    this: &RecordSet<Ticket>,
    tx: &mut Transaction,
    original: String,
    open: bool,
) -> Result<i64> {
    let env = this.env();
    if !tx.has_group(env, "helpdesk.group_helpdesk_manager").await? {
        return Err(Error::access(
            "Only a Helpdesk manager may restore original ticket history.",
        ));
    }
    this.as_records()
        .check_access(tx, Operation::Create)
        .await?;
    let evidence: Json = serde_json::from_str(&original)
        .map_err(|_| Error::validation("Invalid original ticket JSON."))?;
    let data = Original::parse(evidence.clone())?;
    let vals = data.values(
        evidence.clone(),
        open,
        tx.now().unwrap_or_else(DateTime::now),
    )?;
    if !tx
        .companies(env)
        .await?
        .iter()
        .any(|c| c.get() == data.company_id)
    {
        return Err(Error::access("Select the original ticket company."));
    }
    let scope = env.with_company(data.company_id)?;
    let ticket = scope.records("helpdesk.ticket")?;
    let key = Domain::field("company_id")?.eq(data.company_id)
        & Domain::field("original_source")?.eq(data.source.as_str())
        & Domain::field("original_key")?.eq(data.key.as_str());
    let found = ticket
        .search_with(tx, &key, &SearchOptions::new().active_test(false).limit(1))
        .await?;
    if !found.is_empty() {
        if matches!(found.cell(tx,"original_history").await?,Cell::Json(ref previous) if previous.as_ref()==&evidence)
        {
            return found.ensure_one()?.int();
        }
        return Err(Error::validation(
            "This original ticket identity has different evidence.",
        ));
    }
    let team = related(tx, &scope, "helpdesk.team", data.team_id).await?;
    if team.cell(tx, "company_id").await? != Cell::Id(data.company_id) {
        return Err(Error::validation(
            "The support team belongs to a different company.",
        ));
    }
    let stage = related(tx, &scope, "helpdesk.stage", data.stage_id).await?;
    let state = data
        .service_clock
        .as_ref()
        .map_or("resolved", |s| s.state.as_str());
    if stage.cell(tx, "state").await? != Cell::Str(state.into()) {
        return Err(Error::validation(
            "Map the source stage to a Helpdesk stage with its original service status.",
        ));
    }
    if let Some(clock) = &data.service_clock {
        let sla_team = related(tx, &scope, "helpdesk.team", clock.sla_team_id).await?;
        if team.cell(tx, "active").await? != Cell::Bool(true)
            || sla_team.cell(tx, "company_id").await? != Cell::Id(data.company_id)
        {
            return Err(Error::validation(
                "Choose an active routing team and a service calendar team in the ticket company.",
            ));
        }
        if clock.state == "waiting"
            && (sla_team.cell(tx, "pause_waiting").await? == Cell::Bool(true))
                != clock.paused_at.is_some()
        {
            return Err(Error::validation(
                "Map a waiting case to a service calendar with the same pause behavior as its original clock.",
            ));
        }
        if let Some(owner) = data.user_id
            && !crate::policy::eligible(tx, &team).await?.contains(&owner)
        {
            return Err(Error::validation(
                "Map the open assignment to an eligible agent.",
            ));
        }
    }
    if let Some(id) = data.type_id {
        related(tx, &scope, "helpdesk.type", id).await?;
    }
    if let Some(id) = data.partner_id {
        let reporter = related(tx, &scope, "res.partner", id).await?;
        let organization = reporter.cell(tx, "commercial_partner_id").await?;
        let expected = data.organization_id.map_or(Cell::Null, Cell::Id);
        if expected != organization {
            return Err(Error::validation(
                "The original reporter and organization do not match.",
            ));
        }
        if let Some(id) = data.organization_id {
            related(tx, &scope, "res.partner", id).await?;
        }
    } else if data.organization_id.is_some() {
        return Err(Error::validation(
            "An original organization needs a verified reporter.",
        ));
    }
    let actors: BTreeSet<_> = data
        .events
        .iter()
        .filter_map(|e| e.actor_id)
        .chain(data.user_id)
        .collect();
    if !actors.is_empty() {
        // Agents can reference people who served their own company without browsing the
        // private login directory. An inactive account can still be the historical actor.
        let ids: Vec<i64> = actors.into_iter().collect();
        let rows = tx.query(
                "SELECT count(*) FROM res_company_users_rel WHERE cid=$1 AND user_id=ANY($2::bigint[])",
                &[&data.company_id, &ids],
            ).await?;
        let members: i64 = rows[0]
            .try_get(0)
            .map_err(|_| Error::invariant("Invalid historical actor count."))?;
        if usize::try_from(members).ok() != Some(ids.len()) {
            return Err(Error::validation(
                "An original actor is not linked to the ticket company.",
            ));
        }
    }
    let authors: BTreeSet<_> = data
        .events
        .iter()
        .filter_map(|event| event.author_partner_id)
        .collect();
    if !authors.is_empty() {
        let partners = scope
            .records("res.partner")?
            .browse(authors.iter().copied())?;
        partners.check_access(tx, Operation::Read).await?;
        if partners.exists(tx).await?.len() != authors.len() {
            return Err(Error::validation(
                "An original event author has not been mapped.",
            ));
        }
    }
    let trusted = scope
        .with_context_replaced(Context::new())
        .sudo(true)
        .with_company(data.company_id)?
        .with_context([
            (RESTORING, Value::Bool(true)),
            ("tracking_disable", Value::Bool(true)),
        ]);
    let restored = trusted
        .records("helpdesk.ticket")?
        .create(tx, vec![vals])
        .await?;
    restored.ensure_one()?.int()
}
