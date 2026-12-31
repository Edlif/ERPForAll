// SPDX-License-Identifier: MIT OR Apache-2.0
//! Today's payment intentions, separately from every posted aging line.
//! A draft has no allocation to an invoice. Its only keys are partner and original currency.

use super::*;
use erp_addon_reporting::options::Preset;
use erp_sdk::FieldOp;
use std::collections::BTreeSet;

pub(super) const COLUMN: &str = "draft_payments";
const PAYMENT: &str = "account.payment";

async fn readable(cx: &mut ReportCx<'_>) -> Result<bool> {
    let (env, tx) = cx.parts();
    if env.principal().scope().is_some_and(|scope| {
        [PAYMENT, "res.partner", "res.currency"]
            .iter()
            .any(|model| !scope.models().allows(model))
    }) || !env
        .records(PAYMENT)?
        .has_access(tx, Operation::Read)
        .await?
    {
        return Ok(false);
    }
    for field in [
        "company_id",
        "state",
        "payment_type",
        "partner_type",
        "partner_id",
        "currency_id",
        "move_id",
        "amount",
    ] {
        if !tx
            .has_field_access(env, PAYMENT, field, FieldOp::Read)
            .await?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Resolve the same optional column for the screen, page reads, drills and both exports.
/// A date change drops the option. Never reconstruct a prior draft state from live payments.
pub(crate) async fn configure(
    cx: &mut ReportCx<'_>,
    report: &mut ReportDef,
    options: &mut Options,
    filters: Option<&mut Json>,
) -> Result<()> {
    let requested = match options.provider.remove(COLUMN) {
        Some(Json::Bool(enabled)) => enabled,
        None => false,
        _ => return Err(invalid("The draft_payments option must be a boolean.")),
    };
    let today = matches!(options.preset, Preset::Today | Preset::Custom)
        && options.period.to == cx.env().context_today()?;
    let applicable = today && options.companies.len() == 1;
    let has_column = report
        .columns
        .iter()
        .any(|c| c.label == COLUMN && c.kind == CellKind::Monetary);
    if applicable && (requested || filters.is_some()) {
        let available = has_column && readable(cx).await?;
        if requested && !available {
            return Err(Error::access(
                "Draft payment planning is unavailable for this report.",
            ));
        }
        if available && let Some(bar) = filters {
            bar[COLUMN] = Json::Bool(true);
        }
    }
    if requested && applicable {
        options.extensions.insert(COLUMN.into(), Json::Bool(true));
    } else {
        report.columns.retain(|c| c.label != COLUMN);
    }
    Ok(())
}

fn eligible(company: i64, payable: bool) -> Result<Domain> {
    let (direction, kind) = if payable {
        ("outbound", "supplier")
    } else {
        ("inbound", "customer")
    };
    cond(json!([
        ["company_id", "=", company],
        ["state", "=", "draft"],
        ["move_id", "=", false],
        ["payment_type", "=", direction],
        ["partner_type", "=", kind],
        ["partner_id", "!=", false],
        ["amount", ">", 0]
    ]))
}

fn key_id(key: &GroupValue) -> Result<i64> {
    match key {
        GroupValue::Int(id) if *id > 0 => Ok(*id),
        _ => key.record_id().map(|id| id.get()).ok_or_else(|| {
            Error::invariant("A draft payment group needs a partner and a currency.")
        }),
    }
}

pub(super) async fn append(
    scope: &Scope<'_>,
    cx: &mut ReportCx<'_>,
    lines: &mut Vec<Line>,
) -> Result<()> {
    let columns = &scope.report.columns;
    let Some(index) = columns.iter().position(|c| c.label == COLUMN) else {
        return Ok(());
    };
    let limit = cx.bounds().max_screen_lines;
    let grouped = cx
        .env()
        .records(PAYMENT)?
        ._read_group(
            cx.tx(),
            ReadGroup::new(eligible(scope.company, scope.negate)?)
                .groupby(["currency_id", "partner_id"])
                .aggregates(["amount:sum"])
                .limit(limit as u64 + 1),
        )
        .await?;
    if grouped.len() > limit {
        return Err(invalid(
            "Too many draft payment groups (reporting.max_screen_lines).",
        ));
    }
    let mut amounts = BTreeMap::<i64, Vec<(i64, Decimal)>>::new();
    let mut partners = BTreeSet::new();
    for row in grouped.rows() {
        let [currency, partner, amount] = row.as_slice() else {
            return Err(Error::invariant("Incomplete draft payment group."));
        };
        let amount = match amount {
            GroupValue::Decimal(n) => *n,
            GroupValue::Int(n) => Decimal::from(*n),
            _ => return Err(Error::invariant("Missing draft payment amount.")),
        };
        let partner = key_id(partner)?;
        partners.insert(partner);
        amounts
            .entry(key_id(currency)?)
            .or_default()
            .push((partner, amount));
    }
    let names = partner_names(cx, partners.into_iter().collect(), &scope.report.name).await?;
    if names.is_empty() {
        return Ok(());
    }
    let currencies = cx
        .env()
        .records("res.currency")?
        .browse(amounts.keys().copied())?
        .read_rows(cx.tx(), &["id", "name", "decimal_places"], Load::Raw)
        .await?;
    for row in currencies.iter().map(Value::Row) {
        let currency = int_of(&row, "id", "the draft currency")?;
        let code = text_of(&row, "name", "the draft currency")?;
        let scale = u32::try_from(int_of(&row, "decimal_places", "the draft currency")?)
            .map_err(|_| invalid("The draft currency precision is invalid."))?;
        let mut group = amounts
            .remove(&currency)
            .ok_or_else(|| Error::invariant("Unexpected draft currency."))?;
        group.retain(|(id, _)| names.contains_key(id));
        if group.is_empty() {
            continue;
        }
        group.sort_by_key(|(pid, _)| (&names[pid], *pid));
        let cells = |amount, drillable| {
            let mut cells = vec![ReportCell::empty(); columns.len()];
            cells[index] =
                ReportCell::monetary(Some(amount), scale, Some(currency)).with_drillable(drillable);
            cells
        };
        let total = group.iter().try_fold(Decimal::ZERO, |sum, (_, amount)| {
            sum.checked_add(*amount)
                .ok_or_else(|| invalid("The draft payment total exceeds the supported range."))
        })?;
        let group_id = LineId::root(scope.report.id).child(Segment::group(
            "currency_id",
            "res.currency",
            &currency.to_string(),
        ));
        lines.push(Line::new(
            group_id.clone(),
            format!("Unposted, unallocated drafts · {code} total"),
            LineKind::Section,
            cells(total, false),
        ));
        for (pid, amount) in group {
            lines.push(Line::new(
                group_id.child(Segment::group(
                    "partner_id",
                    "res.partner",
                    &pid.to_string(),
                )),
                format!("{} · {code}", names[&pid]),
                LineKind::Detail,
                cells(amount, true),
            ));
        }
    }
    if !amounts.is_empty() {
        return Err(Error::access("A draft payment currency is unavailable."));
    }
    Ok(())
}

/// The payment drill has a different path and target from every aging drill.
pub(super) fn locate(
    report: &ReportDef,
    id: &LineId,
    target: &DrillTarget,
) -> Result<Option<(i64, i64)>> {
    let [_, currency, partner] = id.segments() else {
        return Ok(None);
    };
    if !matches!(currency.kind(), SegmentKind::Group(f) if f == "currency_id") {
        return Ok(None);
    }
    let bad = || invalid("This is not an available draft payment cell.");
    if id.report() != report.id
        || currency.model() != "res.currency"
        || !matches!(partner.kind(), SegmentKind::Group(f) if f == "partner_id")
        || partner.model() != "res.partner"
        || !matches!(target, DrillTarget::Cell(index) if report.columns.get(*index).is_some_and(|c| c.label == COLUMN))
    {
        return Err(bad());
    }
    let positive = |s: &Segment| {
        s.value()
            .parse::<i64>()
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(bad)
    };
    Ok(Some((positive(currency)?, positive(partner)?)))
}

pub(super) async fn drill(
    aged: &Aged,
    cx: &mut ReportCx<'_>,
    options: &Options,
    (currency, partner): (i64, i64),
) -> Result<Json> {
    let [company] = options.companies.as_slice() else {
        return Err(invalid("Select one company to see draft payments."));
    };
    let domain = eligible(*company, aged.negate)?
        & cond(json!([
            ["partner_id", "=", partner],
            ["currency_id", "=", currency]
        ]))?;
    let (env, tx) = cx.parts();
    for (model, id) in [("res.partner", partner), ("res.currency", currency)] {
        env.records(model)?
            .browse([id])?
            .check_access(tx, Operation::Read)
            .await?;
    }
    if env
        .records(PAYMENT)?
        .search_count(tx, &domain, Some(1))
        .await?
        == 0
    {
        return Err(invalid(
            "These drafts are no longer available. Refresh the report.",
        ));
    }
    Ok(json!({
        "type": "ir.actions.act_window", "name": "Unposted draft payments",
        "res_model": PAYMENT, "target": "current", "views": [[false, "list"], [false, "form"]],
        "domain": domain.to_json()?, "context": {}
    }))
}
