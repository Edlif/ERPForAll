// SPDX-License-Identifier: MIT OR Apache-2.0
use super::{Receipt, Report};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{self, Value as Json};
use erp_sdk::{Context, Operation, ValueMap, attachments};
use std::collections::{BTreeMap, BTreeSet};

const IMPORT: &str = "__expense_history_restore";
pub(super) fn trusted(env: &Env) -> bool {
    env.su() && env.context().get(IMPORT) == Some(Value::Bool(true))
}
pub(super) fn privileged(env: &Env, company: i64) -> Result<Env> {
    Ok(env
        .with_context_replaced(Context::new())
        .sudo(true)
        .with_company(company)?
        .with_context([(IMPORT, Value::Bool(true))]))
}
pub(super) fn invalid(field: &str) -> Error {
    Error::validation(format!("Invalid historical expense field {field}."))
}
fn keys(value: &Json, allowed: &[&str]) -> Result<()> {
    let object = value.as_object().ok_or_else(|| invalid("object"))?;
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(invalid(key));
    }
    Ok(())
}
fn text<'a>(v: &'a Json, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid(k))
}
pub(super) fn number(v: &Json, k: &str) -> Result<i64> {
    v[k].as_i64().filter(|id| *id > 0).ok_or_else(|| invalid(k))
}
fn optional_id(v: &Json, k: &str) -> Result<Option<i64>> {
    if v[k].is_null() {
        Ok(None)
    } else {
        number(v, k).map(Some)
    }
}
fn amount(v: &Json, k: &str) -> Result<Decimal> {
    text(v, k)?.parse::<Decimal>().map_err(|_| invalid(k))
}
fn date(v: &Json, k: &str) -> Result<Date> {
    Date::parse_odoo(text(v, k)?).ok_or_else(|| invalid(k))
}
pub(super) fn list<'a>(v: &'a Json, k: &str) -> Result<&'a [Json]> {
    if v[k].is_null() {
        Ok(&[])
    } else {
        v[k].as_array().map(Vec::as_slice).ok_or_else(|| invalid(k))
    }
}
fn add(a: Decimal, b: Decimal) -> Result<Decimal> {
    a.checked_add(b)
        .ok_or_else(|| Error::validation("Historical expense amount exceeds the supported range."))
}
async fn related(tx: &mut Transaction, env: &Env, m: &str, id: i64) -> Result<Records> {
    let r = env.records(m)?.browse([id])?;
    r.check_access(tx, Operation::Read).await?;
    if r.exists(tx).await?.is_empty() {
        return Err(Error::validation(format!(
            "An original {m} relation is missing."
        )));
    }
    Ok(r)
}
async fn posted(tx: &mut Transaction, env: &Env, company: i64, id: i64) -> Result<()> {
    let m = related(tx, env, "account.move", id).await?;
    if m.cell(tx, "company_id").await? != Cell::Id(company)
        || m.cell(tx, "state").await? != Cell::Str("posted".into())
    {
        return Err(Error::validation(
            "Select a posted entry of the original company.",
        ));
    }
    Ok(())
}
struct Evidence {
    report: RawVals,
    items: Vec<(String, RawVals)>,
    receipts: Vec<(Option<String>, RawVals)>,
}
/// Personal access to a source-only claimant is explicit. The employee path retains
/// the ordinary membership check and the report's existing self/team rules.
async fn claimant(tx: &mut Transaction, original: &Json, company: i64) -> Result<RawVals> {
    let source = &original["claimant"];
    if let Some(employee) = optional_id(original, "employee_id")? {
        if !source.is_null() {
            return Err(Error::validation("Choose exactly one historical claimant."));
        }
        if tx
            .query(
                "SELECT 1 FROM hr_employee WHERE id=$1 AND company_id=$2",
                &[&employee, &company],
            )
            .await?
            .is_empty()
        {
            return Err(Error::validation(
                "The claimant does not belong to the original company.",
            ));
        }
        return Ok(RawVals::new().set_cell("employee_id", Cell::Id(employee)));
    }
    keys(source, &["key", "name", "user_id"])?;
    let mut values = RawVals::new()
        .set_cell("claimant_key", Cell::Str(text(source, "key")?.into()))
        .set_cell("claimant_name", Cell::Str(text(source, "name")?.into()));
    if let Some(user) = optional_id(source, "user_id")? {
        // A parked account has no effective access. If it becomes a portal or otherwise
        // loses its internal role, the record rules still require an internal principal.
        if tx
            .query(
                "SELECT 1 FROM res_users u JOIN res_company_users_rel m ON m.user_id=u.id
                    WHERE u.id=$1 AND m.cid=$2 AND (NOT u.active OR NOT u.share)",
                &[&user, &company],
            )
            .await?
            .is_empty()
        {
            return Err(Error::validation(
                "Choose an internal or inactive claimant account in the original company.",
            ));
        }
        values.insert("claimant_user_id".into(), Cell::Id(user));
    }
    Ok(values)
}
async fn evidence(tx: &mut Transaction, env: &Env, v: &Json, company: i64) -> Result<Evidence> {
    keys(
        v,
        &[
            "source_system",
            "source_key",
            "name",
            "company_id",
            "employee_id",
            "claimant",
            "company_currency_id",
            "date",
            "paid_by",
            "state",
            "amount_company",
            "approved_at",
            "approved_by_id",
            "move_id",
            "reversal_id",
            "items",
            "settlements",
            "receipts",
            "metadata",
        ],
    )?;
    if !v["metadata"].is_null() && !v["metadata"].is_object() {
        return Err(invalid("metadata"));
    }
    let curr = number(v, "company_currency_id")?;
    let claimant = claimant(tx, v, company).await?;
    let legal = related(tx, env, "res.company", company).await?;
    if legal.cell(tx, "currency_id").await? != Cell::Id(curr) {
        return Err(Error::validation(
            "Use the original company's accounting currency.",
        ));
    }
    let state = text(v, "state")?;
    let total = amount(v, "amount_company")?;
    if !matches!(
        state,
        "draft" | "submitted" | "approved" | "posted" | "paid" | "reversed" | "refused"
    ) || total < Decimal::ZERO
    {
        return Err(invalid("payer, state or amount"));
    }
    let movement = optional_id(v, "move_id")?;
    let reversal = optional_id(v, "reversal_id")?;
    let original_items = list(v, "items")?;
    let original_settlements = list(v, "settlements")?;
    let paid_by = match v.get("paid_by") {
        Some(Json::String(payer)) if matches!(payer.as_str(), "employee" | "company") => {
            Some(payer.as_str())
        }
        None | Some(Json::Null)
            if matches!(state, "draft" | "submitted" | "refused")
                && total == Decimal::ZERO
                && original_items.is_empty()
                && movement.is_none()
                && reversal.is_none()
                && original_settlements.is_empty() =>
        {
            None
        }
        _ => return Err(invalid("paid_by")),
    };
    if matches!(state, "posted" | "paid" | "reversed") != movement.is_some()
        || (state == "reversed") != reversal.is_some()
    {
        return Err(Error::validation(
            "Booked, paid and reversed expenses require their original financial evidence.",
        ));
    }
    for m in movement.into_iter().chain(reversal) {
        posted(tx, env, company, m).await?
    }
    if let (Some(m), Some(r)) = (movement, reversal) {
        let offset = tx
            .query(
                "SELECT 1 FROM account_move_line WHERE move_id=ANY($1::bigint[])
             GROUP BY account_id,partner_id,currency_id
             HAVING sum(balance)<>0 OR sum(coalesce(amount_currency,0))<>0 LIMIT 1",
                &[&vec![m, r]],
            )
            .await?;
        if m == r || !offset.is_empty() {
            return Err(Error::validation(
                "The reversal does not offset the original journal accounts and currencies.",
            ));
        }
    }
    let ledger = super::ledger::Ledger::read(tx, env, company, v).await?;
    let mut report = claimant
        .set_cell("source_system", Cell::Str(text(v, "source_system")?.into()))
        .set_cell("source_key", Cell::Str(text(v, "source_key")?.into()))
        .set_cell("name", Cell::Str(text(v, "name")?.into()))
        .set_cell("company_id", Cell::Id(company))
        .set_cell("company_currency_id", Cell::Id(curr))
        .set_cell("date", Cell::Date(date(v, "date")?))
        .set_cell("state", Cell::Str(state.into()))
        .set_cell(
            "paid_by",
            paid_by.map_or(Cell::Null, |v| Cell::Str(v.into())),
        )
        .set_cell("amount_company", Cell::Decimal(total))
        .set_cell("original", Cell::Json(Arc::new(v.clone())));
    if let Some(m) = movement {
        report.insert("move_id".into(), Cell::Id(m));
    }
    if let Some(m) = reversal {
        report.insert("reversal_id".into(), Cell::Id(m));
    }
    if !v["approved_at"].is_null() {
        let t =
            DateTime::parse_odoo(text(v, "approved_at")?).ok_or_else(|| invalid("approved_at"))?;
        report.insert("approved_at".into(), Cell::DateTime(t));
    }
    if let Some(actor) = optional_id(v, "approved_by_id")? {
        if v["approved_at"].is_null()
            || tx
                .query(
                    "SELECT 1 FROM res_company_users_rel WHERE cid=$1 AND user_id=$2",
                    &[&company, &actor],
                )
                .await?
                .is_empty()
        {
            return Err(invalid("approved_by_id"));
        }
        report.insert("approved_by_id".into(), Cell::Id(actor));
    }
    let mut items = Vec::new();
    let mut item_keys = BTreeSet::new();
    let mut actual_total = Decimal::ZERO;
    let mut used = BTreeSet::new();
    let mut currencies = BTreeSet::from([curr]);
    for item in original_items {
        keys(
            item,
            &[
                "key",
                "name",
                "date",
                "currency_id",
                "amount",
                "amount_company",
                "cost_line_ids",
                "metadata",
            ],
        )?;
        let key = text(item, "key")?;
        if !item_keys.insert(key) {
            return Err(invalid("duplicate item identity"));
        }
        let currency = number(item, "currency_id")?;
        if currencies.insert(currency) {
            related(tx, env, "res.currency", currency).await?;
        }
        let foreign = amount(item, "amount")?;
        let company_amount = amount(item, "amount_company")?;
        if currency == curr && foreign != company_amount {
            return Err(invalid("item currency amount"));
        }
        actual_total = add(actual_total, company_amount)?;
        let mut booked = Decimal::ZERO;
        let mut costs = Vec::new();
        for line in list(item, "cost_line_ids")? {
            let id = line
                .as_i64()
                .filter(|id| *id > 0)
                .ok_or_else(|| invalid("cost_line_ids"))?;
            if !used.insert(id) {
                return Err(invalid("duplicate cost journal item"));
            }
            costs.push(RecId::from_real(id).ok_or_else(|| invalid("cost journal ID"))?);
            let line = ledger.line(id)?;
            if Some(line.movement) != movement || line.payable {
                return Err(Error::validation(
                    "Select the expense and tax journal items from the original entry.",
                ));
            }
            booked = add(booked, line.balance)?;
        }
        if movement.is_some() && booked != company_amount {
            return Err(Error::validation(
                "The original cost journal items do not match the expense amount.",
            ));
        }
        items.push((
            key.to_owned(),
            RawVals::new()
                .set_cell("source_key", Cell::Str(key.into()))
                .set_cell("name", Cell::Str(text(item, "name")?.into()))
                .set_cell("date", Cell::Date(date(item, "date")?))
                .set_cell("currency_id", Cell::Id(currency))
                .set_cell("amount", Cell::Decimal(foreign))
                .set_cell("company_currency_id", Cell::Id(curr))
                .set_cell("amount_company", Cell::Decimal(company_amount))
                .set_commands("cost_line_ids", [erp_sdk::Command::Set(costs)]),
        ));
    }
    if actual_total != total {
        return Err(Error::validation(
            "The item total does not match the original expense report.",
        ));
    }
    let mut partials = BTreeSet::new();
    let mut matched = Decimal::ZERO;
    for payment in original_settlements {
        keys(
            payment,
            &[
                "partial_id",
                "claim_line_id",
                "counterpart_line_id",
                "date",
                "amount",
            ],
        )?;
        let pid = number(payment, "partial_id")?;
        if !partials.insert(pid) {
            return Err(invalid("duplicate settlement"));
        }
        let line = number(payment, "claim_line_id")?;
        let other = number(payment, "counterpart_line_id")?;
        let value = amount(payment, "amount")?;
        let part = ledger
            .partials
            .get(&pid)
            .ok_or_else(|| invalid("original settlement"))?;
        let claim = ledger.line(line)?;
        let counter = ledger.line(other)?;
        if part.credit != line
            || part.debit != other
            || part.amount != value
            || part.date != text(payment, "date")?
            || value <= Decimal::ZERO
            || !claim.payable
            || claim.account != counter.account
            || used.contains(&line)
            || Some(claim.movement) != movement
            || claim.movement == counter.movement
        {
            return Err(invalid("original payable settlement allocation"));
        }
        matched = add(matched, value)?;
    }
    if matched > total {
        return Err(invalid("settlements exceed the original amount"));
    }
    if state == "paid" && matched != total {
        if paid_by == Some("employee") {
            return Err(Error::validation(
                "Employee reimbursement must match the original reconciled settlement total.",
            ));
        }
        // A direct cash or card charge has no employee payable or settlement.
        let direct: Decimal = tx
            .query(
                "SELECT coalesce(-sum(l.balance),0) FROM account_move_line l
             JOIN account_account a ON a.id=l.account_id
             WHERE l.move_id=$1 AND a.account_type IN ('asset_cash','liability_credit_card')
             AND l.balance<0 AND NOT (l.id=ANY($2::bigint[]))",
                &[&movement, &used.into_iter().collect::<Vec<_>>()],
            )
            .await?[0]
            .get(0);
        if add(matched, direct)? != total {
            return Err(Error::validation(
                "A paid company expense requires the original cash, card or reconciled settlement.",
            ));
        }
    }
    let original_partials = partials
        .into_iter()
        .map(|id| RecId::from_real(id).ok_or_else(|| invalid("settlement ID")))
        .collect::<Result<Vec<_>>>()?;
    report = report.set_commands("settlement_ids", [erp_sdk::Command::Set(original_partials)]);
    let mut receipts = Vec::new();
    let mut receipt_keys = BTreeSet::new();
    for row in list(v, "receipts")? {
        keys(
            row,
            &["key", "item_key", "name", "mimetype", "sha256", "size"],
        )?;
        let key = text(row, "key")?;
        let digest = text(row, "sha256")?;
        let size = row["size"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| *n >= 0)
            .ok_or_else(|| invalid("receipt size"))?;
        let item = if row["item_key"].is_null() {
            None
        } else {
            Some(text(row, "item_key")?.to_owned())
        };
        if !receipt_keys.insert(key)
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || item
                .as_ref()
                .is_some_and(|k| !item_keys.contains(k.as_str()))
        {
            return Err(invalid("receipt identity, digest or expense item"));
        }
        receipts.push((
            item,
            RawVals::new()
                .set_cell("source_key", Cell::Str(key.into()))
                .set_cell("name", Cell::Str(text(row, "name")?.into()))
                .set_cell("mimetype", Cell::Str(text(row, "mimetype")?.into()))
                .set_cell("sha256", Cell::Str(digest.into()))
                .set_cell("size", Cell::Int(size)),
        ));
    }
    Ok(Evidence {
        report,
        items,
        receipts,
    })
}

#[methods(Report, addon = "hr_expense")]
impl Report {
    /// Withdraw the personal grant while keeping the original document and its named claimant.
    #[method]
    #[rpc(effect=write)]
    async fn revoke_claimant_access(this: &RecordSet<Report>, tx: &mut Transaction) -> Result<()> {
        if !tx
            .has_group(this.env(), "hr_expense.group_history_importer")
            .await?
        {
            return Err(Error::access(
                "Only an expense history importer can revoke original claimant access.",
            ));
        }
        let report = this.as_records().ensure_one()?;
        report.check_access(tx, Operation::Read).await?;
        if report.cell(tx, "claimant_key").await? == Cell::Null {
            return Err(Error::validation(
                "Only a source claimant has a separate personal grant.",
            ));
        }
        let Cell::Id(company) = report.cell(tx, "company_id").await? else {
            return Err(invalid("company_id"));
        };
        let writable = privileged(this.env(), company)?
            .records("hr.expense.history")?
            .browse(report.ids().iter().copied())?;
        writable.lock_for_update(tx, true).await?;
        if writable.cell(tx, "claimant_user_id").await? != Cell::Null {
            writable
                .write(tx, RawVals::new().set_cell("claimant_user_id", Cell::Null))
                .await?;
        }
        Ok(())
    }

    #[method]
    #[rpc(effect=write,model)]
    async fn restore_original(
        this: &RecordSet<Report>,
        tx: &mut Transaction,
        original: String,
    ) -> Result<i64> {
        if !tx
            .has_group(this.env(), "hr_expense.group_history_importer")
            .await?
        {
            return Err(Error::access(
                "Only an expense history importer can restore original reports.",
            ));
        }
        let v: Json = serde_json::from_str(&original).map_err(|_| invalid("document"))?;
        let company = number(&v, "company_id")?;
        if !tx
            .companies(this.env())
            .await?
            .iter()
            .any(|id| id.get() == company)
        {
            return Err(Error::access("Select the original expense company."));
        }
        let env = this.env().with_company(company)?;
        let model = env.records("hr.expense.history")?;
        model.check_access(tx, Operation::Create).await?;
        let identity =
            serde_json::to_string(&(company, text(&v, "source_system")?, text(&v, "source_key")?))
                .map_err(|_| invalid("original identity"))?;
        tx.query(
            "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
            &[&identity],
        )
        .await?;
        let key = Domain::field("source_system")?.eq(text(&v, "source_system")?)
            & Domain::field("source_key")?.eq(text(&v, "source_key")?)
            & Domain::field("company_id")?.eq(company);
        let prior = model
            .search_with(tx, &key, &SearchOptions::new().limit(1))
            .await?;
        if !prior.is_empty() {
            if matches!(prior.cell(tx,"original").await?,Cell::Json(raw) if raw.as_ref()==&v) {
                return prior.int();
            }
            return Err(Error::validation(
                "This original expense identity has conflicting evidence.",
            ));
        }
        let data = evidence(tx, &env, &v, company).await?;
        let trusted = privileged(&env, company)?;
        tx.savepoint(async move |tx| {
            let id = trusted
                .records("hr.expense.history")?
                .create(tx, vec![data.report])
                .await?
                .int()?;
            let mut ids = BTreeMap::new();
            if !data.items.is_empty() {
                let (keys, rows): (Vec<_>, Vec<_>) = data
                    .items
                    .into_iter()
                    .map(|(k, r)| (k, r.set_cell("report_id", Cell::Id(id))))
                    .unzip();
                let items = trusted
                    .records("hr.expense.history.item")?
                    .create(tx, rows)
                    .await?;
                for (key, r) in keys.into_iter().zip(items.iter()) {
                    ids.insert(key, r.int()?);
                }
            }
            let mut rows = Vec::new();
            for (item, mut row) in data.receipts {
                if let Some(key) = item {
                    row.insert(
                        "item_id".into(),
                        Cell::Id(*ids.get(&key).ok_or_else(|| invalid("receipt item"))?),
                    );
                }
                rows.push(row.set_cell("report_id", Cell::Id(id)));
            }
            if !rows.is_empty() {
                trusted
                    .records("hr.expense.history.receipt")?
                    .create(tx, rows)
                    .await?;
            }
            Ok(id)
        })
        .await
    }
}

#[methods(Receipt, addon = "hr_expense")]
impl Receipt {
    #[method]
    #[rpc(effect=write)]
    async fn restore_content(
        this: &RecordSet<Receipt>,
        tx: &mut Transaction,
        content: String,
    ) -> Result<()> {
        if !tx
            .has_group(this.env(), "hr_expense.group_history_importer")
            .await?
        {
            return Err(Error::access(
                "Only an expense history importer may restore receipt bytes.",
            ));
        }
        let row = this.as_records();
        row.ensure_one()?;
        row.check_access(tx, Operation::Read).await?;
        row.lock_for_update(tx, true).await?;
        let mut vals = if content.is_empty() {
            RawVals::new().set_cell("content", Cell::Bytes(Blob::from(Vec::<u8>::new())))
        } else {
            row.vals_from_values(&ValueMap::from([(
                "content".into(),
                Value::Str(content.into()),
            )]))?
        };
        let Some(Cell::Bytes(bytes)) = vals.get("content") else {
            return Err(invalid("receipt bytes"));
        };
        let size = i32::try_from(bytes.len()).map_err(|_| invalid("receipt size"))?;
        let hash: String = tx
            .query("SELECT encode(sha256($1::bytea),'hex')", &[&&bytes[..]])
            .await?[0]
            .try_get(0)
            .map_err(|_| invalid("receipt digest"))?;
        if row.cell(tx, "size").await? != Cell::Int(size)
            || !matches!(row.cell(tx, "sha256").await?, Cell::Str(expected) if expected.as_ref() == hash)
        {
            return Err(Error::validation(
                "Receipt contents differ from the original size or SHA-256.",
            ));
        }
        let verified = row.cell(tx, "content_verified").await? == Cell::Bool(true);
        if verified && (size != 0 || !row.related(tx, "attachment_id").await?.is_empty()) {
            return Ok(());
        }
        vals.insert("content_verified".into(), Cell::Bool(true));
        let company = row
            .related(tx, "report_id")
            .await?
            .related(tx, "company_id")
            .await?
            .int()?;
        let system = privileged(this.env(), company)?;
        if size != 0 {
            return row.with_env(system).write(tx, vals).await;
        }
        // A binary field normalizes an empty buffer to NULL. A private attachment
        // retains a downloadable zero-byte original and distinguishes it from a
        // description with no verified file. Earlier versions set only the flag.
        let Cell::Str(name) = row.cell(tx, "name").await? else {
            return Err(invalid("receipt filename"));
        };
        let id = row.int()?;
        tx.savepoint(async move |tx| {
            let original =
                attachments::store(tx, "hr.expense.history.receipt", id, &name, Vec::new()).await?;
            if original.size != 0 || original.sha256 != hash {
                return Err(Error::invariant(
                    "Empty receipt storage returned a different file.",
                ));
            }
            vals.insert("attachment_id".into(), Cell::Id(original.id));
            row.with_env(system).write(tx, vals).await
        })
        .await
    }
}
