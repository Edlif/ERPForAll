// SPDX-License-Identifier: MIT OR Apache-2.0
//! Bill approved time at the contract hourly rate.
erp_sdk::addon!(
    name = "sale_timesheet",
    depends = ["base", "hr_timesheet", "sale"]
);
mod history_delivery;
use erp_sdk::{Command, Context, Operation, SearchOptions, prelude::*, serde_json::json};

erp_sdk::model_ref!(Entry = "hr.timesheet.entry");
erp_sdk::model_ref!(SaleLine = "sale.order.line");
erp_sdk::model_ref!(Project = "project.project");
const SALES: &str = "sales_team.group_sale_salesman";

#[model(name="sale.timesheet.contract",description="Timesheet Billing Contract",rec_name="project_id",company_access=direct(field="company_id",branch="exact",empty="deny"),
constraints=[("_project","UNIQUE(company_id,project_id)","Choose one hourly contract per project and company.")])]
pub struct Contract {
    #[field(many2one, comodel = "res.company", required, ondelete = "restrict")]
    pub company_id: Option<RecId>,
    #[field(many2one, comodel = "project.project", required, ondelete = "restrict")]
    pub project_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "sale.order.line",
        required,
        ondelete = "restrict",
        string = "Contract hourly rate"
    )]
    pub rate_line_id: Option<RecId>,
}
#[extend(Project, addon = "sale_timesheet")]
pub struct ProjectContracts {
    #[field(
        one2many,
        comodel = "sale.timesheet.contract",
        inverse_name = "project_id",
        readonly,
        copy = false,
        groups = "sales_team.group_sale_salesman"
    )]
    pub hourly_contract_ids: Vec<RecId>,
}
#[model(name="sale.timesheet.release",description="Billable Time Released to Sales",rec_name="entry_id", company_access=parent(edge="sale_line_id"),
constraints=[("_entry","UNIQUE(entry_id)","These hours have already been released."),("_sale","UNIQUE(sale_line_id)","A sales line already covers this time entry.")])]
pub struct Release {
    #[field(
        many2one,
        comodel = "hr.timesheet.entry",
        required,
        ondelete = "restrict"
    )]
    pub entry_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "sale.order.line",
        required,
        ondelete = "restrict",
        string = "Generated sales line"
    )]
    pub sale_line_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "sale.order.line",
        required,
        ondelete = "restrict",
        string = "Original contract rate"
    )]
    pub rate_line_id: Option<RecId>,
}

#[extend(Entry, addon = "sale_timesheet")]
pub struct BillableTime {
    #[field(
        one2many,
        comodel = "sale.timesheet.release",
        inverse_name = "entry_id",
        readonly = true,
        groups = "sales_team.group_sale_salesman"
    )]
    pub release_ids: Vec<RecId>,
}

async fn hourly_rate(
    tx: &mut Transaction,
    project: &Records,
    line: &Records,
    c: i64,
) -> Result<Records> {
    project.check_access(tx, Operation::Read).await?;
    line.check_access(tx, Operation::Read).await?;
    let order = line.related(tx, "order_id").await?;
    order.check_access(tx, Operation::Read).await?;
    let project_customer = project.related(tx, "partner_id").await?;
    let sold = order.related(tx, "partner_id").await?;
    if project_customer.is_empty()
        || project_customer
            .related(tx, "commercial_partner_id")
            .await?
            .ids()
            != sold.related(tx, "commercial_partner_id").await?.ids()
    {
        return Err(Error::validation(
            "The sales order and project must belong to the same customer.",
        ));
    }
    let hours=tx.query("SELECT res_id::bigint FROM ir_model_data WHERE module='uom' AND name='product_uom_hour' AND model='uom.uom'",&[]).await?;
    let hour: i64 = hours
        .first()
        .ok_or_else(|| Error::invariant("The Hours unit is missing."))?
        .try_get(0)
        .map_err(|_| Error::invariant("Invalid Hours reference."))?;
    let product = line.related(tx, "product_id").await?;
    let template = product.related(tx, "product_tmpl_id").await?;
    if let Cell::Id(owned) = project.cell(tx, "company_id").await?
        && owned != c
    {
        return Err(Error::validation(
            "Choose a project in the current company.",
        ));
    }
    if order.cell(tx, "company_id").await? != Cell::Id(c)
        || order.cell(tx, "state").await? != Cell::Str("sale".into())
        || line.cell(tx, "product_uom_id").await? != Cell::Id(hour)
        || line.cell(tx, "invoice_policy").await? != Cell::Str("delivery".into())
        || template.is_empty()
        || template.cell(tx, "type").await? != Cell::Str("service".into())
    {
        return Err(Error::validation(
            "Choose a confirmed order line in this company for a service sold in Hours and invoiced on delivered quantities.",
        ));
    }
    Ok(order)
}

#[methods(Contract, addon = "sale_timesheet")]
impl Contract {
    #[constrains("company_id", "project_id", "rate_line_id")]
    async fn _hourly_contract(this: &RecordSet<Contract>, tx: &mut Transaction) -> Result<()> {
        for contract in this.as_records().iter() {
            let p = contract.related(tx, "project_id").await?;
            let l = contract.related(tx, "rate_line_id").await?;
            let c = contract.related(tx, "company_id").await?.int()?;
            hourly_rate(tx, &p, &l, c).await?;
        }
        Ok(())
    }
}
fn open_order(id: i64) -> Value {
    Value::Json(Arc::new(
        json!({"type":"ir.actions.act_window","res_model":"sale.order","name":"Sales order","views":[[false,"form"]],"res_id":id,"target":"current"}),
    ))
}

#[methods(Entry, addon = "sale_timesheet")]
impl BillableTime {
    #[method]
    #[rpc(effect=write)]
    async fn action_release_hours(this: &RecordSet<Entry>, tx: &mut Transaction) -> Result<Value> {
        tx.savepoint(async |tx| {
            let source = this.ensure_one()?.as_records();
            let env = source.env();
            if !tx.has_group(env, SALES).await? {
                return Err(Error::access(
                    "Sales access is required to release billable hours.",
                ));
            }
            source.check_access(tx, Operation::Read).await?;
            let c = source.related(tx, "company_id").await?.int()?;
            if tx.companies(env).await?.first().map(|id| id.get()) != Some(c) {
                return Err(Error::access("Select the time entry company."));
            }
            source.lock_for_update(tx, true).await?;
            if source.cell(tx, "state").await? != Cell::Str("approved".into())
                || source.cell(tx, "billable").await? != Cell::Bool(true)
            {
                return Err(Error::user("Release only approved billable time."));
            }
            let releases = env.records("sale.timesheet.release")?;
            let existing = releases
                .search_with(
                    tx,
                    &Domain::field("entry_id")?.eq(source.int()?),
                    &SearchOptions::new().limit(1),
                )
                .await?;
            if !existing.is_empty() {
                return Ok(open_order(
                    existing
                        .related(tx, "sale_line_id")
                        .await?
                        .related(tx, "order_id")
                        .await?
                        .int()?,
                ));
            }
            let original = source.related(tx, "correction_id").await?;
            let project = source.related(tx, "project_id").await?;
            let (contract, terms) = if original.is_empty() {
                let policy = env
                    .records("sale.timesheet.contract")?
                    .search_with(
                        tx,
                        &Domain::from_json(&json!([
                            ["project_id", "=", project.int()?],
                            ["company_id", "=", c]
                        ]))?,
                        &SearchOptions::new().limit(1),
                    )
                    .await?;
                if policy.is_empty() {
                    return Err(Error::user(
                        "Configure an hourly billing contract for this project.",
                    ));
                }
                policy.lock_for_update(tx, true).await?;
                let rate = policy.related(tx, "rate_line_id").await?;
                (rate.clone(), rate)
            } else {
                let previous = releases
                    .search_with(
                        tx,
                        &Domain::field("entry_id")?.eq(original.int()?),
                        &SearchOptions::new().limit(1),
                    )
                    .await?;
                if previous.is_empty() {
                    return Err(Error::user(
                        "Release the original time entry before its correction.",
                    ));
                }
                (
                    previous.related(tx, "rate_line_id").await?,
                    previous.related(tx, "sale_line_id").await?,
                )
            };
            let order = terms.related(tx, "order_id").await?;
            order.check_access(tx, Operation::Write).await?;
            order.lock_for_update(tx, true).await?;
            project.check_access(tx, Operation::Read).await?;
            project.lock_for_update(tx, true).await?;
            terms.check_access(tx, Operation::Read).await?;
            terms.lock_for_update(tx, true).await?;
            let checked_order = hourly_rate(tx, &project, &terms, c).await?;
            if checked_order.ids() != order.ids() {
                return Err(Error::user(
                    "The contract line changed orders. Refresh and retry.",
                ));
            }
            if order.cell(tx, "invoicing_closed").await? == Cell::Bool(true) {
                return Err(Error::user("Reopen invoicing on the sales order first."));
            }
            let Cell::Int(minutes) = source.cell(tx, "minutes").await? else {
                return Err(Error::invariant("Missing approved duration."));
            };
            let Cell::Str(name) = source.cell(tx, "name").await? else {
                return Err(Error::invariant("Missing approved activity."));
            };
            let mut vals = RawVals::new()
                .set_cell("order_id", Cell::Id(order.int()?))
                .set_cell(
                    "name",
                    Cell::Str(format!("{name} · TS-{}", source.int()?).into()),
                )
                .set_cell("product_uom_qty", Cell::Decimal(Decimal::ZERO))
                .set_cell(
                    "qty_delivered",
                    Cell::Decimal(Decimal::from(minutes) / Decimal::from(60)),
                );
            for f in [
                "product_id",
                "product_uom_id",
                "price_unit",
                "discount",
                "analytic_account_id",
                "analytic_distribution",
            ] {
                vals = vals.set_cell(f, terms.cell(tx, f).await?);
            }
            if original.is_empty() {
                let distribution = source.cell(tx, "analytic_distribution").await?;
                if matches!(distribution, Cell::Json(_)) {
                    vals = vals
                        .set_cell("analytic_account_id", Cell::Null)
                        .set_cell("analytic_distribution", distribution);
                }
            }
            vals = vals.set_commands(
                "tax_ids",
                [Command::set(
                    terms
                        .related(tx, "tax_ids")
                        .await?
                        .rec_ids()
                        .iter()
                        .copied(),
                )],
            );
            let clean = env.with_context_replaced(Context::new()).with_company(c)?;
            let line = clean
                .records("sale.order.line")?
                .create(tx, vec![vals])
                .await?;
            // The caller created the commercial document under ordinary Sales rights. Only the immutable association is privileged.
            clean
                .sudo(true)
                .records("sale.timesheet.release")?
                .create(
                    tx,
                    vec![
                        RawVals::new()
                            .set_cell("entry_id", Cell::Id(source.int()?))
                            .set_cell("sale_line_id", Cell::Id(line.int()?))
                            .set_cell("rate_line_id", Cell::Id(contract.int()?)),
                    ],
                )
                .await?;
            Ok(open_order(order.int()?))
        })
        .await
    }
}

#[extend(SaleLine, addon = "sale_timesheet")]
pub struct ReleasedLine {
    #[field(
        one2many,
        comodel = "sale.timesheet.release",
        inverse_name = "sale_line_id",
        readonly = true,
        groups = "sales_team.group_sale_salesman"
    )]
    pub timesheet_release_ids: Vec<RecId>,
}
#[methods(SaleLine, addon = "sale_timesheet")]
impl ReleasedLine {
    #[method(override)]
    async fn write(
        this: &RecordSet<SaleLine>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        if [
            "order_id",
            "product_id",
            "product_uom_id",
            "product_uom_qty",
            "qty_delivered",
            "qty_delivered_method",
            "price_unit",
            "discount",
            "tax_ids",
            "analytic_distribution",
            "analytic_account_id",
            "timesheet_release_ids",
            "historical_delivery_ids",
        ]
        .iter()
        .any(|f| vals.contains(f) || vals.iter_commands().any(|(name, _)| name == *f))
        {
            this.as_records().check_access(tx, Operation::Write).await?;
            this.as_records().lock_for_update(tx, true).await?;
            if !tx.query(
                "SELECT 1 FROM sale_timesheet_history_delivery WHERE sale_line_id=ANY($1::bigint[]) LIMIT 1",
                &[&this.ids()],
            ).await?.is_empty() {
                return Err(Error::validation("The original line of a historical timesheet delivery is immutable."));
            }
            if !tx.query("SELECT 1 FROM sale_timesheet_release WHERE sale_line_id=ANY($1::bigint[]) LIMIT 1",&[&this.ids()]).await?.is_empty(){return Err(Error::user("Use a linked timesheet correction to change released hours."));}
        }
        sup.call(tx, this.as_records(), (vals,)).await
    }
}
