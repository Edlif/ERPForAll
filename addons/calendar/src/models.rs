// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;

#[model(name="calendar.event",description="Calendar Meeting", order="start_at,id",
    company_access=direct(field="company_id",branch="exact",empty="deny"),
    indexes=[("_company_period","(company_id, start_at, end_at)"),("_owner_destination","(owner_id, destination, id)")],
    constraints=[("_interval","CHECK(end_at > start_at)","The meeting must end after it starts."),
                 ("_occurrence","UNIQUE(company_id,owner_id,series_key,occurrence)","This meeting already exists.")])]
pub struct Event {
    #[field(char, required, string = "Subject")]
    pub name: Option<Arc<str>>,
    #[field(many2one, comodel = "res.company", required, ondelete = "cascade")]
    pub company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.users",
        required,
        ondelete = "restrict",
        string = "Organizer"
    )]
    pub owner_id: Option<RecId>,
    #[field(datetime, required)]
    pub start_at: Option<DateTime>,
    #[field(datetime, required)]
    pub end_at: Option<DateTime>,
    #[field(char, required, string = "Time zone")]
    pub tz: Option<Arc<str>>,
    #[field(boolean)]
    pub all_day: bool,
    #[field(boolean, string = "Private meeting")]
    pub private: bool,
    #[field(
        boolean,
        default = false,
        required,
        string = "Invitation from connected calendar"
    )]
    pub external_invitation: bool,
    #[field(boolean, default = false, required)]
    pub cancelled: bool,
    #[field(char)]
    pub location: Option<Arc<str>>,
    #[field(text)]
    pub description: Option<Arc<str>>,
    #[field(char, required)]
    pub series_key: Option<Arc<str>>,
    #[field(integer)]
    pub occurrence: i32,
    #[field(char, required)]
    pub frequency: Option<Arc<str>>,
    #[field(char, required)]
    pub destination: Option<Arc<str>>,
    #[field(integer, default = 1)]
    pub revision: i32,
    #[field(integer, string = "Reminder (minutes before)")]
    pub reminder_minutes: i32,
    #[field(text, string = "External invitees")]
    pub guests: Option<Arc<str>>,
}

#[model(name="calendar.invitation",description="Meeting Invitation",rec_name="event_id",
    company_access=parent(edge="event_id"),constraints=[("_one","UNIQUE(event_id,user_id)","This person already has an invitation.")])]
pub struct Invitation {
    #[field(many2one, comodel = "calendar.event", required, ondelete = "cascade")]
    pub event_id: Option<RecId>,
    #[field(many2one, comodel = "res.users", required, ondelete = "cascade")]
    pub user_id: Option<RecId>,
    #[field(char, required)]
    pub response: Option<Arc<str>>,
}
