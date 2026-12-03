// SPDX-License-Identifier: MIT OR Apache-2.0
//! Materialization of cost intersections into the vendor bill's own ledger.
mod copy;
mod models;

use erp_addon_analytic::split_proportional_exact;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct Leg {
    pub accounts: Vec<i64>,
    pub amount_currency: Decimal,
    pub balance: Decimal,
    quantity: Decimal,
    historical: Option<(i64, i64)>, // original item and immutable set
}

pub(crate) struct Allocation {
    pub source: i64,
    company: i64,
    pub legs: Vec<Leg>,
}

fn db(e: impl std::fmt::Display) -> Error {
    Error::db(format!("Bill ledger allocation: {e}"))
}

/// Identify an unedited reversal by the commercial assignment and its posted document amount.
/// Its rate comes from the original books, even when the reversal date has another rate.
const POSTED_ORIGINAL: &str = "JOIN account_move_line original ON original.id=l.analytic_reversal_line_id
 AND original.parent_state='posted' AND original.bill_commercial_only AND original.company_id=l.company_id
 JOIN LATERAL (SELECT SUM(g.balance) AS balance,SUM(g.amount_currency) AS amount
   FROM account_move_line g WHERE g.bill_source_line_id=original.id) source ON true";
const UNEDITED: &str = "original.account_id IS NOT DISTINCT FROM l.account_id
 AND (original.product_id,original.product_uom_id,COALESCE(original.quantity,0))
    IS NOT DISTINCT FROM (l.product_id,l.product_uom_id,COALESCE(l.quantity,0))
 AND original.bill_dimension_allocation IS NOT DISTINCT FROM l.bill_dimension_allocation
 AND original.analytic_account_id IS NOT DISTINCT FROM l.analytic_account_id
 AND original.analytic_distribution IS NOT DISTINCT FROM l.analytic_distribution";

/// An exact reversal of a historical bill must stay in the original ledger representation,
/// even after its company opts in. The existing posting path reverses its analytic facts.
const LEGACY_REVERSALS: &str = "SELECT l.id FROM account_move_line l
    JOIN account_move_line o ON o.id=l.analytic_reversal_line_id AND o.parent_state='posted'
    WHERE l.move_id=ANY($1::bigint[]) AND NOT o.bill_commercial_only AND l.bill_dimension_allocation IS NULL
    AND l.currency_id=o.currency_id AND l.account_id=o.account_id AND l.balance=-o.balance AND l.amount_currency=-o.amount_currency
    AND (o.product_id,o.product_uom_id,COALESCE(o.quantity,0))
       IS NOT DISTINCT FROM (l.product_id,l.product_uom_id,COALESCE(l.quantity,0))
    AND l.analytic_account_id IS NOT DISTINCT FROM o.analytic_account_id AND l.analytic_distribution IS NOT DISTINCT FROM o.analytic_distribution";

pub(crate) struct OriginalAmounts {
    pub same_item: bool,
    pub document: Decimal,
    pub balance: Decimal,
}

/// For foreign reversals the original GL provides both currencies while the commercial row is
/// unchanged. Edited rows must re-derive the balance even if their document subtotal is unchanged.
pub(crate) async fn original_amounts(
    tx: &mut Transaction,
    ids: &[i64],
) -> Result<BTreeMap<i64, OriginalAmounts>> {
    let mut amounts = BTreeMap::new();
    if !ids.is_empty() {
        let sql=format!("SELECT l.id,({UNEDITED} AND original.currency_id=m.currency_id),-source.amount,-source.balance
            FROM account_move_line l JOIN account_move m ON m.id=l.move_id
            {POSTED_ORIGINAL} WHERE l.move_id=ANY($1::int8[])");
        for row in tx.query(&sql, &[&ids]).await? {
            amounts.insert(
                row.try_get(0).map_err(db)?,
                OriginalAmounts {
                    same_item: row.try_get(1).map_err(db)?,
                    document: row.try_get(2).map_err(db)?,
                    balance: row.try_get(3).map_err(db)?,
                },
            );
        }
    }
    Ok(amounts)
}

/// Both journal preview and posting consume this projection from the synchronized bill.
pub(crate) async fn prepare(tx: &mut Transaction, ids: &[i64]) -> Result<Vec<Allocation>> {
    let mut reversals: BTreeMap<i64, Vec<Leg>> = BTreeMap::new();
    let sql=format!("SELECT l.id,g.id,g.dimension_set_id,-g.balance,-g.amount_currency,g.quantity,
            ARRAY(SELECT d.account_id FROM account_dimension_member d WHERE d.set_id=g.dimension_set_id ORDER BY d.account_id)
         FROM account_move_line l {POSTED_ORIGINAL} JOIN account_move_line g ON g.bill_source_line_id=original.id
         WHERE {UNEDITED} AND original.currency_id=l.currency_id AND source.amount=-l.amount_currency AND l.move_id=ANY($1::int8[])
         AND g.dimension_set_id IS NOT NULL ORDER BY l.id,g.id");
    for row in tx.query(&sql, &[&ids]).await? {
        reversals
            .entry(row.try_get(0).map_err(db)?)
            .or_default()
            .push(Leg {
                historical: Some((row.try_get(1).map_err(db)?, row.try_get(2).map_err(db)?)),
                balance: row.try_get(3).map_err(db)?,
                amount_currency: row.try_get(4).map_err(db)?,
                quantity: row.try_get(5).map_err(db)?,
                accounts: row.try_get(6).map_err(db)?,
            });
    }
    let rows=tx.query(&format!("SELECT l.id,l.company_id,l.bill_dimension_allocation,l.analytic_distribution,l.analytic_account_id,
        coalesce(l.amount_currency,0),coalesce(l.balance,0),doc.rounding,home.rounding,coalesce(l.quantity,0),
        coalesce(c.native_bill_dimensions,false) AND m.move_type IN ('in_invoice','in_refund','in_receipt') AND l.display_type='product' AND COALESCE(a.internal_group,'')='expense'
        FROM account_move_line l JOIN account_move m ON m.id=l.move_id JOIN res_company c ON c.id=l.company_id
        JOIN account_account a ON a.id=l.account_id JOIN res_currency doc ON doc.id=l.currency_id JOIN res_currency home ON home.id=c.currency_id
        WHERE l.move_id=ANY($1::int8[]) AND (l.bill_dimension_allocation IS NOT NULL OR
          (c.native_bill_dimensions AND (l.analytic_distribution IS NOT NULL OR l.analytic_account_id IS NOT NULL)) OR l.analytic_reversal_line_id IS NOT NULL)
        AND l.id NOT IN ({LEGACY_REVERSALS}) ORDER BY l.id"), &[&ids]).await?;
    let mut out = Vec::new();
    for row in rows {
        let source: i64 = row.try_get(0).map_err(db)?;
        let company: i64 = row.try_get(1).map_err(db)?;
        let raw: Option<Json> = row.try_get(2).map_err(db)?;
        let balance: Decimal = row.try_get(6).map_err(db)?;
        let legs = if let Some(history) = reversals.remove(&source) {
            if history.iter().map(|l| l.balance).sum::<Decimal>() != balance {
                return Err(Error::invariant(
                    "A bill reversal lost its historical exchange rate.",
                ));
            }
            history
        } else {
            if !row.try_get::<_, bool>(10).map_err(db)? {
                if raw.as_ref().is_some_and(|r| !r.is_null()) {
                    return Err(Error::validation(
                        "Native dimension allocations require a vendor bill expense and the company's posting setting.",
                    ));
                }
                continue;
            }
            let parts = crate::bill_allocation::allocate(
                raw.as_ref(),
                row.try_get::<_, Option<Json>>(3).map_err(db)?.as_ref(),
                row.try_get(4).map_err(db)?,
                row.try_get(5).map_err(db)?,
                balance,
                row.try_get(7).map_err(db)?,
                row.try_get(8).map_err(db)?,
            )?;
            let parts: Vec<_> = parts
                .into_iter()
                .filter(|p| !p.balance.is_zero() || !p.amount_currency.is_zero())
                .collect();
            if parts.is_empty() {
                continue;
            }
            // Preserve the source unit quantity exactly at the historical analytic precision.
            let doc_basis = parts.iter().any(|p| !p.amount_currency.is_zero());
            let weights: Vec<_> = parts
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    (
                        i as i64,
                        if doc_basis {
                            p.amount_currency.abs()
                        } else {
                            p.balance.abs()
                        },
                    )
                })
                .collect();
            let quantities = split_proportional_exact(row.try_get(9).map_err(db)?, &weights, 2)?;
            parts
                .into_iter()
                .zip(quantities)
                .map(|(p, (_, quantity))| Leg {
                    accounts: p.accounts,
                    amount_currency: p.amount_currency,
                    balance: p.balance,
                    quantity,
                    historical: None,
                })
                .collect()
        };
        out.push(Allocation {
            source,
            company,
            legs,
        });
    }
    Ok(out)
}

/// Validate the full requested assignment before discarding legs which round to zero.
pub(crate) async fn validate_inputs(
    tx: &mut Transaction,
    env: &Env,
    ids: &[i64],
    dates: &[Date],
) -> Result<()> {
    use erp_addon_analytic::dimensions::{Usage, parse_distribution, validate_combinations};
    let rows=tx.query(&format!("SELECT outer_l.company_id,b.date,outer_l.bill_dimension_allocation,outer_l.analytic_distribution,outer_l.analytic_account_id,
        coalesce(a.cost_center_policy,'optional')
        FROM unnest($1::int8[],$2::date[]) b(id,date) JOIN account_move m ON m.id=b.id
        JOIN account_move_line outer_l ON outer_l.move_id=m.id JOIN account_account a ON a.id=outer_l.account_id
        JOIN res_company c ON c.id=outer_l.company_id
        WHERE m.move_type IN ('in_invoice','in_refund','in_receipt') AND outer_l.display_type='product' AND COALESCE(a.internal_group,'')='expense'
        AND c.native_bill_dimensions AND (outer_l.bill_dimension_allocation IS NOT NULL OR outer_l.analytic_distribution IS NOT NULL OR outer_l.analytic_account_id IS NOT NULL)
        AND outer_l.id NOT IN ({LEGACY_REVERSALS})
        AND NOT EXISTS (SELECT 1 FROM account_move_line l {POSTED_ORIGINAL}
            WHERE l.id=outer_l.id AND {UNEDITED} AND original.currency_id=l.currency_id AND source.amount=-l.amount_currency)
        ORDER BY outer_l.company_id,b.date,outer_l.id"), &[&ids,&dates]).await?;
    let mut validated = BTreeSet::new();
    for row in rows {
        let company: i64 = row.try_get(0).map_err(db)?;
        let date: Date = row.try_get(1).map_err(db)?;
        let raw: Option<Json> = row.try_get(2).map_err(db)?;
        let groups = if let Some(raw) = raw.filter(|v| !v.is_null()) {
            crate::bill_allocation::combinations(&raw)?
        } else {
            parse_distribution(
                row.try_get::<_, Option<Json>>(3).map_err(db)?.as_ref(),
                row.try_get(4).map_err(db)?,
            )?
            .into_iter()
            .map(|s| s.accounts)
            .collect()
        };
        let policy: String = row.try_get(5).map_err(db)?;
        match policy.as_str() {
            "forbidden" if !groups.is_empty() => {
                return Err(Error::validation(
                    "This expense account forbids dimensions.",
                ));
            }
            "mandatory" if groups.is_empty() => {
                return Err(Error::validation(
                    "This expense account requires dimensions.",
                ));
            }
            "forbidden" => continue,
            "optional" | "mandatory" => (),
            _ => return Err(Error::validation("Unknown expense dimension policy.")),
        }
        if validated.insert((company, date, groups.clone())) {
            let members: Vec<_> = groups.iter().map(Vec::as_slice).collect();
            validate_combinations(tx, env, company, date, &members, Usage::Expense).await?;
        }
    }
    Ok(())
}

/// Install one set per company/intersection, then insert the expense postings in one batch.
pub(crate) async fn materialize(
    tx: &mut Transaction,
    env: &Env,
    dates: &[(i64, Date)],
) -> Result<()> {
    let (ids, dates): (Vec<_>, Vec<_>) = dates.iter().copied().unzip();
    validate_inputs(tx, env, &ids, &dates).await?;
    let sources = prepare(tx, &ids).await?;
    if sources.is_empty() {
        return Ok(());
    }
    let account_ids: Vec<_> = sources
        .iter()
        .flat_map(|s| s.legs.iter())
        .filter(|leg| leg.historical.is_none())
        .flat_map(|leg| leg.accounts.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut accounts = BTreeMap::new();
    if !account_ids.is_empty() {
        env.records("account.analytic.account")?
            .browse(account_ids.iter().copied())?
            .check_access(tx, erp_sdk::Operation::Read)
            .await?;
        for row in tx.query("SELECT a.id,a.company_id,a.plan_id,a.name,COALESCE(p.name->>'en_US',p.id::text) FROM account_analytic_account a
            JOIN account_analytic_plan p ON p.id=a.plan_id WHERE a.id=ANY($1::int8[]) ORDER BY a.id FOR SHARE OF a,p",&[&account_ids]).await?{
            accounts.insert(row.try_get::<_,i64>(0).map_err(db)?,(row.try_get::<_,i64>(1).map_err(db)?,
                row.try_get::<_,i64>(2).map_err(db)?,row.try_get::<_,String>(3).map_err(db)?,row.try_get::<_,String>(4).map_err(db)?));
        }
    }
    let mut sets = BTreeMap::new();
    let mut lines = Vec::new();
    for source in &sources {
        for leg in &source.legs {
            let key = if leg.historical.is_none() {
                let mut members = BTreeMap::new();
                for id in &leg.accounts {
                    let (_, plan, name, plan_name) = accounts
                        .get(id)
                        .filter(|a| a.0 == source.company)
                        .ok_or_else(|| {
                            Error::validation(
                                "Select available dimension values in the bill's company.",
                            )
                        })?;
                    if members
                        .insert(*plan, (*id, format!("{plan_name}: {name}")))
                        .is_some()
                    {
                        return Err(Error::validation("Choose at most one value per dimension."));
                    }
                }
                let key = members
                    .iter()
                    .map(|(plan, (id, _))| format!("{plan}={id}"))
                    .collect::<Vec<_>>()
                    .join(",");
                sets.entry((source.company,key.clone())).or_insert_with(||json!({
                    "company":source.company, "key":key,"label":members.values().map(|(_,s)|s.as_str()).collect::<Vec<_>>().join(" / "),
                    "members":members.iter().map(|(plan,(id,_))|json!({"plan":plan,"account":id})).collect::<Vec<_>>()
                }));
                Some(key)
            } else {
                None
            };
            let historic = leg.historical;
            let legacy_key = leg
                .accounts
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            lines.push(json!({"src":source.source,"set_key":key,"set_id":historic.map(|h|h.1),"original_id":historic.map(|h|h.0),
                "dist":{(legacy_key):100},"qty":leg.quantity.to_string(),"doc":leg.amount_currency.to_string(),"balance":leg.balance.to_string()}));
        }
    }
    let uid = tx.env().uid();
    if !sets.is_empty() {
        let payload = Json::Array(sets.into_values().collect());
        tx.execute("INSERT INTO account_dimension_set(company_id,key,name,create_uid,write_uid,create_date,write_date)
           SELECT company,key,label,$2,$2,now() AT TIME ZONE 'UTC',now() AT TIME ZONE 'UTC'
           FROM jsonb_to_recordset($1::jsonb) s(company bigint,key text,label text)
           ORDER BY company,key ON CONFLICT (company_id,key) DO NOTHING",&[&payload,&uid]).await?;
        tx.execute("INSERT INTO account_dimension_member(set_id,company_id,plan_id,account_id,create_uid,write_uid,create_date,write_date)
           SELECT d.id,d.company_id,m.plan,m.account,$2,$2,now() AT TIME ZONE 'UTC',now() AT TIME ZONE 'UTC'
           FROM jsonb_to_recordset($1::jsonb) s(company bigint,key text,members jsonb)
           JOIN account_dimension_set d ON d.company_id=s.company AND d.key=s.key
           CROSS JOIN LATERAL jsonb_to_recordset(s.members) m(plan bigint,account bigint)
           ORDER BY d.id,m.plan ON CONFLICT (set_id,plan_id) DO NOTHING",&[&payload,&uid]).await?;
    }
    let count = lines.len();
    let written=tx.execute("INSERT INTO account_move_line(move_id,company_id,journal_id,date,parent_state,account_id,partner_id,
        name,sequence,display_type,currency_id,amount_currency,balance,is_storno,product_id,product_uom_id,quantity,
        trading_partner_company_id,asset_id,bill_source_line_id,dimension_set_id,analytic_distribution,analytic_reversal_line_id,
        create_uid,write_uid,create_date,write_date)
        SELECT l.move_id,l.company_id,l.journal_id,l.date,l.parent_state,l.account_id,l.partner_id,l.name,l.sequence,
        'dimension_expense',l.currency_id,x.doc,x.balance,l.is_storno,l.product_id,l.product_uom_id,x.qty,
        l.trading_partner_company_id,l.asset_id,l.id,s.id,x.dist,x.original_id,$2,$2,now() AT TIME ZONE 'UTC',now() AT TIME ZONE 'UTC'
        FROM jsonb_to_recordset($1::jsonb) x(src bigint,set_key text,set_id bigint,doc numeric,balance numeric,qty numeric,dist jsonb,original_id bigint)
        JOIN account_move_line l ON l.id=x.src
        JOIN account_dimension_set s ON s.company_id=l.company_id AND
          ((x.set_id IS NULL AND s.key=x.set_key) OR s.id=x.set_id)", &[&Json::Array(lines),&uid]).await?;
    if written != count as u64 {
        return Err(Error::invariant(
            "A ledger allocation lost its dimension set.",
        ));
    }
    let source_ids: Vec<_> = sources.iter().map(|s| s.source).collect();
    tx.execute("UPDATE account_move_line SET bill_commercial_only=true,balance=0,amount_currency=0 WHERE id=ANY($1::int8[])",&[&source_ids]).await?;
    tx.invalidate_model("account.move.line", None).await?;
    tx.invalidate_model(
        "account.move",
        Some(&["line_ids", "invoice_line_ids", "posting_line_ids"]),
    )
    .await?;
    Ok(())
}

/// Release the generated legs after retiring analytic facts and processing budgets.
/// The source retains its commercial identity and editable distribution.
pub(crate) async fn reset(tx: &mut Transaction, move_ids: &[i64]) -> Result<()> {
    let linked=tx.query("SELECT 1 FROM account_move_line original JOIN account_move_line r ON r.analytic_reversal_line_id=original.id
        WHERE original.move_id=ANY($1::int8[]) AND original.bill_commercial_only LIMIT 1",&[&move_ids]).await?;
    if !linked.is_empty() {
        return Err(Error::user(
            "This bill is the source of a reversal. Resolve the reversal before resetting its ledger allocations.",
        ));
    }
    let changed=tx.execute("WITH totals AS (
        SELECT bill_source_line_id AS src,SUM(balance) AS balance,SUM(amount_currency) AS amount FROM account_move_line
        WHERE move_id=ANY($1::int8[]) AND bill_source_line_id IS NOT NULL GROUP BY bill_source_line_id)
        UPDATE account_move_line l SET balance=t.balance,amount_currency=t.amount,bill_commercial_only=false FROM totals t WHERE l.id=t.src", &[&move_ids]).await?;
    if changed > 0 {
        tx.execute("DELETE FROM account_move_line WHERE move_id=ANY($1::int8[]) AND bill_source_line_id IS NOT NULL",&[&move_ids]).await?;
        tx.invalidate_model("account.move.line", None).await?;
        tx.invalidate_model(
            "account.move",
            Some(&["line_ids", "invoice_line_ids", "posting_line_ids"]),
        )
        .await?;
    }
    Ok(())
}
