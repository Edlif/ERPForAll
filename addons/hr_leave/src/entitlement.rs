// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::schedule::{days, db, minutes};
use erp_sdk::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
struct Grant {
    first: Date,
    last: Option<Date>,
    minutes: i64,
    monthly: bool,
    carry: i64,
}

/// Dated lots retain their expiry and annual carry limit. Spend the earliest expiring
/// lot first. Monthly grants vest on each month's first day, independently of a worker.
fn balance(grants: &[Grant], charges: &[(Date, i64)], at: Date) -> Result<i64> {
    let mut events: BTreeMap<Date, Vec<usize>> = BTreeMap::new();
    for (index, g) in grants.iter().enumerate() {
        if g.first > at {
            continue;
        }
        let mut date = g.first;
        while date <= at && g.last.is_none_or(|last| date <= last) {
            events.entry(date).or_default().push(index);
            if !g.monthly {
                break;
            }
            let (year, month, _) = date.ymd();
            date = Date::from_ymd(year + i32::from(month == 12), month % 12 + 1, 1)
                .ok_or_else(|| Error::validation("Allocation date is out of range."))?;
        }
    }
    let mut spending = BTreeMap::new();
    for &(date, amount) in charges.iter().filter(|(d, _)| *d <= at) {
        *spending.entry(date).or_insert(0i64) += amount;
        events.entry(date).or_default();
    }
    let mut lots = vec![0i64; grants.len()];
    let mut order = (0..grants.len()).collect::<Vec<_>>();
    order.sort_by_key(|&i| (grants[i].last.is_none(), grants[i].last, grants[i].first, i));
    for (date, vesting) in events {
        for i in vesting {
            let grant = &grants[i];
            if grant.monthly && date.ymd().1 == 1 && date > grant.first {
                lots[i] = lots[i].min(grant.carry);
            }
            lots[i] += grant.minutes;
        }
        let mut due = spending.get(&date).copied().unwrap_or(0);
        for &i in &order {
            if due == 0 {
                break;
            }
            if grants[i].last.is_some_and(|last| date > last) {
                continue;
            }
            let used = due.min(lots[i]);
            lots[i] -= used;
            due -= used;
        }
        if due > 0 {
            return Err(Error::validation(format!(
                "The leave balance is short by {due} minutes on {date}. Ask HR to check the allocation."
            )));
        }
    }
    Ok(lots
        .into_iter()
        .zip(grants)
        .filter(|(_, g)| g.last.is_none_or(|last| last >= at))
        .map(|(n, _)| n)
        .sum())
}

/// Include future approved requests when validating a retroactive debit. Holiday debits replace
/// the personal debit on that civil day even when the holiday was added after the request.
pub(crate) async fn projected(
    tx: &mut Transaction,
    employee: i64,
    company: i64,
    kind: i64,
    at: Date,
    new: &[(Date, i64)],
) -> Result<i64> {
    let rows = tx.query(
        "SELECT start_on, end_on, minutes::bigint, frequency='monthly', COALESCE(carry_minutes,0)::bigint
           FROM hr_leave_allocation
          WHERE employee_id=$1 AND company_id=$2 AND type_id=$3 ORDER BY end_on,start_on,id",
        &[&employee, &company, &kind],
    ).await?;
    let mut grants = Vec::new();
    for r in rows {
        grants.push(Grant {
            first: r.try_get(0).map_err(db)?,
            last: r.try_get(1).map_err(db)?,
            minutes: r.try_get(2).map_err(db)?,
            monthly: r.try_get(3).map_err(db)?,
            carry: r.try_get(4).map_err(db)?,
        });
    }
    let rows = tx
        .query(
            "SELECT s.day, sum(extract(epoch FROM s.end_at-s.start_at)/60)::bigint, false
           FROM hr_leave_slot s
           JOIN hr_leave_request r ON r.id=s.request_id
           JOIN hr_employee e ON e.id=r.employee_id
          WHERE r.employee_id=$1 AND r.company_id=$2 AND r.type_id=$3 AND r.state='approved'
            AND NOT EXISTS (SELECT FROM hr_leave_holiday h WHERE h.company_id=$2 AND h.day=s.day
                            AND (h.location_id IS NULL OR h.location_id=e.work_location_id))
          GROUP BY s.day
          UNION ALL
         SELECT d.day,sum(d.minutes)::bigint,true FROM hr_leave_history_debit d
           JOIN hr_leave_history_request r ON r.id=d.request_id
          WHERE r.employee_id=$1 AND r.company_id=$2 AND r.type_id=$3 AND r.activation_id IS NOT NULL
          GROUP BY d.day",
            &[&employee, &company, &kind],
        )
        .await?;
    let mut charges = new.to_vec();
    let mut historical_days = BTreeSet::new();
    for r in rows {
        let day = r.try_get(0).map_err(db)?;
        if r.try_get::<_, bool>(2).map_err(db)? {
            historical_days.insert(day);
        }
        charges.push((day, r.try_get(1).map_err(db)?));
    }
    let horizon = if new.is_empty() {
        at
    } else {
        charges.iter().map(|(d, _)| *d).max().unwrap_or(at).max(at)
    };
    if let Some(first) = grants
        .iter()
        .map(|g| g.first)
        .min()
        .filter(|d| *d <= horizon)
    {
        for day in days(tx, employee, company, first, horizon, 0, 1440, true).await? {
            if day.debit == Some(kind)
                && !historical_days.contains(&day.date)
                && grants
                    .iter()
                    .any(|g| g.first <= day.date && g.last.is_none_or(|last| day.date <= last))
            {
                charges.push((day.date, minutes(&day.work)));
            }
        }
    }
    if horizon > at {
        balance(&grants, &charges, horizon)?;
    }
    balance(&grants, &charges, at)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test fixtures")]
mod tests {
    use super::*;
    fn date(s: &str) -> Date {
        Date::parse_odoo(s).unwrap()
    }
    #[test]
    fn monthly_entitlement_carries_only_unused_minutes_up_to_limit() {
        let a = Grant {
            first: date("2026-11-01"),
            last: Some(date("2027-04-30")),
            minutes: 480,
            monthly: true,
            carry: 240,
        };
        let charges = [(date("2026-12-02"), 360)];
        assert_eq!(balance(&[a], &charges, date("2027-01-01")).unwrap(), 720);
    }
    #[test]
    fn expiring_grant_is_consumed_before_longer_grant() {
        let first = date("2026-01-01");
        let a = Grant {
            first,
            last: Some(date("2026-05-31")),
            minutes: 300,
            monthly: false,
            carry: 0,
        };
        let b = Grant {
            first,
            last: Some(date("2026-12-31")),
            minutes: 480,
            monthly: false,
            carry: 0,
        };
        assert_eq!(
            balance(&[b, a], &[(date("2026-02-02"), 240)], date("2026-06-01")).unwrap(),
            480
        );
    }
}
