// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reproduce an issued domestic allocation whose source has no full-settlement document.
use super::*;
use crate::reconcile::AccountPartialReconcile;
use erp_sdk::ValueMap;
use std::str::FromStr;

/// A permanent binding survives a subsequent legitimate unmatch. No user has create or write ACLs.
#[model(name="account.reconcile.origin", description="Original Partial Allocation", rec_name="name",
    company_access=direct(field="company_id",branch="exact",empty="deny"),
    constraints=[("_alias","UNIQUE (name)","This original allocation was already imported."),
                 ("_partial","UNIQUE (original_partial_id)","This match already has an original reference.")])]
pub(in crate::reconcile) struct OriginalAllocation {
    #[field(char, required = true, readonly = true)]
    name: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        readonly = true,
        ondelete = "restrict"
    )]
    company_id: Option<RecId>,
    #[field(bigint, required = true, readonly = true)]
    original_partial_id: erp_sdk::BigInt,
    /// Present only when the source explicitly issued a full settlement for this allocation.
    #[field(
        many2one,
        comodel = "account.reconcile.full.origin",
        ondelete = "restrict",
        readonly = true
    )]
    issued_full_id: Option<RecId>,
    #[field(char, required = true, readonly = true)]
    source_digest: Option<Arc<str>>,
}

struct Issued<'a> {
    reference: &'a str,
    debit: &'a str,
    credit: &'a str,
    digest: &'a str,
    amount: Decimal,
    date: Date,
}

pub(super) fn string<'a>(map: &'a ValueMap, key: &str) -> Result<&'a str> {
    match map.get(key) {
        Some(Value::Str(s)) if !s.is_empty() => Ok(s),
        _ => Err(Error::validation(format!(
            "An original allocation requires {key}."
        ))),
    }
}

pub(super) fn alias<'a>(map: &'a ValueMap, key: &str) -> Result<&'a str> {
    let s = string(map, key)?;
    if s.len() <= 512
        && s.split_once('.')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
    {
        Ok(s)
    } else {
        Err(Error::validation(
            "Supply qualified external allocation and item identifiers.",
        ))
    }
}

pub(super) fn amount(map: &ValueMap, field: &str) -> Result<Decimal> {
    Decimal::from_str(string(map, field)?)
        .map_err(|_| Error::validation("Original amounts require exact decimal strings."))
}

pub(super) fn digest(map: &ValueMap) -> Result<&str> {
    let s = string(map, "source_digest")?;
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::validation(
            "Supply the SHA-256 of the issued evidence.",
        ));
    }
    Ok(s)
}

impl<'a> Issued<'a> {
    fn read(value: &'a Value) -> Result<Self> {
        let Value::Map(map) = value else {
            return Err(Error::validation(
                "Supply the original allocation as an object.",
            ));
        };
        let base = amount(map, "amount")?;
        if !matches!(
            map.get("full_reference"),
            Some(Value::False | Value::Bool(false))
        ) || base <= Decimal::ZERO
            || base != amount(map, "debit_amount_currency")?
            || base != amount(map, "credit_amount_currency")?
        {
            return Err(Error::validation(
                "An original open domestic allocation requires equal positive amounts and an explicitly absent full settlement.",
            ));
        }
        let digest = digest(map)?;
        Ok(Self {
            reference: alias(map, "reference")?,
            debit: alias(map, "debit_ref")?,
            credit: alias(map, "credit_ref")?,
            digest,
            amount: base,
            date: Date::parse_odoo(string(map, "max_date")?)
                .ok_or_else(|| Error::validation("Supply the original allocation date."))?,
        })
    }
}

#[methods(AccountPartialReconcile, addon = "account")]
impl AccountPartialReconcile {
    /// Restore issued domestic matches that have no original full-settlement document.
    #[method]
    #[rpc(effect=write,model)]
    async fn action_restore_open_allocations(
        this: &RecordSet<AccountPartialReconcile>,
        tx: &mut Transaction,
        allocations: Vec<Value>,
    ) -> Result<Vec<i64>> {
        let records = this.as_records();
        let env = records.env();
        if !env.su() && !tx.has_group(env, "account.group_account_manager").await? {
            return Err(Error::access(
                "Only accounting managers may restore issued allocations.",
            ));
        }
        let rows = allocations
            .iter()
            .map(Issued::read)
            .collect::<Result<Vec<_>>>()?;
        if !(1..=200).contains(&rows.len())
            || rows
                .iter()
                .map(|r| r.reference)
                .collect::<BTreeSet<_>>()
                .len()
                != rows.len()
        {
            return Err(Error::validation(
                "Supply between one and 200 distinct original allocations.",
            ));
        }
        tx.savepoint(async |tx| restore(tx, records, &rows).await)
            .await
    }
}

pub(super) async fn resolve_items(
    tx: &mut Transaction,
    aliases: &[String],
) -> Result<BTreeMap<String, i64>> {
    let xml = tx
        .query(
            "SELECT e.ref, x.res_id::int8 FROM unnest($1::text[]) e(ref)
         JOIN ir_model_data x ON x.module=split_part(e.ref,'.',1)
         AND x.name=substr(e.ref,strpos(e.ref,'.')+1) AND x.model='account.move.line'
         ORDER BY x.id FOR SHARE OF x",
            &[&aliases],
        )
        .await?;
    let ids: BTreeMap<String, i64> = xml.into_iter().map(|r| (r.get(0), r.get(1))).collect();
    if ids.len() != aliases.len() || ids.values().collect::<BTreeSet<_>>().len() != ids.len() {
        return Err(Error::validation(
            "Original debit and credit aliases must resolve to distinct journal items.",
        ));
    }
    Ok(ids)
}

async fn restore(tx: &mut Transaction, records: &Records, rows: &[Issued<'_>]) -> Result<Vec<i64>> {
    let env = records.env();
    let company = env
        .company_id()?
        .ok_or_else(|| Error::access("Select the company of the original allocations."))?;
    let aliases: Vec<_> = rows
        .iter()
        .flat_map(|r| [r.debit.to_string(), r.credit.to_string()])
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let ids = resolve_items(tx, &aliases).await?;
    let selected = sorted(ids.values().copied().collect());
    let lines = env
        .records("account.move.line")?
        .browse(selected.iter().copied())?;
    authorize(tx, &lines, Operation::Write).await?;
    tx.flush().await?;
    let graph = closure(tx, &selected).await?;
    let all: Vec<_> = graph.lines.iter().copied().collect();
    env.records("account.move.line")?
        .browse(all.iter().copied())?
        .check_access(tx, Operation::Write)
        .await?;
    hold(tx, &graph).await?;
    let items = read_items(tx, &all).await?;
    if selected.iter().map(|id| &items[id]).any(|item| {
        item.company != company
            || item.parent_state != "posted"
            || item.currency != item.company_currency
    }) {
        return Err(Error::validation(
            "Original journal items must be posted domestic items of the selected company.",
        ));
    }
    let refs: Vec<_> = rows.iter().map(|r| r.reference.to_string()).collect();
    let stored = tx.query(
        "SELECT o.name, o.company_id, o.source_digest, o.original_partial_id::int8,
                p.debit_move_id::int8, p.credit_move_id::int8, p.amount, p.debit_amount_currency,
                p.credit_amount_currency, p.max_date, o.issued_full_id
         FROM account_reconcile_origin o LEFT JOIN account_partial_reconcile p ON p.id=o.original_partial_id
         WHERE o.name=ANY($1::text[])",
        &[&refs],
    ).await?;
    let prior: BTreeMap<String, _> = stored.into_iter().map(|r| (r.get(0), r)).collect();
    let existing: BTreeSet<_> = graph.edges.values().copied().collect();
    let mut pending = Vec::new();
    let mut pairs = Vec::new();
    let mut seen = BTreeSet::new();
    let mut result = BTreeMap::new();
    let mut delta: BTreeMap<i64, Decimal> = BTreeMap::new();
    for row in rows {
        let (d, c) = (ids[row.debit], ids[row.credit]);
        let (de, cr) = (&items[&d], &items[&c]);
        if d == c
            || !seen.insert((d, c))
            || row.date != de.date.max(cr.date)
            || de.account != cr.account
        {
            return Err(Error::validation(
                "Each original debit and credit pair must be distinct, share one account and match its original maximum item date.",
            ));
        }
        if let Some(r) = prior.get(row.reference) {
            if r.get::<_, Option<i64>>(10).is_some()
                || r.get::<_, i64>(1) != company
                || r.get::<_, String>(2) != row.digest
                || r.get::<_, Option<i64>>(4) != Some(d)
                || r.get::<_, Option<i64>>(5) != Some(c)
                || [6, 7, 8]
                    .iter()
                    .any(|k| r.get::<_, Option<Decimal>>(*k) != Some(row.amount))
                || r.get::<_, Option<Date>>(9) != Some(row.date)
            {
                return Err(Error::validation(
                    "The original match changed or was subsequently removed. Review the issued evidence.",
                ));
            }
            result.insert(row.reference, r.get::<_, i64>(3));
            continue;
        }
        if existing.contains(&(d, c)) || de.full.is_some() || cr.full.is_some() {
            return Err(Error::validation(
                "The selected original pair already has a match or a closed item.",
            ));
        }
        if de.residual() <= Decimal::ZERO
            || de.residual_currency() <= Decimal::ZERO
            || cr.residual() >= Decimal::ZERO
            || cr.residual_currency() >= Decimal::ZERO
        {
            return Err(Error::validation(
                "The original debit and credit must have outstanding amounts of the respective signs.",
            ));
        }
        *delta.entry(d).or_default() += row.amount;
        *delta.entry(c).or_default() -= row.amount;
        pending.push(row);
        pairs.push(Pair {
            debit: d,
            credit: c,
            amount: row.amount,
        });
    }
    if !pending.is_empty() {
        if items.values().any(|item| {
            item.company != company
                || item.parent_state != "posted"
                || item.currency != item.company_currency
        }) {
            return Err(Error::validation(
                "A new domestic allocation requires every connected journal item to be posted in the company currency.",
            ));
        }
        let seeds: Vec<_> = delta.keys().copied().collect();
        admit(tx, env, &seeds, &items, &graph).await?;
        let currency = RecId::from_real(items[&seeds[0]].company_currency)
            .ok_or_else(|| Error::invariant("Invalid company currency."))?;
        let money = erp_addon_base::money::RoundingTable::load(env, tx, &[currency]).await?;
        for row in &pending {
            if money.get(currency)?.round(row.amount)? != row.amount {
                return Err(Error::validation(
                    "An original domestic amount must fit the company's currency rounding.",
                ));
            }
        }
        for (id, amount) in &delta {
            let item = &items[id];
            let enough = |res: Decimal| {
                if *amount > Decimal::ZERO {
                    res >= *amount
                } else {
                    res <= *amount
                }
            };
            if !enough(item.residual()) || !enough(item.residual_currency()) {
                return Err(Error::validation(
                    "An original allocation would overdraw an item or reverse its sign.",
                ));
            }
        }
        let ends = insert_matches(tx, &pairs, &items).await?;
        let updated = closure(tx, &ends).await?;
        settle(tx, &updated, false).await?;
        let moves = sorted(ends.iter().map(|i| items[i].move_id).collect());
        refresh_moves(tx, &moves).await?;
        let keys: Vec<_> = pending.iter().map(|r| r.reference.to_string()).collect();
        let hashes: Vec<_> = pending.iter().map(|r| r.digest.to_string()).collect();
        let ds: Vec<_> = pairs.iter().map(|p| p.debit).collect();
        let cs: Vec<_> = pairs.iter().map(|p| p.credit).collect();
        let bound = tx.query(
            "INSERT INTO account_reconcile_origin(name, company_id, source_digest, original_partial_id,
                                                  create_uid, write_uid, create_date, write_date)
             SELECT e.ref, $5, e.digest, p.id, $6, $6, now(), now()
             FROM unnest($1::text[], $2::text[], $3::int8[], $4::int8[]) e(ref,digest,d,c)
             JOIN account_partial_reconcile p ON p.debit_move_id=e.d AND p.credit_move_id=e.c
             RETURNING name, original_partial_id::int8",
            &[&keys, &hashes, &ds, &cs, &company, &env.uid()],
        ).await?;
        if bound.len() != pending.len() {
            return Err(Error::invariant(
                "Each original allocation must bind exactly one native match.",
            ));
        }
        let new: BTreeMap<String, i64> = bound.into_iter().map(|r| (r.get(0), r.get(1))).collect();
        for row in pending {
            result.insert(row.reference, new[row.reference]);
        }
        invalidate(tx).await?;
    }
    Ok(rows.iter().map(|r| result[r.reference]).collect())
}
