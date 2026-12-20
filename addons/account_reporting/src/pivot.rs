// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pivot and graph views call the grouped ORM endpoint outside the dynamic report runtime.
//!
//! The four monetary measures of the invoice pivot and graph are company-currency amounts of the
//! posted documents in each group, so a group never adds document amounts of different
//! currencies. The shipped grouped read still gives the groups and the counts. It also returns,
//! for each group, the ids of its moves (`id:recordset`); those ids select the journal items and
//! open items that give the company totals, which replace the monetary cells.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use erp_sdk::domain::{DomainKind, Operator, Value as Operand};
use erp_sdk::serde_json::json;
use erp_sdk::{Load, Super, prelude::*, web::FormattedReadGroupingSets};

erp_sdk::model_ref!(Invoice = "account.move");

/// The monetary measures, replaced with company-currency amounts.
const MONETARY: [&str; 4] = [
    "amount_untaxed:sum",
    "amount_tax:sum",
    "amount_total:sum",
    "amount_residual:sum",
];

/// The aggregate that returns the move ids of each group, as an array (the key the grouped read
/// returns it under).
const MOVE_IDS: &str = "id:array_agg";

/// Company-currency totals of one document (or one group of documents).
#[derive(Default, Clone, Copy)]
struct Totals {
    untaxed: Decimal,
    tax: Decimal,
    residual: Decimal,
}

impl Totals {
    fn add(&mut self, other: Totals) -> Result<()> {
        self.untaxed = checked(self.untaxed, other.untaxed)?;
        self.tax = checked(self.tax, other.tax)?;
        self.residual = checked(self.residual, other.residual)?;
        Ok(())
    }

    /// The cells in the order of [`MONETARY`]: untaxed, tax, total (untaxed plus tax) and residual.
    fn cells(self) -> Result<[Decimal; 4]> {
        Ok([
            self.untaxed,
            self.tax,
            checked(self.untaxed, self.tax)?,
            self.residual,
        ])
    }
}

fn checked(a: Decimal, b: Decimal) -> Result<Decimal> {
    a.checked_add(b)
        .ok_or_else(|| Error::validation("A pivot total exceeds the range of amounts."))
}

fn record_id(value: &GroupValue) -> Result<i64> {
    match value {
        GroupValue::Int(id) => Ok(*id),
        other => other
            .record_id()
            .map(|id| id.get())
            .ok_or_else(|| Error::invariant(format!("a record id is {other:?}"))),
    }
}

fn amount(value: &GroupValue) -> Result<Decimal> {
    match value {
        GroupValue::Null | GroupValue::False => Ok(Decimal::ZERO),
        GroupValue::Decimal(d) => Ok(*d),
        GroupValue::Int(n) => Ok(Decimal::from(*n)),
        other => Err(Error::invariant(format!("an amount is {other:?}"))),
    }
}

fn int_field(row: &Value, field: &str) -> Result<i64> {
    let dict = row
        .dict()
        .ok_or_else(|| Error::internal("a row is not a batch handle."))?;
    match dict.get(field)? {
        Value::Int(n) => Ok(n),
        other => Err(Error::internal(format!(
            "{field} is not an integer: {other:?}"
        ))),
    }
}

fn decimal_field(row: &Value, field: &str) -> Result<Decimal> {
    let dict = row
        .dict()
        .ok_or_else(|| Error::internal("a row is not a batch handle."))?;
    match dict.get(field)? {
        Value::Decimal(d) => Ok(d),
        Value::Int(n) => Ok(Decimal::from(n)),
        Value::False => Ok(Decimal::ZERO),
        other => Err(Error::internal(format!(
            "{field} is not an amount: {other:?}"
        ))),
    }
}

fn text_field(row: &Value, field: &str) -> Result<String> {
    let dict = row
        .dict()
        .ok_or_else(|| Error::internal("a row is not a batch handle."))?;
    match dict.get(field)? {
        Value::Str(text) => Ok(text.to_string()),
        other => Err(Error::internal(format!("{field} is not text: {other:?}"))),
    }
}

/// The key of a grouped row: its grouping values in grouping order. A many2one is keyed by its
/// record id (its display name is not a stable key), any other value by its own value.
fn group_key(row: &Value, groupby: &[String]) -> Result<Vec<String>> {
    let Value::Map(map) = row else {
        return Err(Error::invariant("a grouped row is not a dictionary"));
    };
    groupby
        .iter()
        .map(|spec| match map.get(spec) {
            Some(Value::List(parts)) => Ok(format!("{:?}", parts.first())),
            Some(value) => Ok(format!("{value:?}")),
            None => Err(Error::invariant(format!("a grouped row has no {spec}"))),
        })
        .collect()
}

/// The move ids of each group of one grouping set, keyed by the group's values.
fn moves_by_key(rows: &[Value], groupby: &[String]) -> Result<BTreeMap<Vec<String>, Vec<i64>>> {
    let mut out = BTreeMap::new();
    for row in rows {
        let Value::Map(map) = row else {
            return Err(Error::invariant("a grouped row is not a dictionary"));
        };
        let ids = match map.get(MOVE_IDS) {
            Some(Value::List(items)) => items
                .iter()
                .map(|item| match item {
                    Value::Int(id) => Ok(*id),
                    other => Err(Error::invariant(format!("a move id is {other:?}"))),
                })
                .collect::<Result<Vec<_>>>()?,
            other => {
                return Err(Error::invariant(format!(
                    "the move ids of a group are {other:?}"
                )));
            }
        };
        if out.insert(group_key(row, groupby)?, ids).is_some() {
            return Err(Error::invariant("two grouped rows share one key"));
        }
    }
    Ok(out)
}

/// The sign of each move as an invoice reads: `direction_sign`, -1 for a customer invoice or a
/// vendor credit note.
async fn move_signs(
    env: &Env,
    tx: &mut Transaction,
    moves: &[i64],
) -> Result<BTreeMap<i64, Decimal>> {
    let rows = env
        .records("account.move")?
        .browse(moves.iter().copied())?
        .read_rows(tx, &["id", "move_type"], Load::Raw)
        .await?;
    let mut out = BTreeMap::new();
    for row in rows.iter().map(Value::Row) {
        let move_type = text_field(&row, "move_type")?;
        out.insert(
            int_field(&row, "id")?,
            erp_addon_account::invoice::direction_sign(&move_type),
        );
    }
    Ok(out)
}

/// Company-currency totals of every move in `moves`. Untaxed and tax are the sums of the posted
/// product and tax journal items' balances, signed as the invoice reads. The residual is the sum
/// of the company residual of each posted `payment_term` item, the lines the ledger's receivable
/// and the follow-up read as due: zero when the item is fully reconciled
/// (`full_reconcile_id` set), else `COALESCE(open_item.amount_residual, balance)`, the rule of
/// `account.followup` and `journal/dashboard/installments`. A move with no posted items has zero
/// totals.
async fn move_totals(
    env: &Env,
    tx: &mut Transaction,
    moves: &[i64],
) -> Result<BTreeMap<i64, Totals>> {
    let mut out: BTreeMap<i64, Totals> = moves.iter().map(|m| (*m, Totals::default())).collect();
    if moves.is_empty() {
        return Ok(out);
    }
    let signs = move_signs(env, tx, moves).await?;
    let items = env
        .records("account.move.line")?
        ._read_group(
            tx,
            ReadGroup::new(Domain::from_json(&json!([
                ["move_id", "in", moves],
                ["parent_state", "=", "posted"],
                ["display_type", "in", ["product", "tax"]]
            ]))?)
            .groupby(["move_id", "display_type"])
            .aggregates(["balance:sum"]),
        )
        .await?;
    for row in items.rows() {
        let [move_id, display, balance] = row.as_slice() else {
            return Err(Error::invariant("unexpected journal item grouping"));
        };
        let move_id = record_id(move_id)?;
        let sign = *signs
            .get(&move_id)
            .ok_or_else(|| Error::invariant(format!("move {move_id} has no sign")))?;
        let signed = sign * amount(balance)?;
        let total = out
            .get_mut(&move_id)
            .ok_or_else(|| Error::invariant(format!("move {move_id} was not requested")))?;
        match display {
            GroupValue::Str(kind) if kind.as_ref() == "product" => {
                total.untaxed = checked(total.untaxed, signed)?;
            }
            GroupValue::Str(kind) if kind.as_ref() == "tax" => {
                total.tax = checked(total.tax, signed)?;
            }
            other => return Err(Error::invariant(format!("a display type is {other:?}"))),
        }
    }
    let lines = env
        .records("account.move.line")?
        .search(
            tx,
            &Domain::from_json(&json!([
                ["move_id", "in", moves],
                ["parent_state", "=", "posted"],
                ["display_type", "=", "payment_term"]
            ]))?,
        )
        .await?
        .read_rows(
            tx,
            &["id", "move_id", "balance", "full_reconcile_id"],
            Load::Raw,
        )
        .await?;
    let open = env
        .records("account.open.item")?
        ._read_group(
            tx,
            ReadGroup::new(Domain::from_json(&json!([[
                "line_id.move_id",
                "in",
                moves
            ]]))?)
            .groupby(["line_id"])
            .aggregates(["amount_residual:sum"]),
        )
        .await?;
    let mut open_residual = BTreeMap::new();
    for row in open.rows() {
        let [line, residual] = row.as_slice() else {
            return Err(Error::invariant("unexpected open item grouping"));
        };
        open_residual.insert(record_id(line)?, amount(residual)?);
    }
    for row in lines.iter().map(Value::Row) {
        let line = int_field(&row, "id")?;
        let move_id = int_field(&row, "move_id")?;
        let settled = match row.dict().map(|d| d.get("full_reconcile_id")) {
            Some(Ok(Value::False)) => false,
            Some(Ok(Value::Int(_))) => true,
            _ => {
                return Err(Error::internal(
                    "a journal item has no reconciliation field.",
                ));
            }
        };
        let residual = if settled {
            Decimal::ZERO
        } else if let Some(residual) = open_residual.get(&line) {
            *residual
        } else {
            decimal_field(&row, "balance")?
        };
        let total = out
            .get_mut(&move_id)
            .ok_or_else(|| Error::invariant(format!("move {move_id} was not requested")))?;
        total.residual = checked(total.residual, residual)?;
    }
    // The header `amount_residual` is the absolute remaining amount (`reconcile/apply.rs`), so
    // the residual is the absolute value of each move's sum, whatever the move type.
    for total in out.values_mut() {
        total.residual = total.residual.abs();
    }
    Ok(out)
}

// Only the posted invoice pivot and graph are covered by htap_invoice_groups.
// Leave other account.move groupings and custom filters on the ordinary route.
fn covered(args: &FormattedReadGroupingSets) -> bool {
    let DomainKind::And(terms) = args.domain.kind() else {
        return false;
    };
    if terms.len() != 2 {
        return false;
    }
    let mut posted = false;
    let mut invoices = false;
    for term in terms {
        let DomainKind::Condition(c) = term.kind() else {
            return false;
        };
        match (c.field_expr(), c.operator(), c.value()) {
            ("state", Operator::Eq, Operand::Str(state)) => posted = state == "posted",
            ("move_type", Operator::In, Operand::List(types)) => {
                invoices = !types.is_empty() && types.iter().all(|t| {
                    matches!(t, Operand::Str(name) if erp_addon_account::invoice::is_invoice(name))
                });
            }
            _ => return false,
        }
    }
    posted
        && invoices
        && args
            .grouping_sets
            .iter()
            .flatten()
            .all(|column| matches!(column.as_str(), "move_type" | "partner_id"))
        && args.aggregates.iter().all(|measure| {
            matches!(
                measure.as_str(),
                "amount_untaxed:sum"
                    | "amount_tax:sum"
                    | "amount_total:sum"
                    | "amount_residual:sum"
                    | "__count"
            )
        })
}

/// Whether the company-currency override applies to the request. It needs two top-level AND
/// terms: `state = posted` (every selected document is posted) and a `move_type` restriction to
/// invoice types only (`in` a list of invoice types, or `=` one of them). Posted entries and
/// payments have no product, tax or payment-term items, so they stay on the shipped read. Any
/// other request (a draft pivot, a missing or wider `move_type`) is returned untouched, with no
/// extra reads and no projection use, which the HTAP route pins. Extra filters are allowed.
fn company_scope(args: &FormattedReadGroupingSets) -> bool {
    let DomainKind::And(terms) = args.domain.kind() else {
        return false;
    };
    let mut posted = false;
    let mut invoices = false;
    for term in terms {
        let DomainKind::Condition(c) = term.kind() else {
            continue;
        };
        match (c.field_expr(), c.operator(), c.value()) {
            ("state", Operator::Eq, Operand::Str(state)) if state == "posted" => posted = true,
            ("move_type", Operator::Eq, Operand::Str(name)) => {
                invoices |= erp_addon_account::invoice::is_invoice(name);
            }
            ("move_type", Operator::In, Operand::List(types)) => {
                invoices |= !types.is_empty()
                    && types.iter().all(|t| {
                        matches!(t, Operand::Str(name) if erp_addon_account::invoice::is_invoice(name))
                    });
            }
            _ => {}
        }
    }
    posted && invoices
}

#[methods(Invoice, addon = "account_reporting")]
impl Invoice {
    #[method(override)]
    async fn formatted_read_grouping_sets(
        this: &RecordSet<Invoice>,
        tx: &mut Transaction,
        args: FormattedReadGroupingSets,
        sup: Super,
    ) -> Result<Vec<Vec<Value>>> {
        // Routing stays as shipped: a covered request reads the projection whatever it asks for.
        // Only the company-currency override depends on the monetary aggregates and the scope.
        let monetary = args
            .aggregates
            .iter()
            .any(|m| MONETARY.contains(&m.as_str()));
        let company = monetary && company_scope(&args);
        if covered(&args) {
            return erp_addon_reporting::storage::read(this.env(), tx, async |tx| {
                if company {
                    company_sets(this.env(), tx, &args, sup, this).await
                } else {
                    sup.call(tx, this.as_records(), (args,)).await
                }
            })
            .await;
        }
        if company {
            return company_sets(this.env(), tx, &args, sup, this).await;
        }
        sup.call(tx, this.as_records(), (args,)).await
    }
}

/// The grouped read with its monetary cells in company currency. The shipped read gives the
/// groups and the counts; the move ids of each group (one extra `id:array_agg`) select the
/// company totals of its documents. A native group with no mapping row is an error, never a
/// document-currency number.
///
/// Per-company assumption: the totals sum the raw company `balance` of the move lines (and the
/// raw open-item residuals), so one request must span one company currency. A multi-company
/// request whose companies use different currencies would add amounts in different units; the
/// shipped `account.move` read has no company-currency measure to convert with, so this is not
/// guarded here. Cost: the move ids are passed in `in` lists, O(documents in the request) ids
/// per read, and two extra reads (lines and open items) per request.
async fn company_sets(
    env: &Env,
    tx: &mut Transaction,
    args: &FormattedReadGroupingSets,
    sup: Super<(FormattedReadGroupingSets,), Vec<Vec<Value>>>,
    this: &RecordSet<Invoice>,
) -> Result<Vec<Vec<Value>>> {
    let mut aggregates = args.aggregates.clone();
    aggregates.push(MOVE_IDS.to_owned());
    let widened = FormattedReadGroupingSets {
        aggregates,
        ..args.clone()
    };
    let mut sets = sup.call(tx, this.as_records(), (widened,)).await?;
    if sets.len() != args.grouping_sets.len() {
        return Err(Error::invariant(
            "the grouped read returned another number of grouping sets",
        ));
    }
    let mut per_set = Vec::with_capacity(sets.len());
    let mut moves = BTreeSet::new();
    for (set, rows) in args.grouping_sets.iter().zip(&sets) {
        let by_key = moves_by_key(rows, set)?;
        moves.extend(by_key.values().flatten().copied());
        per_set.push(by_key);
    }
    let moves: Vec<i64> = moves.into_iter().collect();
    let totals = move_totals(env, tx, &moves).await?;
    for ((set, rows), by_key) in args.grouping_sets.iter().zip(&mut sets).zip(&per_set) {
        for row in rows.iter_mut() {
            let key = group_key(row, set)?;
            let group = by_key
                .get(&key)
                .ok_or_else(|| Error::invariant(format!("no move ids for the group {key:?}")))?;
            let mut sum = Totals::default();
            for id in group {
                let total = totals
                    .get(id)
                    .ok_or_else(|| Error::invariant(format!("move {id} has no totals")))?;
                sum.add(*total)?;
            }
            let Value::Map(map) = &mut *row else {
                return Err(Error::invariant("a grouped row is not a dictionary"));
            };
            let map = Arc::make_mut(map);
            map.shift_remove(MOVE_IDS);
            let cells = sum.cells()?;
            for (name, value) in MONETARY.iter().zip(cells) {
                if args.aggregates.iter().any(|a| a == name) {
                    map.insert((*name).to_owned(), Value::Decimal(value));
                }
            }
        }
    }
    Ok(sets)
}
