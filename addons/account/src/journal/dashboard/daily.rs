// SPDX-License-Identifier: MIT OR Apache-2.0
//! Adaptive admission for recurring dashboard fragments. Only the immutable
//! baseline is reusable. PostgreSQL selects its version and the live overlay
//! in one snapshot, including the caller's uncommitted changes.
use super::*;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    table: &'static str,
    ids: Vec<i64>,
    companies: Vec<i64>,
    window: Option<(Date, Date)>,
}

#[derive(Debug)]
struct Bucket {
    id: i64,
    company: Option<i64>,
    date: Option<Date>,
    state: Option<String>,
    kind: Option<String>,
    sum: Sum,
}

type Baseline = (String, Arc<Vec<Bucket>>);
// A first read records only the key. A repeat within the LRU window admits
// the result. Limit keys and result rows independently of user settings.
static CACHE: Mutex<VecDeque<(Key, Option<Baseline>)>> = Mutex::new(VecDeque::new());

fn lookup(key: &Key) -> (bool, Option<Baseline>) {
    if key.ids.len() > 128 || key.companies.len() > 128 {
        return (false, None);
    }
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let prior = cache
        .iter()
        .position(|(k, _)| k == key)
        .and_then(|i| cache.remove(i));
    let value = prior.as_ref().and_then(|(_, v)| v.clone());
    cache.push_front((key.clone(), value.clone()));
    cache.truncate(128);
    (prior.is_some(), value)
}

fn db(err: impl std::fmt::Display) -> Error {
    Error::db(format!("Dashboard daily summary: {err}"))
}

pub(super) async fn available(tx: &mut Transaction, env: &Env) -> Result<bool> {
    if !env
        .registry()
        .addons()
        .iter()
        .any(|a| a.name == "account_htap")
    {
        return Ok(false);
    }
    Ok(tx.query("SELECT 1 WHERE 'erp_htap' = ANY(current_schemas(false))
        AND NOT EXISTS (
            SELECT FROM unnest(ARRAY['account_move','account_move_line','account_bank_statement_line']) t
            WHERE NOT EXISTS (SELECT FROM pg_class WHERE oid=to_regclass('erp_htap.'||t||'_daily')
                   AND NOT relrowsecurity AND has_table_privilege(oid,'SELECT'))
               OR NOT EXISTS (SELECT FROM pg_class WHERE oid=to_regclass('public.'||t)
                   AND NOT relrowsecurity AND has_table_privilege(oid,'SELECT'))
        )", &[]).await?.len() == 1)
}

pub(super) async fn read(
    tx: &mut Transaction,
    env: &Env,
    model: &str,
    ids: &[i64],
    period: Option<(i64, Date, Date)>,
    figures: &mut Figures,
) -> Result<bool> {
    let window = period.map(|(_, start, end)| (start, end));
    let journals = Domain::field("journal_id")?.in_(ids.to_vec());
    let (table, args) = match model {
        "account.move" => (
            "account_move_daily",
            ReadGroup::new(journals)
                .groupby(["journal_id", "state", "move_type"])
                .aggregates(["__count"]),
        ),
        "account.bank.statement.line" => (
            "account_bank_statement_line_daily",
            ReadGroup::new(journals & Domain::field("is_reconciled")?.eq(false))
                .groupby(["journal_id"])
                .aggregates(["amount:sum", "__count"]),
        ),
        "account.move.line" => (
            "account_move_line_daily",
            ReadGroup::new(
                Domain::field("account_id")?.in_(ids.to_vec())
                    & Domain::field("parent_state")?.eq("posted"),
            )
            .groupby(["account_id", "company_id", "date:day"])
            .aggregates(["balance:sum", "__count"]),
        ),
        _ => return Err(Error::invariant("Unexpected dashboard source")),
    };
    let Some(mut companies) = env
        .records(model)?
        .prepare_company_summary(tx, &args)
        .await?
    else {
        return Ok(false);
    };
    // Liquidity belongs to the journal's company even for a shared account.
    if let Some((company, _, _)) = period {
        if !companies.is_empty() && !companies.contains(&company) {
            return Ok(true);
        }
        companies = vec![company];
    }
    companies.sort_unstable();
    let mut key = Key {
        table,
        ids: ids.to_vec(),
        companies,
        window,
    };
    key.ids.sort_unstable();
    let (admit, cached) = lookup(&key);
    let known = cached.as_ref().map(|(token, _)| token.as_str());
    let start = window.map(|w| w.0);
    let end = window.map(|w| w.1);
    // Collapse opening and out-of-window movements on the server. Future and
    // undated lines affect the total only. The table comes from the match above.
    let sql = format!("WITH epoch AS MATERIALIZED (
        SELECT generation::text AS token FROM erp_htap.{table} WHERE shard=-2 AND key_id IS NULL
    ), rollup AS (
        SELECT shard=-1 AS frozen, key_id, company_id,
            CASE WHEN day < $3::date THEN $3::date - 1 WHEN day <= $4::date THEN day END AS bucket,
            state,kind,sum(qty)::bigint AS n,sum(amount) AS total
        FROM erp_htap.{table}
        WHERE key_id=ANY($1::bigint[]) AND (cardinality($2::bigint[])=0 OR company_id=ANY($2))
          AND shard >= CASE WHEN (SELECT token FROM epoch) = $5::text THEN 0 ELSE -1 END
        GROUP BY 1,2,3,4,5,6
    ) SELECT token,frozen,key_id,company_id,bucket,state,kind,n,total FROM epoch LEFT JOIN rollup ON true");
    let rows = tx
        .query(&sql, &[&key.ids, &key.companies, &start, &end, &known])
        .await?;
    let Some(first) = rows.first() else {
        return Ok(false);
    };
    let token: String = first.try_get(0).map_err(db)?;
    let mut frozen = Vec::new();
    let mut live = Vec::new();
    for row in rows {
        let Some(base) = row.try_get::<_, Option<bool>>(1).map_err(db)? else {
            continue;
        };
        let bucket = Bucket {
            id: row.try_get(2).map_err(db)?,
            company: row.try_get(3).map_err(db)?,
            date: row.try_get(4).map_err(db)?,
            state: row.try_get(5).map_err(db)?,
            kind: row.try_get(6).map_err(db)?,
            sum: Sum {
                count: row.try_get(7).map_err(db)?,
                amount: row.try_get(8).map_err(db)?,
            },
        };
        if base {
            frozen.push(bucket)
        } else {
            live.push(bucket)
        }
    }
    let baseline = if let Some((_, data)) = cached.filter(|(v, _)| v == &token) {
        data
    } else {
        let data = Arc::new(frozen);
        if admit && data.len() <= 1024 {
            let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, value)) = cache.iter_mut().find(|(k, _)| k == &key) {
                *value = Some((token, Arc::clone(&data)));
            }
        }
        data
    };
    for b in baseline.iter().chain(&live) {
        let sum = match model {
            "account.move" => {
                let state = b
                    .state
                    .clone()
                    .ok_or_else(|| Error::invariant("Missing move state"))?;
                let kind = b
                    .kind
                    .clone()
                    .ok_or_else(|| Error::invariant("Missing move type"))?;
                *figures.entries.entry((b.id, state, kind)).or_default() += b.sum.count;
                continue;
            }
            "account.move.line" => {
                let Some(company) = b.company else { continue };
                if let (Some(date), Some((start, _))) = (b.date, window) {
                    if date < start {
                        *figures.opening.entry((b.id, company)).or_default() += b.sum.amount;
                    } else {
                        *figures.daily.entry((b.id, company, date)).or_default() += b.sum.amount;
                    }
                }
                figures.balance.entry((b.id, company)).or_default()
            }
            _ => figures.to_reconcile.entry(b.id).or_default(),
        };
        sum.count += b.sum.count;
        sum.amount += b.sum.amount;
    }
    Ok(true)
}
