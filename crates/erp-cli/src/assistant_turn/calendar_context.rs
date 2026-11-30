// SPDX-License-Identifier: MIT OR Apache-2.0
//! Attach the operator's calendar month to the turn using canonical ERP datetime bounds.
use erp_fields::{DateTime, Error, Result};
use erp_sdk::ai::Instruction;

pub(super) fn instruction(company: i64, zone: &str, now: DateTime) -> Result<Instruction> {
    let local = jiff::Timestamp::from_microsecond(now.micros())
        .and_then(|time| time.in_tz(zone))
        .map_err(|_| Error::validation("Could not resolve the user's calendar time zone."))?
        .date();
    let utc = |date: jiff::civil::Date| {
        date.at(0, 0, 0, 0)
            .in_tz(zone)
            .map(|zoned| DateTime::from_micros(zoned.timestamp().as_microsecond()))
            .map_err(|_| {
                Error::validation("Could not resolve the UTC boundary of the local month.")
            })
    };
    let next = local
        .last_of_month()
        .tomorrow()
        .map_err(|_| Error::validation("The next calendar month is out of range."))?;
    Ok(Instruction::from_static(super::ASSISTANT_SYSTEM_PROMPT)
        .then_static("\nActive company ID: ")
        .then_integer(company)
        .then_static(". Current year, month and day in the user's time zone: ")
        .then_integer(local.year().into())
        .then_static(", ")
        .then_integer(local.month().into())
        .then_static(", ")
        .then_integer(local.day().into())
        .then_static(". For this month, filter ERP datetime fields from ")
        .then_utc_datetime(utc(local.first_of_month())?)
        .then_static(" inclusive to ")
        .then_utc_datetime(utc(next)?)
        .then_static(" exclusive (UTC). Use local calendar dates for date-only fields."))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    #[test]
    fn chat_uses_local_month_even_when_utc_is_in_another_month() {
        let instant = DateTime::parse_odoo("2026-11-30 18:00:00").unwrap();
        let text = instruction(12, "Asia/Jakarta", instant).unwrap().render();
        assert!(text.contains("2026, 12, 1."));
        assert!(text.contains("2026-11-30 17:00:00 inclusive to 2026-12-31 17:00:00 exclusive"));
    }

    #[test]
    fn month_boundaries_use_each_dates_own_utc_offset() {
        let instant = DateTime::parse_odoo("2026-03-17 00:00:00").unwrap();
        let text = instruction(1, "America/New_York", instant)
            .unwrap()
            .render();
        assert!(text.contains("2026-03-01 05:00:00 inclusive to 2026-04-01 04:00:00 exclusive"));
    }
}
