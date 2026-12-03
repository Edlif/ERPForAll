// SPDX-License-Identifier: MIT OR Apache-2.0
//! Material planning, planner-approved supply, and finite work center schedules.
use erp_sdk::prelude::*;

erp_sdk::addon!(
    name = "mrp_planning",
    exact_only = true,
    depends = [
        "base",
        "web",
        "mrp",
        "web_grid",
        "web_gantt",
        "purchase_stock",
        "sale_stock"
    ]
);

mod capacity;
mod engine;
mod models;
mod performance;
mod planning;
mod projection;

fn decode(error: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::db("Could not read manufacturing planning data.").with_source(error)
}

async fn planner(records: &Records, tx: &mut Transaction) -> Result<i64> {
    records.check_access(tx, erp_sdk::Operation::Read).await?;
    if !records.env().su()
        && !tx.has_group(records.env(), "mrp.group_mrp_planner").await?
        && !tx.has_group(records.env(), "mrp.group_mrp_manager").await?
    {
        return Err(Error::access("A manufacturing planner is required."));
    }
    records.int()
}

fn scoped(env: &Env, company: i64) -> Result<Env> {
    let mut context = env.context().clone();
    let defaults: Vec<_> = context
        .default_field_names()
        .map(|f| format!("default_{f}"))
        .collect();
    for key in defaults {
        context.remove(&key);
    }
    env.with_context_replaced(context).with_company(company)
}

#[cfg(test)]
mod tests;
