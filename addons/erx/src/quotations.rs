// SPDX-License-Identifier: MIT OR Apache-2.0
//! Live eligibility and coverage for sent quotations. Both preview and execution
//! use this selection and the caller's read rules.
use erp_sdk::prelude::*;
use erp_sdk::serde_json::json;
use std::collections::BTreeMap;

const PAGE: usize = 100;
const RELATED_LIMIT: u64 = 2_000;
const DAYS_AHEAD: i32 = 6;

#[cfg(test)]
mod tests;

pub(super) struct Window {
    pub company: i64,
    pub today: Date,
}

pub(super) struct Receipt {
    pub id: i64,
    pub activity: i64,
    revision: Arc<str>,
    pub deadline: Date,
}

pub(super) struct Quotation {
    pub id: i64,
    pub name: Arc<str>,
    pub expiry: Date,
    pub revision: String,
    pub receipt: Option<Receipt>,
    task: Option<Task>,
}

#[derive(Clone, Copy)]
struct Task {
    id: i64,
    due: Date,
    active: bool,
    done: Option<Date>,
}

impl Quotation {
    pub fn priority(&self, today: Date) -> &'static str {
        if self.expiry == today {
            "today"
        } else {
            "upcoming"
        }
    }

    fn status(&self) -> &'static str {
        match self.task {
            Some(t) if t.active => "scheduled",
            Some(_) => "completed",
            None if self.receipt.is_some() => "recorded",
            None => "ready",
        }
    }

    fn deadline(&self, today: Date) -> Date {
        self.task
            .map(|t| t.due)
            .or_else(|| self.receipt.as_ref().map(|r| r.deadline))
            .unwrap_or(today)
    }

    fn validate_review(&self, revision: &str) -> Result<()> {
        if self.revision != revision {
            return Err(stale());
        }
        match &self.receipt {
            Some(r) if r.revision.as_ref() != revision => Err(stale()),
            None if self.task.is_some() => Err(stale()),
            _ => Ok(()),
        }
    }

    fn consider(&mut self, task: Task) {
        // A manual task also covers the quotation. Retain the earliest open
        // deadline, otherwise the most recent completion in this expiry window.
        if task.active {
            if self.task.is_none_or(|t| !t.active || task.due < t.due) {
                self.task = Some(task);
            }
        } else if task.done.is_some_and(|day| {
            self.receipt.as_ref().is_some_and(|r| r.activity == task.id)
                || (day.days() >= self.expiry.days() - DAYS_AHEAD && day <= self.expiry)
        }) && self.task.is_none_or(|t| !t.active && task.done > t.done)
        {
            self.task = Some(task);
        }
    }
}

fn stale() -> Error {
    Error::validation(
        "This quotation or its follow-up has changed. Refresh the queue and review it again.",
    )
}

impl Window {
    pub async fn current(tx: &mut Transaction, env: &Env) -> Result<Self> {
        let company = env
            .company_id()?
            .ok_or_else(|| Error::validation("Select a sales company."))?;
        let user_zone = env
            .records("res.users")?
            .browse([env.uid()])?
            .cell(tx, "tz")
            .await?;
        let zone = match &user_zone {
            Cell::Str(s) if !s.is_empty() => s.as_ref(),
            Cell::Null | Cell::Str(_) => env.tz(),
            _ => return Err(Error::invariant("Invalid salesperson time zone.")),
        };
        Ok(Self {
            company,
            today: Date::context_today_at(zone, tx.now().unwrap_or_else(DateTime::now))?,
        })
    }

    fn through(&self) -> Date {
        Date::from_days(self.today.days() + DAYS_AHEAD)
    }

    pub async fn preview(&self, tx: &mut Transaction, env: &Env) -> Result<Value> {
        let (quotes, truncated) = self.load(tx, env, None).await?;
        let mut rows = Vec::with_capacity(quotes.len());
        for q in &quotes {
            rows.push(json!({
                "order_id":q.id,"name":q.name.as_ref(),"validity_date":q.expiry.to_string(),
                "source_revision":q.revision,"priority":q.priority(self.today),"status":q.status(),
                "date_deadline":q.deadline(self.today).to_string(),
                "activity_ref":q.task.map(|t|t.id).or_else(||q.receipt.as_ref().map(|r|r.activity))
            }));
        }
        let count = |status: &str| quotes.iter().filter(|q| q.status() == status).count();
        Ok(Value::Json(Arc::new(json!({
            "from_date":self.today.to_string(),"through_date":self.through().to_string(),
            "truncated":truncated,"total":quotes.len(),"ready":count("ready"),
            "scheduled":count("scheduled"),"completed":count("completed"),
            "recorded":count("recorded"),"rows":rows
        }))))
    }

    pub async fn review(
        &self,
        tx: &mut Transaction,
        env: &Env,
        id: i64,
        revision: &str,
    ) -> Result<Quotation> {
        let (mut quotes, _) = self.load(tx, env, Some(id)).await?;
        let quote = quotes.pop().ok_or_else(stale)?;
        quote.validate_review(revision)?;
        Ok(quote)
    }

    async fn load(
        &self,
        tx: &mut Transaction,
        env: &Env,
        selected: Option<i64>,
    ) -> Result<(Vec<Quotation>, bool)> {
        let expiry = Domain::field("validity_date")?;
        let mut domain = Domain::field("company_id")?.eq(self.company)
            & Domain::field("user_id")?.eq(env.uid())
            & Domain::field("state")?.eq("sent")
            & expiry.ge(self.today.to_string())
            & expiry.le(self.through().to_string());
        if let Some(id) = selected {
            domain = domain & Domain::field("id")?.eq(id);
        }
        let orders = env
            .records("sale.order")?
            .search_with(
                tx,
                &domain,
                &SearchOptions::new()
                    .order("validity_date asc, id asc")
                    .limit(PAGE as u64 + 1),
            )
            .await?;
        let ids = orders.ids();
        if ids.is_empty() {
            return Ok((vec![], false));
        }
        let names = orders.cells(tx, "name").await?;
        let dates = orders.cells(tx, "validity_date").await?;
        let stamps = orders.cells(tx, "write_date").await?;
        let mut quotes = Vec::new();
        let mut positions = BTreeMap::new();
        for (i, &id) in ids.iter().take(PAGE).enumerate() {
            let (Cell::Str(name), Cell::Date(expiry), Cell::DateTime(stamp)) =
                (&names[i], &dates[i], &stamps[i])
            else {
                return Err(Error::invariant(
                    "Missing quotation reference, expiry or revision.",
                ));
            };
            positions.insert(id, i);
            quotes.push(Quotation {
                id,
                name: name.clone(),
                expiry: *expiry,
                revision: format!(
                    "{}-{}-{}-{}-{}-{}",
                    self.company,
                    env.uid(),
                    id,
                    self.today.days(),
                    expiry.days(),
                    stamp.micros()
                ),
                task: None,
                receipt: None,
            });
        }
        self.receipts(tx, env, &positions, &mut quotes).await?;
        self.activities(tx, env, &positions, &mut quotes).await?;
        Ok((quotes, ids.len() > PAGE))
    }

    async fn receipts(
        &self,
        tx: &mut Transaction,
        env: &Env,
        positions: &BTreeMap<i64, usize>,
        quotes: &mut [Quotation],
    ) -> Result<()> {
        let validity = Domain::field("validity_date")?;
        let domain = Domain::field("company_id")?.eq(self.company)
            & Domain::field("user_id")?.eq(env.uid())
            & Domain::field("order_id")?.in_(positions.keys().copied().collect::<Vec<_>>())
            & validity.ge(self.today.to_string())
            & validity.le(self.through().to_string());
        let records = env.records("erx.execution")?.search(tx, &domain).await?;
        let orders = records.cells(tx, "order_id").await?;
        let dates = records.cells(tx, "validity_date").await?;
        let refs = records.cells(tx, "activity_ref").await?;
        let revisions = records.cells(tx, "source_revision").await?;
        let deadlines = records.cells(tx, "date_deadline").await?;
        for (i, id) in records.ids().into_iter().enumerate() {
            let (
                Cell::Id(order),
                Cell::Date(date),
                Cell::BigInt(activity),
                Cell::Str(revision),
                Cell::Date(deadline),
            ) = (
                &orders[i],
                &dates[i],
                &refs[i],
                &revisions[i],
                &deadlines[i],
            )
            else {
                return Err(Error::invariant("Invalid quotation follow-up receipt."));
            };
            let q = &mut quotes[positions[order]];
            if *date == q.expiry {
                q.receipt = Some(Receipt {
                    id,
                    activity: activity.get(),
                    revision: revision.clone(),
                    deadline: *deadline,
                });
            }
        }
        Ok(())
    }

    async fn activities(
        &self,
        tx: &mut Transaction,
        env: &Env,
        positions: &BTreeMap<i64, usize>,
        quotes: &mut [Quotation],
    ) -> Result<()> {
        // Mail archives in UTC. A task from the first local day may already
        // be completed on the preceding UTC date. Its receipt ties it to this cycle.
        let earliest = Date::from_days(self.today.days() - DAYS_AHEAD - 1);
        let domain = Domain::field("res_model")?.eq("sale.order")
            & Domain::field("res_id")?.in_(positions.keys().copied().collect::<Vec<_>>())
            & (Domain::field("active")?.eq(true)
                | Domain::field("date_done")?.ge(earliest.to_string()));
        let records = env
            .with_context([("active_test", Value::Bool(false))])
            .records("mail.activity")?
            .search_with(
                tx,
                &domain,
                &SearchOptions::new()
                    .order("id asc")
                    .limit(RELATED_LIMIT + 1),
            )
            .await?;
        let ids = records.ids();
        if ids.len() as u64 > RELATED_LIMIT {
            return Err(Error::user(
                "Too many activities to verify this queue. Review the quotations individually.",
            ));
        }
        let orders = records.cells(tx, "res_id").await?;
        let active = records.cells(tx, "active").await?;
        let deadlines = records.cells(tx, "date_deadline").await?;
        let completed = records.cells(tx, "date_done").await?;
        for (i, id) in ids.into_iter().enumerate() {
            let (Cell::Id(order), Cell::Bool(active), Cell::Date(due)) =
                (&orders[i], &active[i], &deadlines[i])
            else {
                return Err(Error::invariant("Invalid quotation activity."));
            };
            let done = match completed[i] {
                Cell::Date(day) => Some(day),
                Cell::Null => None,
                _ => return Err(Error::invariant("Invalid activity completion date.")),
            };
            quotes[positions[order]].consider(Task {
                id,
                active: *active,
                due: *due,
                done,
            });
        }
        Ok(())
    }
}
