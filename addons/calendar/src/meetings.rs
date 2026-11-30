// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::{Event, company, output};
use erp_sdk::{
    Context,
    prelude::*,
    serde_json::{self, Value as Json, json},
};
use std::collections::BTreeSet;

fn text(v: impl AsRef<str>) -> Cell {
    Cell::Str(v.as_ref().into())
}
const DAY: i64 = 86_400_000_000;
fn err(message: &str) -> Error {
    Error::validation(message)
}
fn string<'a>(obj: &'a Json, key: &str, max: usize) -> Result<&'a str> {
    obj.get(key)
        .and_then(Json::as_str)
        .filter(|v| v.len() <= max && !v.contains('\0'))
        .ok_or_else(|| err(&format!("Invalid calendar field {key}.")))
}
fn integer(obj: &Json, key: &str, min: i64, max: i64) -> Result<i64> {
    obj.get(key)
        .and_then(Json::as_i64)
        .filter(|v| (min..=max).contains(v))
        .ok_or_else(|| err(&format!("Invalid calendar field {key}.")))
}
fn flag(obj: &Json, key: &str) -> Result<bool> {
    obj[key]
        .as_bool()
        .ok_or_else(|| err(&format!("Invalid calendar field {key}.")))
}
pub(crate) fn timestamp(raw: &str) -> Result<DateTime> {
    DateTime::parse_odoo(raw)
        .filter(|dt| dt.to_string() == raw && (1900..=2200).contains(&dt.date().ymd().0))
        .ok_or_else(|| err("Enter a valid date and time."))
}
struct Draft<'a> {
    name: &'a str,
    location: &'a str,
    description: &'a str,
    zone: &'a str,
    destination: &'a str,
    frequency: &'a str,
    key: &'a str,
    start: DateTime,
    end: DateTime,
    count: i64,
    private: bool,
    all_day: bool,
    reminder: i64,
    external_invitation: bool,
    restore: bool,
    guests: Vec<&'a str>,
    users: Vec<i64>,
}
impl<'a> Draft<'a> {
    fn parse(obj: &'a Json) -> Result<Self> {
        let start = timestamp(string(obj, "start", 19)?)?;
        let end = timestamp(string(obj, "end", 19)?)?;
        let zone = string(obj, "zone", 100)?;
        let all_day = flag(obj, "all_day")?;
        let (Some(local_start), Some(local_end)) = (start.to_timezone(zone), end.to_timezone(zone))
        else {
            return Err(err("Choose a valid time zone."));
        };
        if end <= start
            || end.micros() - start.micros() > 366 * DAY
            || (all_day && (local_start.time() != (0, 0, 0, 0) || local_end.time() != (0, 0, 0, 0)))
        {
            return Err(err("Check the start and end of the meeting."));
        }
        let frequency = string(obj, "frequency", 12)?;
        let count = integer(obj, "count", 1, 366)?;
        if !matches!(
            frequency,
            "once" | "daily" | "weekly" | "monthly" | "yearly"
        ) || (frequency == "once" && count != 1)
        {
            return Err(err("Choose a valid recurrence and occurrence count."));
        }
        let destination = string(obj, "destination", 10)?;
        if !matches!(destination, "internal" | "google" | "microsoft") {
            return Err(err("Choose a calendar destination."));
        }
        let key = string(obj, "key", 128)?;
        if key.len() < 8
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(err("Invalid meeting identity."));
        }
        let name = string(obj, "name", 240)?.trim();
        if name.is_empty() {
            return Err(err("Enter a meeting subject."));
        }
        let list = obj["attendees"]
            .as_array()
            .filter(|v| v.len() <= 100)
            .ok_or_else(|| err("Choose up to 100 attendees."))?;
        let users = list
            .iter()
            .map(|v| {
                v.as_i64()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| err("Invalid attendee."))
            })
            .collect::<Result<BTreeSet<_>>>()?
            .into_iter()
            .collect();
        let addresses = obj["guests"]
            .as_array()
            .filter(|v| v.len() <= 100)
            .ok_or_else(|| err("Choose up to 100 guests."))?;
        let mut guests = Vec::new();
        for addr in addresses {
            let addr = addr
                .as_str()
                .ok_or_else(|| err("Enter a guest email address."))?
                .trim();
            if addr.len() > 254
                || addr
                    .split_once('@')
                    .is_none_or(|(a, b)| a.is_empty() || b.is_empty() || b.contains('@'))
                || addr
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || ",;<>".contains(c))
            {
                return Err(err("Enter a valid guest email address."));
            }
            if !guests.contains(&addr) {
                guests.push(addr);
            }
        }
        let external_invitation = obj
            .get("external_invitation")
            .map(|_| flag(obj, "external_invitation"))
            .transpose()?
            .unwrap_or(false);
        let restore = obj
            .get("restore")
            .map(|_| flag(obj, "restore"))
            .transpose()?
            .unwrap_or(false);
        if destination == "internal" && (!guests.is_empty() || external_invitation || restore) {
            return Err(err(
                "Choose a connected Google or Microsoft calendar for external invitations.",
            ));
        }
        Ok(Self {
            external_invitation,
            restore,
            name,
            location: string(obj, "location", 500)?,
            description: string(obj, "description", 8192)?,
            zone,
            destination,
            frequency,
            key,
            start,
            end,
            count,
            private: flag(obj, "private")?,
            all_day,
            reminder: integer(obj, "reminder", 0, 10080)?,
            guests,
            users,
        })
    }
    fn values(&self, start: DateTime, end: DateTime) -> RawVals {
        RawVals::new()
            .set_cell("name", text(self.name))
            .set_cell("location", text(self.location))
            .set_cell("description", text(self.description))
            .set_cell("tz", text(self.zone))
            .set_cell("start_at", Cell::DateTime(start))
            .set_cell("end_at", Cell::DateTime(end))
            .set_cell("all_day", Cell::Bool(self.all_day))
            .set_cell("private", Cell::Bool(self.private))
            .set_cell("destination", text(self.destination))
            .set_cell("reminder_minutes", Cell::Int(self.reminder as i32))
            .set_cell("external_invitation", Cell::Bool(self.external_invitation))
            .set_cell("guests", text(self.guests.join(",")))
    }
}
async fn invitations(tx: &mut Transaction, env: &Env, id: i64, users: &[i64]) -> Result<()> {
    let invites = env.records("calendar.invitation")?;
    let existing = invites
        .search(tx, &Domain::field("event_id")?.eq(id))
        .await?;
    let mut pending: BTreeSet<i64> = users.iter().copied().collect();
    for row in existing.iter() {
        let Cell::Id(person) = row.cell(tx, "user_id").await? else {
            return Err(Error::invariant("Invitation has no attendee."));
        };
        if !pending.remove(&person) {
            row.unlink(tx).await?;
        }
    }
    let values = pending
        .into_iter()
        .map(|person| {
            RawVals::new()
                .set_cell("event_id", Cell::Id(id))
                .set_cell("user_id", Cell::Id(person))
                .set_cell("response", text("pending"))
        })
        .collect::<Vec<_>>();
    if !values.is_empty() {
        invites.create(tx, values).await?;
    }
    Ok(())
}
fn admin(env: &Env, company: i64) -> Result<Env> {
    env.with_context_replaced(Context::new())
        .with_company(company)
        .map(|e| e.sudo(true))
}
async fn owned(tx: &mut Transaction, env: &Env, c: i64, id: i64, revision: i64) -> Result<Records> {
    let rows=tx.query("SELECT revision::bigint FROM calendar_event WHERE id=$1 AND owner_id=$2 AND company_id=$3 FOR UPDATE",&[&id,&env.uid(),&c]).await?;
    let db = rows
        .first()
        .ok_or_else(|| Error::access("Only the organizer can change this meeting."))?;
    if db.get::<_, i64>(0) != revision {
        return Err(err("This meeting changed. Reload before saving."));
    }
    admin(env, c)?.records("calendar.event")?.browse([id])
}
#[methods(Event, addon = "calendar")]
impl Event {
    #[method]
    #[rpc(effect=write,model)]
    async fn save_meeting(
        this: &RecordSet<Event>,
        tx: &mut Transaction,
        payload: String,
        event_id: i64,
        revision: i64,
    ) -> Result<Value> {
        if payload.len() > 32768 {
            return Err(err("Meeting details are too long."));
        }
        let company = company(tx, this.env()).await?;
        let uid = this.env().uid();
        let obj: Json =
            serde_json::from_str(&payload).map_err(|_| err("Invalid meeting details."))?;
        let mut draft = Draft::parse(&obj)?;
        if draft.external_invitation {
            // The connected account received this invitation. Only its actual organizer
            // sends invitations to other attendees.
            draft.users.clear();
        } else {
            draft.users.retain(|&n| n != uid);
        }
        if !draft.users.is_empty() {
            let allowed=tx.query("SELECT count(*) FROM res_users u JOIN res_company_users_rel c ON c.user_id=u.id AND c.cid=$1 WHERE u.id=ANY($2::bigint[]) AND u.active AND NOT u.share",&[&company,&draft.users]).await?;
            if allowed[0].get::<_, i64>(0) != draft.users.len() as i64 {
                return Err(err("Choose colleagues in the current company."));
            }
        }
        let privileged = admin(this.env(), company)?;
        if event_id > 0 {
            let meeting = owned(tx, this.env(), company, event_id, revision).await?;
            let cancelled = meeting.cell(tx, "cancelled").await? == Cell::Bool(true);
            if cancelled != draft.restore {
                return Err(err(
                    "A cancelled provider meeting requires an explicit restore at its current revision.",
                ));
            }
            if meeting.cell(tx, "external_invitation").await? == Cell::Bool(true)
                && !draft.external_invitation
            {
                return Err(err(
                    "This invitation is managed by its organizer in the connected calendar.",
                ));
            }
            if meeting.cell(tx, "destination").await? != text(draft.destination) {
                return Err(err("The destination of an existing meeting is fixed."));
            }
            let values = draft
                .values(draft.start, draft.end)
                .set_cell("cancelled", Cell::Bool(false))
                .set_cell(
                    "revision",
                    Cell::Int(
                        i32::try_from(revision + 1)
                            .map_err(|_| err("Meeting revision exceeded its limit."))?,
                    ),
                );
            meeting.write(tx, values).await?;
            invitations(tx, &privileged, event_id, &draft.users).await?;
            return Ok(output(json!({"id":event_id,"revision":revision+1})));
        }
        if event_id != 0 || revision != 0 || draft.restore {
            return Err(err("Invalid new meeting revision."));
        }
        // PostgreSQL applies periods to civil time in the meeting's zone. The first occurrence
        // keeps its exact offset even when the original local time is repeated by a DST transition.
        let rows = tx
            .query(
                include_str!("recurrence.sql"),
                &[
                    &draft.start.to_string(),
                    &draft.end.to_string(),
                    &draft.zone,
                    &draft.frequency,
                    &draft.count,
                ],
            )
            .await?;
        let mut ids = Vec::new();
        let model = privileged.records("calendar.event")?;
        for (index, r) in rows.iter().enumerate() {
            let start = timestamp(r.get(0))?;
            let end = timestamp(r.get(1))?;
            let vals = draft
                .values(start, end)
                .set_cell("company_id", Cell::Id(company))
                .set_cell("owner_id", Cell::Id(uid))
                .set_cell("cancelled", Cell::Bool(false))
                .set_cell("series_key", text(draft.key))
                .set_cell("occurrence", Cell::Int(index as i32))
                .set_cell("frequency", text(draft.frequency))
                .set_cell("revision", Cell::Int(1));
            let id = model.create(tx, vec![vals]).await?.int()?;
            invitations(tx, &privileged, id, &draft.users).await?;
            ids.push(id);
        }
        Ok(output(
            json!({"id":ids[0],"revision":1,"occurrences":ids.len()}),
        ))
    }

    #[method]
    #[rpc(effect=write,model)]
    async fn cancel_meeting(
        this: &RecordSet<Event>,
        tx: &mut Transaction,
        event_id: i64,
        revision: i64,
        following: bool,
    ) -> Result<Value> {
        let c = company(tx, this.env()).await?;
        let event = owned(tx, this.env(), c, event_id, revision).await?;
        let model = event.env().records("calendar.event")?;
        let rows = if following {
            let Cell::Str(key) = event.cell(tx, "series_key").await? else {
                return Err(Error::invariant("Missing meeting identity."));
            };
            let Cell::Int(index) = event.cell(tx, "occurrence").await? else {
                return Err(Error::invariant("Missing occurrence."));
            };
            model
                .search(
                    tx,
                    &(Domain::field("owner_id")?.eq(this.env().uid())
                        & Domain::field("company_id")?.eq(c)
                        & Domain::field("series_key")?.eq(key.to_string())
                        & Domain::field("occurrence")?.ge(index)),
                )
                .await?
        } else {
            event
        };
        rows.lock_for_update(tx, true).await?;
        for row in rows.iter() {
            let Cell::Int(rev) = row.cell(tx, "revision").await? else {
                return Err(Error::invariant("Missing meeting revision."));
            };
            row.write(
                tx,
                RawVals::new()
                    .set_cell("cancelled", Cell::Bool(true))
                    .set_cell("revision", Cell::Int(rev + 1)),
            )
            .await?;
        }
        Ok(output(json!(true)))
    }

    #[method]
    #[rpc(effect=write,model)]
    async fn respond(
        this: &RecordSet<Event>,
        tx: &mut Transaction,
        event_id: i64,
        response: String,
    ) -> Result<Value> {
        let c = company(tx, this.env()).await?;
        if !matches!(response.as_str(), "accepted" | "declined" | "tentative") {
            return Err(err("Choose a valid reply."));
        }
        // Take locks in organizer edit order (event, then invitations) so a
        // concurrent cancellation/removal cannot leave a response for a stale meeting.
        let events = tx.query(
            "SELECT e.id FROM calendar_event e WHERE e.company_id=$1 AND e.id=$2 AND NOT e.cancelled
                AND EXISTS (SELECT FROM calendar_invitation i WHERE i.event_id=e.id AND i.user_id=$3)
              FOR UPDATE", &[&c, &event_id, &this.env().uid()],
        ).await?;
        if events.is_empty() {
            return Err(Error::access("This invitation is unavailable."));
        }
        let admin = admin(this.env(), c)?;
        let invitation = admin
            .records("calendar.invitation")?
            .search(
                tx,
                &(Domain::field("event_id")?.eq(event_id)
                    & Domain::field("user_id")?.eq(this.env().uid())),
            )
            .await?;
        if invitation.is_empty() {
            return Err(Error::access("This invitation is unavailable."));
        }
        if invitation.cell(tx, "response").await? != text(&response) {
            invitation
                .write(tx, RawVals::new().set_cell("response", text(response)))
                .await?;
            let event = admin.records("calendar.event")?.browse([event_id])?;
            let Cell::Int(revision) = event.cell(tx, "revision").await? else {
                return Err(Error::invariant("Missing meeting revision."));
            };
            event
                .write(
                    tx,
                    RawVals::new().set_cell(
                        "revision",
                        Cell::Int(
                            revision
                                .checked_add(1)
                                .ok_or_else(|| err("Meeting revision exceeded its limit."))?,
                        ),
                    ),
                )
                .await?;
        }
        Ok(output(json!(true)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_input_and_local_midnights() {
        let mut v = json!({"start":"2026-11-29 17:00:00","end":"2026-11-30 17:00:00","zone":"Asia/Jakarta","all_day":true,"frequency":"weekly","count":3,"destination":"internal","key":"example-1","name":"Staff meeting","attendees":[3,3],"guests":[],"private":false,"location":"","description":"","reminder":15});
        assert_eq!(Draft::parse(&v).unwrap().users, vec![3]);
        v["guests"] = json!(["visitor@example.org"]);
        assert!(Draft::parse(&v).is_err());
        v["destination"] = json!("google");
        assert!(Draft::parse(&v).is_ok());
        v["end"] = json!("2026-11-30 18:00:00");
        assert!(Draft::parse(&v).is_err());
        v["all_day"] = json!(false);
        v["count"] = json!(367);
        assert!(Draft::parse(&v).is_err());
    }
}
