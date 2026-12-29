// SPDX-License-Identifier: MIT OR Apache-2.0
//! An approved slip changes the year-to-date basis of other unapproved slips for that employee.
//! The revision increment is transactional. Concurrent approvals of the same employee serialize
//! on the business key, including when neither has published a slip before.
use crate::workflow::{listed, names_by_id};
use erp_sdk::{Load, UpsertCall, prelude::*, serde_json::json};
use std::collections::{BTreeMap, BTreeSet};

#[model(name="hr.payroll.employee.year",description="Employee payroll revision", rec_name="employee_id",company_access=direct(field="company_id",branch="exact",empty="deny"),keys=[key(name="_employee_year",fields=["company_id","employee_id","tax_year"],message="Each employee has one payroll revision per company and year.")])]
struct EmployeeYear {
    #[field(
        many2one,
        comodel = "res.company",
        required,
        ondelete = "restrict",
        index
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "hr.employee",
        required,
        ondelete = "restrict",
        index
    )]
    employee_id: Option<RecId>,
    #[field(integer, required)]
    tax_year: i32,
    #[field(integer, required, default = 0)]
    revision: i32,
}
pub(crate) async fn revisions(
    tx: &mut Transaction,
    env: &Env,
    company: i64,
    year: i32,
    employees: &BTreeSet<i64>,
) -> Result<BTreeMap<i64, i32>> {
    let rows = env
        .sudo(true)
        .records("hr.payroll.employee.year")?
        .search(
            tx,
            &Domain::from_json(&json!([
                ["company_id", "=", company],
                ["tax_year", "=", year],
                ["employee_id", "in", employees]
            ]))?,
        )
        .await?
        .read_with(tx, &["employee_id", "revision"], Load::Raw)
        .await?;
    rows.into_iter()
        .map(|row| {
            let (Some(Value::Int(emp)), Some(Value::Int(rev))) =
                (row.get("employee_id"), row.get("revision"))
            else {
                return Err(Error::invariant("Invalid payroll revision."));
            };
            Ok((
                *emp,
                i32::try_from(*rev).map_err(|_| Error::invariant("Invalid payroll revision."))?,
            ))
        })
        .collect()
}

async fn advance(
    tx: &mut Transaction,
    env: &Env,
    company: i64,
    year: i32,
    people: &BTreeSet<i64>,
) -> Result<()> {
    let entries = people.iter().map(|employee| {
        RawVals::new()
            .set_cell("company_id", Cell::Id(company))
            .set_cell("employee_id", Cell::Id(*employee))
            .set_cell("tax_year", Cell::Int(year))
            .set_cell("revision", Cell::Int(1))
    });
    env.without_default_overrides()
        .sudo(true)
        .records("hr.payroll.employee.year")?
        .upsert(
            tx,
            UpsertCall::new("_employee_year")
                .with_rows(entries)
                .with_accumulate("revision"),
        )
        .await?;
    Ok(())
}
pub(crate) async fn approve(
    tx: &mut Transaction,
    env: &Env,
    company: i64,
    year: i32,
    slips: &Records,
) -> Result<()> {
    let mut expected = BTreeMap::new();
    for row in slips
        .read_with(tx, &["employee_id", "prior_payroll_revision"], Load::Raw)
        .await?
    {
        let (Some(Value::Int(emp)), Some(Value::Int(rev))) =
            (row.get("employee_id"), row.get("prior_payroll_revision"))
        else {
            return Err(Error::invariant(
                "Missing payroll revision on computed slip.",
            ));
        };
        if expected
            .insert(*emp, *rev)
            .is_some_and(|existing| existing != *rev)
        {
            return Err(Error::invariant(
                "Inconsistent payroll revisions in one batch.",
            ));
        }
    }
    let people = expected.keys().copied().collect();
    advance(tx, env, company, year, &people).await?;
    let actual = revisions(tx, env, company, year, &people).await?;
    let changed: BTreeSet<i64> = expected
        .iter()
        .filter(|(employee, rev)| actual.get(employee).map(|v| i64::from(*v)) != Some(*rev + 1))
        .map(|(employee, _)| *employee)
        .collect();
    if !changed.is_empty() {
        let names = names_by_id(tx, env, changed).await?;
        let mut names: Vec<String> = names.into_values().collect();
        names.sort_unstable();
        return Err(Error::validation(format!(
            "The prior tax basis for {year} has changed since computation for these employees: {}. Return the batch to draft and recompute its tax basis.",
            listed(&names)
        )));
    }
    Ok(())
}

#[methods(EmployeeYear, addon = "hr_payroll")]
impl EmployeeYear {
    /// Changing the accepted prior tax basis invalidates draft calculations the same way
    /// approving an earlier slip does. The history addon checks access to the source slip.
    #[method]
    async fn _advance_tax_basis_revision(
        this: &RecordSet<EmployeeYear>,
        tx: &mut Transaction,
        company: i64,
        year: i32,
        employees: Vec<i64>,
    ) -> Result<Vec<i32>> {
        let people = employees.iter().copied().collect();
        advance(tx, this.env(), company, year, &people).await?;
        let revision = revisions(tx, this.env(), company, year, &people).await?;
        employees
            .iter()
            .map(|employee| {
                revision.get(employee).copied().ok_or_else(|| {
                    Error::invariant("Missing payroll revision after tax basis review.")
                })
            })
            .collect()
    }
}
