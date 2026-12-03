// SPDX-License-Identifier: MIT OR Apache-2.0
//! Attribute immutable imported time to a closed sales line. Operational releases bill new work.
use crate::SaleLine;
use erp_sdk::{
    Command, Operation, ValueMap,
    prelude::*,
    serde_json::{Value as Json, json},
};
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

erp_sdk::model_ref!(TimeHistory = "hr.timesheet.history");
const METHOD: &str = "historical_timesheet";
const MODEL: &str = "sale.timesheet.history.delivery";

#[extend(TimeHistory, addon = "sale_timesheet")]
struct SaleTimeSource {
    /// Qualified import ID of the original sales line, recorded with the time entry.
    #[field(char, index, copy = false, groups = "hr.group_hr_manager")]
    source_sale_line: Option<Arc<str>>,
}

#[extend(SaleLine, addon = "sale_timesheet")]
struct HistoricalDeliveryLine {
    #[field(selection, selection_add = [("historical_timesheet", "Historical Timesheets")], ondelete = [("historical_timesheet", "set default")])]
    qty_delivered_method: Option<Arc<str>>,
    #[field(
        one2many,
        comodel = "sale.timesheet.history.delivery",
        inverse_name = "sale_line_id",
        readonly = true,
        copy = false,
        groups = "hr.group_hr_manager"
    )]
    historical_delivery_ids: Vec<RecId>,
}

#[model(name = "sale.timesheet.history.delivery", description = "Historical Timesheet Delivery",
    rec_name = "source_sale_line", company_access = direct(field = "company_id", branch = "exact", empty = "deny"),
    constraints = [
        ("_line_uniq", "UNIQUE(sale_line_id)", "This sales line already has a historical delivery."),
        ("_source_uniq", "UNIQUE(company_id,source_system,source_sale_line)", "This original delivery has already been attributed.")
    ])]
struct Delivery {
    #[field(many2one, comodel = "res.company", required, ondelete = "restrict")]
    company_id: Option<RecId>,
    #[field(many2one, comodel = "sale.order.line", required, ondelete = "restrict")]
    sale_line_id: Option<RecId>,
    #[field(many2one, comodel = "project.project", required, ondelete = "restrict")]
    project_id: Option<RecId>,
    #[field(char, required)]
    source_system: Option<Arc<str>>,
    #[field(char, required)]
    source_sale_line: Option<Arc<str>>,
    #[field(char, required)]
    source_digest: Option<Arc<str>>,
    #[field(float, required, digits = 0)]
    hours: Decimal,
    #[field(float, required, digits = 0)]
    quantity: Decimal,
    #[field(float, required, digits = 0)]
    invoiced: Decimal,
    #[field(
        many2many,
        comodel = "account.move.line",
        relation = "sale_history_delivery_invoice_rel",
        column1 = "delivery_id",
        column2 = "item_id",
        ondelete = "restrict",
        groups = "account.group_account_user"
    )]
    invoice_item_ids: Vec<RecId>,
    /// Original time-level invoice references and their verified native import identifiers.
    #[field(json, groups = "account.group_account_user")]
    time_invoice_refs: Option<Json>,
    #[field(many2one, comodel = "uom.uom", required, ondelete = "restrict")]
    uom_id: Option<RecId>,
    #[field(
        many2many,
        comodel = "hr.timesheet.history",
        relation = "sale_history_delivery_time_rel",
        column1 = "delivery_id",
        column2 = "time_id",
        ondelete = "restrict",
        groups = "hr.group_hr_manager"
    )]
    history_ids: Vec<RecId>,
}

fn text<'a>(m: &'a ValueMap, k: &str) -> Result<&'a str> {
    match m.get(k) {
        Some(Value::Str(s)) if !s.is_empty() => Ok(s),
        _ => Err(Error::validation(format!(
            "Historical delivery requires {k}."
        ))),
    }
}

fn id(m: &ValueMap, k: &str) -> Result<i64> {
    match m.get(k) {
        Some(Value::Int(n)) if *n > 0 => Ok(*n),
        _ => Err(Error::validation(format!(
            "Historical delivery requires a positive {k}."
        ))),
    }
}

fn decimal(m: &ValueMap, k: &str) -> Result<Decimal> {
    Decimal::from_str(text(m, k)?)
        .map_err(|_| Error::validation(format!("Invalid exact amount for {k}.")))
}

fn source_times(m: &ValueMap) -> Result<BTreeSet<&str>> {
    let Some(Value::List(items)) = m.get("source_time_keys") else {
        return Err(Error::validation("Supply every original time entry key."));
    };
    let mut keys = BTreeSet::new();
    for item in items.iter() {
        let Value::Str(key) = item else {
            return Err(Error::validation("Time entry keys must be strings."));
        };
        if key.is_empty() || !keys.insert(key.as_ref()) {
            return Err(Error::validation(
                "Time entry keys must be nonempty and distinct.",
            ));
        }
    }
    if keys.is_empty() && m.get("source_time_count") != Some(&Value::Int(0)) {
        return Err(Error::validation(
            "An empty time history requires an explicit source count of zero.",
        ));
    }
    if let Some(count) = m.get("source_time_count")
        && i64::try_from(keys.len()).ok().map(Value::Int).as_ref() != Some(count)
    {
        return Err(Error::validation(
            "The declared source count differs from the supplied time entries.",
        ));
    }
    Ok(keys)
}

fn same_scope(system: &str, reference: &str, c: i64) -> Result<Domain> {
    Ok(Domain::field("company_id")?.eq(c)
        & Domain::field("source_system")?.eq(system)
        & Domain::field("source_sale_line")?.eq(reference))
}

#[methods(Delivery, addon = "sale_timesheet")]
impl Delivery {
    #[method(override)]
    async fn write(
        this: &RecordSet<Delivery>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        let _ = (this, tx, vals, sup);
        Err(Error::validation(
            "A recorded historical delivery is immutable.",
        ))
    }

    #[method(override)]
    async fn unlink(this: &RecordSet<Delivery>, tx: &mut Transaction, sup: Super) -> Result<()> {
        let _ = (this, tx, sup);
        Err(Error::validation(
            "A recorded historical delivery is immutable.",
        ))
    }

    /// Attribute time already imported with its original sale reference. A previous invoice
    /// quantity must be independently established and the closed line must remain settled.
    #[method]
    #[rpc(effect = write, model)]
    async fn adopt_source_delivery(
        this: &RecordSet<Delivery>,
        tx: &mut Transaction,
        evidence: Value,
    ) -> Result<i64> {
        let env = this.env();
        if !env.su()
            && (!tx.has_group(env, "base.group_system").await?
                || !tx.has_group(env, "hr.group_hr_manager").await?
                || !tx.has_group(env, "sales_team.group_sale_manager").await?)
        {
            return Err(Error::access(
                "Historical time attribution requires Sales, HR and system administration rights.",
            ));
        }
        let Value::Map(data) = evidence else {
            return Err(Error::validation("Supply historical delivery evidence."));
        };
        tx.savepoint(async |tx| adopt(tx, this.as_records(), &data).await)
            .await
    }
}

/// Verify the original invoice items without exposing an unposted or inaccessible document.
async fn invoice_items(tx: &mut Transaction, line: &Records, data: &ValueMap) -> Result<Records> {
    let Some(Value::List(values)) = data.get("invoice_item_ids") else {
        return Err(Error::validation(
            "Supply the verified invoice item IDs, including an empty list when none exist.",
        ));
    };
    let mut expected = BTreeSet::new();
    for value in values.iter() {
        let Value::Int(id) = value else {
            return Err(Error::validation("Expected a positive invoice item ID."));
        };
        if *id <= 0 || !expected.insert(*id) {
            return Err(Error::validation(
                "Expected distinct positive invoice item IDs.",
            ));
        }
    }
    let rows = tx.query(
        "SELECT i.invoice_item_id,m.state FROM sale_invoice_item i JOIN account_move_line l ON l.id=i.invoice_item_id JOIN account_move m ON m.id=l.move_id WHERE i.sale_line_id=$1 AND m.state<>'cancel'",
        &[&line.int()?],
    ).await?;
    let mut actual = BTreeSet::new();
    for row in rows {
        let state: String = row.try_get(1).map_err(query_error)?;
        if state != "posted" {
            return Err(Error::validation(
                "Original sales invoice items must already be posted.",
            ));
        }
        actual.insert(row.try_get::<_, i64>(0).map_err(query_error)?);
    }
    if actual != expected {
        return Err(Error::validation(
            "The existing invoice items differ from historical source lineage.",
        ));
    }
    let items = line.env().records("account.move.line")?.browse(actual)?;
    if !items.is_empty() {
        items.check_access(tx, Operation::Read).await?;
    }
    Ok(items)
}

/// Preserve invoice references on billed time while leaving genuinely uninvoiced time empty.
async fn time_invoice_refs(
    tx: &mut Transaction,
    history: &Records,
    items: &Records,
    data: &ValueMap,
) -> Result<Cell> {
    let mut original = BTreeSet::new();
    for value in history.cells(tx, "source_invoice").await? {
        match value {
            Cell::Str(ref key) if !key.is_empty() => {
                original.insert(key.to_string());
            }
            Cell::Str(_) | Cell::Null => {}
            _ => {
                return Err(Error::invariant(
                    "Historical time has an invalid invoice reference.",
                ));
            }
        }
    }
    let evidence = match data.get("time_invoice_refs") {
        Some(Value::Map(map)) => Some(map.as_ref()),
        None if original.is_empty() => None,
        _ => {
            return Err(Error::validation(
                "Supply the original invoices referenced by the timesheets.",
            ));
        }
    };
    let mut mappings = BTreeMap::new();
    let mut used = BTreeSet::new();
    let posted: BTreeSet<_> = items
        .related(tx, "move_id")
        .await?
        .ids()
        .into_iter()
        .collect();
    for (source_key, value) in evidence.into_iter().flatten() {
        let Value::Map(link) = value else {
            return Err(Error::validation("Invalid time-to-invoice identity."));
        };
        let invoice = id(link, "invoice_id")?;
        if !original.contains(source_key) || !posted.contains(&invoice) || !used.insert(invoice) {
            return Err(Error::validation(
                "The original timesheet invoice does not match its posted sales invoice.",
            ));
        }
        let alias = text(link, "external_id")?;
        verify_import_id(tx, "account.move", invoice, alias).await?;
        mappings.insert(
            source_key,
            json!({"invoice_id": invoice, "external_id": alias}),
        );
    }
    if mappings.len() != original.len() {
        return Err(Error::validation(
            "The timesheet invoice evidence is incomplete.",
        ));
    }
    if mappings.is_empty() {
        Ok(Cell::Null)
    } else {
        Ok(Cell::Json(Arc::new(json!(mappings))))
    }
}

async fn verify_import_id(
    tx: &mut Transaction,
    model: &str,
    target_id: i64,
    key: &str,
) -> Result<()> {
    let (namespace, alias) = key
        .split_once('.')
        .filter(|(namespace, name)| *namespace == "__import__" && !name.is_empty())
        .ok_or_else(|| {
            Error::validation("Supply the qualified import ID of the original sales record.")
        })?;
    let found = tx
        .query(
            "SELECT 1 FROM ir_model_data WHERE module=$1 AND name=$2 AND model=$3 AND res_id=$4",
            &[&namespace, &alias, &model, &target_id],
        )
        .await?;
    if found.is_empty() {
        return Err(Error::validation(
            "The imported sales identity does not match the selected record.",
        ));
    }
    Ok(())
}

async fn commercial_customer(tx: &mut Transaction, customer: &Records) -> Result<i64> {
    let commercial = customer.related(tx, "commercial_partner_id").await?;
    if commercial.is_empty() {
        customer.int()
    } else {
        commercial.int()
    }
}

async fn verify_order(
    tx: &mut Transaction,
    line: &Records,
    project: &Records,
    c: i64,
    order_key: &str,
    line_key: &str,
) -> Result<()> {
    project.check_access(tx, Operation::Read).await?;
    line.check_access(tx, Operation::Write).await?;
    let order = line.related(tx, "order_id").await?;
    order.check_access(tx, Operation::Write).await?;
    order.lock_for_update(tx, true).await?;
    line.lock_for_update(tx, true).await?;
    verify_import_id(tx, "sale.order", order.int()?, order_key).await?;
    verify_import_id(tx, "sale.order.line", line.int()?, line_key).await?;
    if !line.related(tx, "timesheet_release_ids").await?.is_empty() {
        return Err(Error::validation(
            "The original sales line already bills operational time.",
        ));
    }
    let customer = project.related(tx, "partner_id").await?;
    let buyer = order.related(tx, "partner_id").await?;
    if order.cell(tx, "company_id").await? != Cell::Id(c)
        || project.cell(tx, "company_id").await? != Cell::Id(c)
        || commercial_customer(tx, &customer).await? != commercial_customer(tx, &buyer).await?
        || order.cell(tx, "state").await? != Cell::Str("sale".into())
        || order.cell(tx, "locked").await? != Cell::Bool(true)
        || line
            .related(tx, "product_id")
            .await?
            .cell(tx, "type")
            .await?
            != Cell::Str("service".into())
    {
        return Err(Error::validation(
            "The closed service sale, project and customer must belong to the same company and customer.",
        ));
    }
    Ok(())
}

async fn original_times(
    tx: &mut Transaction,
    env: &Env,
    scope: &Domain,
    expected: &BTreeSet<&str>,
    project_id: i64,
) -> Result<Records> {
    let history = env
        .records("hr.timesheet.history")?
        .search(tx, scope)
        .await?;
    history.check_access(tx, Operation::Read).await?;
    let all = env
        .sudo(true)
        .records("hr.timesheet.history")?
        .search(tx, scope)
        .await?;
    if history.ids().into_iter().collect::<BTreeSet<_>>() != all.ids().into_iter().collect() {
        return Err(Error::access(
            "The complete historical time attribution must be readable.",
        ));
    }
    let keys = history.cells(tx, "source_key").await?;
    if expected.len() != keys.len()
        || keys
            .iter()
            .any(|k| !matches!(k,Cell::Str(s) if expected.contains(s.as_ref())))
        || history
            .cells(tx, "project_id")
            .await?
            .iter()
            .any(|p| p != &Cell::Id(project_id))
    {
        return Err(Error::validation(
            "Original time membership or project differs.",
        ));
    }
    Ok(history)
}

async fn history_hours(tx: &mut Transaction, history: &Records) -> Result<Decimal> {
    let mut hours = Decimal::ZERO;
    for value in history.cells(tx, "hours").await? {
        let Cell::Decimal(v) = value else {
            return Err(Error::invariant("Historical time has no exact hours."));
        };
        hours = hours
            .checked_add(v)
            .ok_or_else(|| Error::validation("The historical hours exceed decimal capacity."))?;
    }
    Ok(hours)
}

async fn converted_hours(tx: &mut Transaction, uom: &Records, hours: Decimal) -> Result<Value> {
    let hour_rows=tx.query("SELECT res_id::bigint FROM ir_model_data WHERE module='uom' AND name='product_uom_hour' AND model='uom.uom'",&[]).await?;
    let [hour] = hour_rows.as_slice() else {
        return Err(Error::invariant("The Hours unit is missing."));
    };
    let hour_id: i64 = hour
        .try_get(0)
        .map_err(|e| Error::db("Cannot read the Hours unit.").with_source(e))?;
    uom.env()
        .records("uom.uom")?
        .browse([hour_id])?
        .call(
            tx,
            "convert",
            (hours.to_string(), uom.int()?, false, "HALF-UP".to_owned()),
        )
        .await
}

async fn adopt(tx: &mut Transaction, records: &Records, data: &ValueMap) -> Result<i64> {
    let env = records.env();
    let c = id(data, "company_id")?;
    if env.company_id()? != Some(c) {
        return Err(Error::access(
            "Select the company of the original delivery.",
        ));
    }
    let digest = text(data, "source_digest")?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::validation(
            "Supply the SHA-256 of the original time attribution.",
        ));
    }
    let system = text(data, "source_system")?;
    let reference = text(data, "source_sale_line")?;
    let expected = source_times(data)?;
    let line = env
        .records("sale.order.line")?
        .browse([id(data, "sale_line_id")?])?;
    let project = env
        .records("project.project")?
        .browse([id(data, "project_id")?])?;
    verify_order(
        tx,
        &line,
        &project,
        c,
        text(data, "order_external_id")?,
        reference,
    )
    .await?;
    let scope = same_scope(system, reference, c)?;
    let history = original_times(tx, env, &scope, &expected, project.int()?).await?;
    let hours = history_hours(tx, &history).await?;
    let uom = line.related(tx, "product_uom_id").await?;
    let converted = converted_hours(tx, &uom, hours).await?;
    let expected_qty = decimal(data, "delivered")?;
    let expected_invoiced = decimal(data, "invoiced")?;
    let invoices = invoice_items(tx, &line, data).await?;
    let time_invoices = time_invoice_refs(tx, &history, &invoices, data).await?;
    if !matches!(converted, Value::Map(ref values) if values.get("value")==Some(&Value::Decimal(expected_qty)))
        || hours != decimal(data, "hours")?
        || line.cell(tx, "qty_invoiced").await? != Cell::Decimal(expected_invoiced)
    {
        return Err(Error::validation(
            "Source hours, converted delivery or existing invoice quantity differ.",
        ));
    }
    let existing = env.sudo(true).records(MODEL)?.search(tx, &scope).await?;
    let receipt = if existing.is_empty() {
        if line.cell(tx, "qty_delivered").await? != Cell::Decimal(Decimal::ZERO)
            || line.cell(tx, "qty_delivered_method").await? != Cell::Str("manual".into())
        {
            return Err(Error::validation(
                "The staged line already has documented or manual fulfillment.",
            ));
        }
        let rec = env
            .sudo(true)
            .records(MODEL)?
            .create(
                tx,
                vec![
                    RawVals::new()
                        .set_cell("company_id", Cell::Id(c))
                        .set_cell("sale_line_id", Cell::Id(line.int()?))
                        .set_cell("project_id", Cell::Id(project.int()?))
                        .set_cell("source_system", Cell::Str(system.into()))
                        .set_cell("source_sale_line", Cell::Str(reference.into()))
                        .set_cell("source_digest", Cell::Str(digest.into()))
                        .set_cell("hours", Cell::Decimal(hours))
                        .set_cell("quantity", Cell::Decimal(expected_qty))
                        .set_cell("invoiced", Cell::Decimal(expected_invoiced))
                        .set_cell("time_invoice_refs", time_invoices.clone())
                        .set_commands(
                            "invoice_item_ids",
                            [Command::set(invoices.rec_ids().iter().copied())],
                        )
                        .set_cell("uom_id", Cell::Id(uom.int()?))
                        .set_commands(
                            "history_ids",
                            [Command::set(history.rec_ids().iter().copied())],
                        ),
                ],
            )
            .await?;
        line.write_base(
            tx,
            RawVals::new()
                .set_cell("qty_delivered_method", Cell::Str(METHOD.into()))
                .set_cell("qty_delivered", Cell::Decimal(expected_qty)),
        )
        .await?;
        rec
    } else {
        for (field, expected) in [
            ("sale_line_id", Cell::Id(line.int()?)),
            ("project_id", Cell::Id(project.int()?)),
            ("source_digest", Cell::Str(digest.into())),
            ("hours", Cell::Decimal(hours)),
            ("quantity", Cell::Decimal(expected_qty)),
            ("invoiced", Cell::Decimal(expected_invoiced)),
            ("time_invoice_refs", time_invoices),
            ("uom_id", Cell::Id(uom.int()?)),
        ] {
            if existing.cell(tx, field).await? != expected {
                return Err(Error::validation(format!(
                    "Historical delivery changed on {field}."
                )));
            }
        }
        for (field, expected) in [("invoice_item_ids", &invoices), ("history_ids", &history)] {
            let actual: BTreeSet<_> = existing
                .related(tx, field)
                .await?
                .ids()
                .into_iter()
                .collect();
            if actual != expected.ids().into_iter().collect() {
                return Err(Error::validation(format!(
                    "Historical delivery membership changed on {field}."
                )));
            }
        }
        existing
    };
    if line.cell(tx, "qty_delivered").await? != Cell::Decimal(expected_qty)
        || line.cell(tx, "qty_delivered_method").await? != Cell::Str(METHOD.into())
        || line.cell(tx, "qty_to_invoice").await? != Cell::Decimal(Decimal::ZERO)
    {
        return Err(Error::validation(
            "The closed historical delivery must retain its quantity and leave nothing to invoice.",
        ));
    }
    receipt.int()
}

fn real_line(id: i64) -> Result<RecId> {
    RecId::from_real(id).ok_or_else(|| Error::invariant("Invalid historical sales line ID."))
}

fn query_error(e: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::db("Cannot read historical timesheet sales deliveries.").with_source(e)
}
#[methods(SaleLine, addon = "sale_timesheet")]
impl HistoricalDeliveryLine {
    #[method(override)]
    async fn _prepare_qty_delivered_methods(
        this: &RecordSet<SaleLine>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<BTreeMap<RecId, String>> {
        let lines = this.as_records();
        let mut methods: BTreeMap<RecId, String> = sup.call(tx, lines, ()).await?;
        let rows = tx.query(
            "SELECT sale_line_id FROM sale_timesheet_history_delivery WHERE sale_line_id=ANY($1)",
            &[&lines.ids()],
        ).await?;
        for row in rows {
            let line = real_line(row.try_get(0).map_err(query_error)?)?;
            methods.insert(line, METHOD.to_owned());
        }
        Ok(methods)
    }
    #[method(override)]
    async fn _prepare_qty_delivered(
        this: &RecordSet<SaleLine>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<BTreeMap<RecId, Decimal>> {
        let lines = this.as_records();
        let mut amounts: BTreeMap<RecId, Decimal> = sup.call(tx, lines, ()).await?;
        let rows = tx.query(
            "SELECT sale_line_id,quantity::text FROM sale_timesheet_history_delivery WHERE sale_line_id=ANY($1)",
            &[&lines.ids()],
        ).await?;
        for row in rows {
            let line = real_line(row.try_get(0).map_err(query_error)?)?;
            let quantity: String = row.try_get(1).map_err(query_error)?;
            amounts.insert(line, Decimal::from_str(&quantity).map_err(query_error)?);
        }
        Ok(amounts)
    }
}
