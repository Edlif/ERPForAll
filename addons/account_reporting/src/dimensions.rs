// SPDX-License-Identifier: MIT OR Apache-2.0
//! Report analytic facts once, grouped by the caller's chosen dimensions.
use erp_sdk::{Load, Operation, client_actions::ClientActionDecl, prelude::*, serde_json::json};
use std::collections::{BTreeMap, BTreeSet};

erp_sdk::model_ref!(AnalyticItem = "account.analytic.line");
#[extend(AnalyticItem, addon = "account_reporting")]
pub struct DimensionReport {}

async fn report_access(env: &Env, tx: &mut Transaction) -> Result<i64> {
    if !tx.has_group(env, "account.group_account_readonly").await?
        && !tx
            .has_group(env, "account.group_cost_center_controlling")
            .await?
    {
        return Err(Error::access(
            "Accounting access is required to analyse entries.",
        ));
    }
    env.records("account.analytic.line")?
        .check_access(tx, Operation::Read)
        .await?;
    tx.companies(env)
        .await?
        .first()
        .map(|x| x.get())
        .ok_or_else(|| Error::access("Choose a company for the report."))
}

fn actions() -> Result<Vec<ClientActionDecl>> {
    Ok(vec![ClientActionDecl::new(
        "account_reporting.dimension_analysis",
        "Dimension analysis",
        |env, tx, params| {
            Box::pin(async move {
                report_access(env, tx).await?;
                if !params.is_empty() {
                    return Err(Error::validation(
                        "Dimension analysis does not accept action parameters.",
                    ));
                }
                Ok(Default::default())
            })
        },
    )?])
}
erp_sdk::client_action_declarations!(actions);

fn field(row: &Value, key: &str) -> Result<Value> {
    row.dict()
        .ok_or_else(|| Error::internal("Expected an analytic master data row."))?
        .get(key)
}
fn integer(row: &Value, key: &str) -> Result<i64> {
    match field(row, key)? {
        Value::Int(n) => Ok(n),
        Value::False => Ok(0),
        _ => Err(Error::internal("Invalid analytic master data identifier.")),
    }
}
fn text(row: &Value, key: &str) -> Result<String> {
    match field(row, key)? {
        Value::Str(s) => Ok(s.to_string()),
        Value::False => Ok(String::new()),
        _ => Err(Error::internal("Invalid analytic master data label.")),
    }
}

fn axes(key: &str, row: i64, column: i64) -> Result<(i64, i64)> {
    let mut axes = (0, 0);
    for pair in key.split(',').filter(|p| !p.is_empty()) {
        let (plan, value) = pair
            .split_once('=')
            .ok_or_else(|| Error::invariant("Invalid analytic dimension snapshot."))?;
        let positive = |s: &str| {
            s.parse::<i64>()
                .ok()
                .filter(|x| *x > 0)
                .ok_or_else(|| Error::invariant("Invalid analytic dimension snapshot."))
        };
        let (plan, value) = (positive(plan)?, positive(value)?);
        if plan == row {
            axes.0 = value;
        }
        if plan == column {
            axes.1 = value;
        }
    }
    Ok(axes)
}

#[derive(Default)]
struct Amount {
    net: Decimal,
    items: i64,
}

#[methods(AnalyticItem, addon = "account_reporting")]
impl DimensionReport {
    #[method]
    #[rpc(effect=read,model)]
    #[allow(
        clippy::too_many_arguments,
        reason = "The report axes and period are independent RPC arguments."
    )]
    async fn analyse_dimensions(
        this: &RecordSet<AnalyticItem>,
        tx: &mut Transaction,
        row_plan: i64,
        column_plan: i64,
        filter_accounts: Vec<i64>,
        date_from: String,
        date_to: String,
    ) -> Result<Value> {
        let env = this.env().clone();
        let company = report_access(&env, tx).await?;
        let from = Date::parse_odoo(&date_from)
            .ok_or_else(|| Error::validation("Choose a start date."))?;
        let to =
            Date::parse_odoo(&date_to).ok_or_else(|| Error::validation("Choose an end date."))?;
        if from > to {
            return Err(Error::validation("The end date precedes the start date."));
        }
        if row_plan <= 0
            || column_plan < 0
            || row_plan == column_plan
            || filter_accounts.len() > 64
            || filter_accounts.iter().any(|&id| id <= 0)
        {
            return Err(Error::validation(
                "Choose different report dimensions and valid filter values.",
            ));
        }
        let plans = if column_plan == 0 {
            vec![row_plan]
        } else {
            vec![row_plan, column_plan]
        };
        let visible = env
            .records("account.analytic.plan")?
            .browse(plans.iter().copied())?
            .read_rows(tx, &["company_id"], Load::Raw)
            .await?;
        if visible.len() != plans.len()
            || visible.iter().any(|r| {
                integer(&Value::Row(r), "company_id").map_or(true, |c| c != 0 && c != company)
            })
        {
            return Err(Error::access(
                "A selected dimension is unavailable in this company.",
            ));
        }
        let mut conditions = vec![
            json!(["active", "=", true]),
            json!(["company_id", "=", company]),
            json!(["date", ">=", date_from]),
            json!(["date", "<=", date_to]),
        ];
        if !filter_accounts.is_empty() {
            let values = env
                .records("account.analytic.account")?
                .browse(filter_accounts.iter().copied())?
                .read_rows(tx, &["company_id", "plan_id"], Load::Raw)
                .await?;
            let mut filtered_plans = BTreeSet::new();
            if values.len() != filter_accounts.len() {
                return Err(Error::access("A filter value is unavailable."));
            }
            for r in values.iter().map(Value::Row) {
                let owner = integer(&r, "company_id")?;
                if owner != 0 && owner != company {
                    return Err(Error::access("A filter value belongs to another company."));
                }
                if !filtered_plans.insert(integer(&r, "plan_id")?) {
                    return Err(Error::validation("Choose one filter value per dimension."));
                }
                conditions.push(json!([
                    "dimension_ids",
                    "any",
                    [["account_id", "=", integer(&r, "id")?]]
                ]));
            }
        }
        const LIMIT: u64 = 32_768;
        let grouped = env
            .records("account.analytic.line")?
            ._read_group(
                tx,
                ReadGroup::new(Domain::from_json(&json!(conditions))?)
                    .groupby(["dimension_key"])
                    .aggregates(["amount:sum", "__count"])
                    .limit(LIMIT + 1),
            )
            .await?;
        if grouped.len() > LIMIT as usize {
            return Err(Error::user(
                "This period has too many distinct analytic combinations. Choose a shorter period or a dimension filter.",
            ));
        }
        let mut matrix: BTreeMap<(i64, i64), Amount> = BTreeMap::new();
        let mut label_ids = BTreeSet::new();
        let mut total = Decimal::ZERO;
        for group in grouped.rows() {
            let [key, amount, count] = group.as_slice() else {
                return Err(Error::invariant("Unexpected analytic summary columns."));
            };
            let key = match key {
                GroupValue::Str(s) => s.as_ref(),
                GroupValue::Null | GroupValue::False => "",
                _ => return Err(Error::invariant("Unexpected analytic dimension key.")),
            };
            let amount = match amount {
                GroupValue::Decimal(d) => *d,
                GroupValue::Int(n) => Decimal::from(*n),
                GroupValue::Null | GroupValue::False => Decimal::ZERO,
                _ => return Err(Error::invariant("Unexpected analytic monetary amount.")),
            };
            let GroupValue::Int(count) = count else {
                return Err(Error::invariant("Unexpected analytic item count."));
            };
            let (row, col) = axes(key, row_plan, column_plan)?;
            label_ids.extend([row, col].into_iter().filter(|n| *n > 0));
            let cell = matrix.entry((row, col)).or_default();
            cell.net = cell
                .net
                .checked_add(amount)
                .ok_or_else(|| Error::validation("Analytic amount exceeds supported precision."))?;
            cell.items += count;
            total = total
                .checked_add(amount)
                .ok_or_else(|| Error::validation("Analytic total exceeds supported precision."))?;
        }
        if matrix.len() > 2500 {
            return Err(Error::user(
                "More than 2,500 intersections matched. Narrow the date range or filter by a dimension.",
            ));
        }
        let mut labels = BTreeMap::new();
        if !label_ids.is_empty() {
            let values = env
                .records("account.analytic.account")?
                .browse(label_ids.iter().copied())?
                .read_rows(tx, &["name", "code"], Load::Raw)
                .await?;
            if values.len() != label_ids.len() {
                return Err(Error::access(
                    "A dimension value in this report is unavailable.",
                ));
            }
            for v in values.iter().map(Value::Row) {
                let code = text(&v, "code")?;
                let name = text(&v, "name")?;
                labels.insert(
                    integer(&v, "id")?,
                    if code.is_empty() {
                        name
                    } else {
                        format!("{code} · {name}")
                    },
                );
            }
        }
        let company_rows = env.records("res.company")?.browse([company])?;
        let company_record = company_rows.ensure_one()?;
        let currency = company_record.related(tx, "currency_id").await?;
        let Cell::Str(code) = currency.cell(tx, "name").await? else {
            return Err(Error::invariant("Company currency is unavailable."));
        };
        let Cell::Int(currency_digits) = currency.cell(tx, "decimal_places").await? else {
            return Err(Error::invariant(
                "Company currency precision is unavailable.",
            ));
        };
        let cells=matrix.into_iter().map(|((row,column),v)|json!({"row":row,"column":column,"amount":v.net.to_string(),"items":v.items})).collect::<Vec<_>>();
        Ok(Value::Json(Arc::new(
            json!({"company_id":company,"currency":code.as_ref(),"currency_digits":currency_digits,"labels":labels,"cells":cells,"total":total.to_string(),"domain":conditions}),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_axes_preserve_unassigned_items_and_transpose() {
        assert_eq!(axes("1=8,3=16,7=21", 7, 1).ok(), Some((21, 8)));
        assert_eq!(axes("1=8,3=16,7=21", 1, 7).ok(), Some((8, 21)));
        assert_eq!(axes("1=8", 1, 7).ok(), Some((8, 0)));
        assert_eq!(axes("", 1, 7).ok(), Some((0, 0)));
        assert!(axes("8", 1, 7).is_err());
    }
}
