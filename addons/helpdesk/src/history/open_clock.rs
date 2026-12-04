// SPDX-License-Identifier: MIT OR Apache-2.0
//! The clocks that a live ticket must retain when service continues after an import.
use super::{Original, OriginalFields, timestamp};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::Value as Json;

pub(super) struct OpenClock {
    pub state: String,
    pub sla_team_id: i64,
    cycle_started_at: String,
    response_started_at: String,
    paused_seconds: i32,
    pub(super) paused_at: Option<String>,
    first_response_minutes: Option<i32>,
    next_update_at: Option<String>,
    risk_at: Option<String>,
    next_action: Option<String>,
}

impl OpenClock {
    pub(super) fn parse(value: Json) -> Result<Self> {
        let mut fields = OriginalFields::open(value)?;
        let clock = Self {
            state: fields.take("state")?,
            sla_team_id: fields.take("sla_team_id")?,
            cycle_started_at: fields.take("cycle_started_at")?,
            response_started_at: fields.take("response_started_at")?,
            paused_seconds: fields.take("paused_seconds")?,
            paused_at: fields.take("paused_at")?,
            first_response_minutes: fields.take("first_response_minutes")?,
            next_update_at: fields.take("next_update_at")?,
            risk_at: fields.take("risk_at")?,
            next_action: fields.take("next_action")?,
        };
        fields.finish()?;
        Ok(clock)
    }

    pub(super) fn apply(
        &self,
        source: &Original,
        vals: &mut RawVals,
        observed: DateTime,
    ) -> Result<()> {
        if !matches!(self.state.as_str(), "new" | "open" | "waiting")
            || source.active == Some(false)
        {
            return Err(Error::validation(
                "An active original must be new, in progress or waiting for the customer.",
            ));
        }
        let opened = timestamp(&source.opened_at)?;
        let cycle = timestamp(&self.cycle_started_at)?;
        let response_start = timestamp(&self.response_started_at)?;
        let response = source
            .first_response_at
            .as_deref()
            .map(timestamp)
            .transpose()?;
        let due = source
            .response_due_at
            .as_deref()
            .map(timestamp)
            .transpose()?;
        let resolution = source
            .resolution_due_at
            .as_deref()
            .map(timestamp)
            .transpose()?;
        let pause = self.paused_at.as_deref().map(timestamp).transpose()?;
        let elapsed_seconds = (i128::from(pause.unwrap_or(observed).micros())
            - i128::from(cycle.micros()))
            / 1_000_000;
        if cycle < opened
            || cycle > observed
            || response_start < opened
            || response_start > observed
            || due.is_none_or(|t| t < response_start)
            || resolution.is_none_or(|t| t < cycle)
            || response.is_some_and(|t| t < response_start || t > observed)
        {
            return Err(Error::validation(
                "Supply the original service clocks and both deadlines in their chronological order.",
            ));
        }
        if pause.is_some_and(|t| self.state != "waiting" || t < cycle || t > observed)
            || self.paused_seconds < 0
            || i128::from(self.paused_seconds) > elapsed_seconds
        {
            return Err(Error::validation(
                "The original paused time must belong to the current service cycle.",
            ));
        }
        match (response, self.first_response_minutes) {
            (Some(at), Some(minutes))
                if minutes >= 0
                    && i128::from(minutes) * 60_000_000
                        <= i128::from(at.micros()) - i128::from(response_start.micros()) =>
            {
                vals.insert("first_response_minutes".into(), Cell::Int(minutes));
                vals.insert(
                    "response_met".into(),
                    Cell::Bool(due.is_some_and(|d| at <= d)),
                );
            }
            (None, None) => {}
            _ => {
                return Err(Error::validation(
                    "Original working minutes must fit the interval from the start of the response clock to the recorded first response.",
                ));
            }
        }
        vals.insert("sla_team_id".into(), Cell::Id(self.sla_team_id));
        vals.insert("cycle_started_at".into(), Cell::DateTime(cycle));
        vals.insert("response_started_at".into(), Cell::DateTime(response_start));
        vals.insert("paused_seconds".into(), Cell::Int(self.paused_seconds));
        for (field, at) in [
            ("paused_at", pause),
            (
                "next_update_at",
                self.next_update_at.as_deref().map(timestamp).transpose()?,
            ),
            (
                "risk_at",
                self.risk_at.as_deref().map(timestamp).transpose()?,
            ),
        ] {
            if let Some(at) = at {
                if at < opened {
                    return Err(Error::validation(
                        "An original service commitment predates opening.",
                    ));
                }
                vals.insert(field.into(), Cell::DateTime(at));
            }
        }
        if let Some(action) = &self.next_action {
            vals.insert("next_action".into(), Cell::Str(action.as_str().into()));
        }
        Ok(())
    }
}
