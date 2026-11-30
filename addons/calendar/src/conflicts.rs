// SPDX-License-Identifier: MIT OR Apache-2.0
//! Calendar connector conflicts are visible only to the person who owns the connection.
use crate::{Event, company, output};
use erp_sdk::{
    prelude::*,
    serde_json::{Value as Json, json},
};

#[model(name="calendar.sync.issue",description="Calendar Synchronization Conflict",rec_name="event_id",
    company_access=parent(edge="event_id"),constraints=[("_meeting","UNIQUE(event_id)","A meeting can have one unresolved conflict.")])]
pub struct Issue {
    #[field(many2one, comodel = "calendar.event", required, ondelete = "cascade")]
    pub event_id: Option<RecId>,
    #[field(char, required)]
    pub fingerprint: Option<Arc<str>>,
    #[field(text, required)]
    pub summary: Option<Arc<str>>,
    #[field(char)]
    pub choice: Option<Arc<str>>,
}

async fn owner(tx: &mut Transaction, this: &Records, id: i64) -> Result<()> {
    let c = company(tx, this.env()).await?;
    let rows=tx.query("SELECT id FROM calendar_event WHERE id=$1 AND company_id=$2 AND owner_id=$3 FOR UPDATE",&[&id,&c,&this.env().uid()]).await?;
    if rows.is_empty() {
        return Err(Error::access("This calendar connection is unavailable."));
    }
    Ok(())
}

#[methods(Event, addon = "calendar")]
impl Event {
    #[method]
    #[rpc(effect=write,model)]
    async fn sync_conflict(
        this: &RecordSet<Event>,
        tx: &mut Transaction,
        event_id: i64,
        fingerprint: String,
        summary: String,
    ) -> Result<Value> {
        owner(tx, this.as_records(), event_id).await?;
        if fingerprint.len() != 64
            || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
            || summary.len() > 2048
        {
            return Err(Error::validation("Invalid calendar conflict details."));
        }
        let issues = this
            .env()
            .without_default_overrides()
            .sudo(true)
            .records("calendar.sync.issue")?;
        let issue = issues
            .search(tx, &Domain::field("event_id")?.eq(event_id))
            .await?;
        let fp = Cell::Str(fingerprint.into());
        if !issue.is_empty() && issue.cell(tx, "fingerprint").await? == fp {
            let choice = match issue.cell(tx, "choice").await? {
                Cell::Str(v) => v.to_string(),
                _ => String::new(),
            };
            return Ok(output(json!(choice)));
        }
        let vals = RawVals::new()
            .set_cell("fingerprint", fp)
            .set_cell("summary", Cell::Str(summary.into()))
            .set_cell("choice", Cell::Null);
        if issue.is_empty() {
            issues
                .create(tx, vec![vals.set_cell("event_id", Cell::Id(event_id))])
                .await?;
        } else {
            issue.write(tx, vals).await?;
        }
        Ok(output(json!("")))
    }
    #[method]
    #[rpc(effect=write,model)]
    async fn conflict_choice(
        this: &RecordSet<Event>,
        tx: &mut Transaction,
        event_id: i64,
        fingerprint: String,
        choice: String,
    ) -> Result<Value> {
        owner(tx, this.as_records(), event_id).await?;
        if !matches!(choice.as_str(), "local" | "remote" | "complete") {
            return Err(Error::validation(
                "Choose the ERP or connected calendar revision.",
            ));
        }
        let m = this.env().sudo(true).records("calendar.sync.issue")?;
        let issue = m
            .search(
                tx,
                &(Domain::field("event_id")?.eq(event_id)
                    & Domain::field("fingerprint")?.eq(fingerprint)),
            )
            .await?;
        if issue.is_empty() {
            if choice == "complete" {
                return Ok(output(json!(true)));
            }
            return Err(Error::validation(
                "The calendar conflict changed. Reload it.",
            ));
        }
        if choice == "complete" {
            issue.unlink(tx).await?;
        } else {
            issue
                .write(
                    tx,
                    RawVals::new().set_cell("choice", Cell::Str(choice.into())),
                )
                .await?;
        }
        Ok(output(json!(true)))
    }
    #[method]
    #[rpc(effect=read,model)]
    async fn sync_issues(this: &RecordSet<Event>, tx: &mut Transaction) -> Result<Value> {
        let c = company(tx, this.env()).await?;
        let rows=tx.query("SELECT jsonb_build_object('id',e.id,'name',e.name,'start',to_char(e.start_at,'YYYY-MM-DD HH24:MI:SS'),'end',to_char(e.end_at,'YYYY-MM-DD HH24:MI:SS'),'summary',i.summary,'fingerprint',i.fingerprint,'choice',i.choice,'destination',e.destination) FROM calendar_sync_issue i JOIN calendar_event e ON e.id=i.event_id WHERE e.company_id=$1 AND e.owner_id=$2 ORDER BY e.start_at LIMIT 100",&[&c,&this.env().uid()]).await?;
        Ok(output(Json::Array(
            rows.into_iter()
                .map(|r| {
                    r.try_get(0)
                        .map_err(|_| Error::invariant("Invalid calendar conflict."))
                })
                .collect::<Result<_>>()?,
        )))
    }
}
