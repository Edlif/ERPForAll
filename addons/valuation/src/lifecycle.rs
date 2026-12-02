// SPDX-License-Identifier: MIT OR Apache-2.0
//! Keep the restricted writer policy installed while any admitted control survives.
use erp_sdk::sql_uninstall::{SqlGuardRead, SqlUninstallGuard, SqlUninstallGuardManifest};
use erp_sdk::{BoxFuture, Result};

/// Guard inventory checked by module lifecycle.
pub static MANIFEST: SqlUninstallGuardManifest = SqlUninstallGuardManifest::new(
    "valuation",
    &["admitted_receipts", "inventory_accounting_history"],
);

#[erp_sdk::sql_uninstall::linkme::distributed_slice(erp_sdk::sql_uninstall::SQL_UNINSTALL_GUARDS)]
#[linkme(crate = erp_sdk::sql_uninstall::linkme)]
static GUARD: SqlUninstallGuard = SqlUninstallGuard::new(
    "valuation",
    "admitted_receipts",
    &["stock.valuation.control"],
    "valuation_controls_present",
    "Stock valuation admission controls prevent uninstalling Stock Valuation Admission.",
    controls,
);

fn controls<'a>(read: &'a mut SqlGuardRead<'_>) -> BoxFuture<'a, Result<u64>> {
    Box::pin(async move { read.count_all("stock.valuation.control").await })
}

const FINANCIAL_EVIDENCE: &[&str] = &[
    "stock.cost.distribution",
    "stock.cost.bill.clearing",
    "stock.cost.publication",
    "stock.cost.allowance",
];
#[erp_sdk::sql_uninstall::linkme::distributed_slice(erp_sdk::sql_uninstall::SQL_UNINSTALL_GUARDS)]
#[linkme(crate = erp_sdk::sql_uninstall::linkme)]
static FINANCIAL_HISTORY: SqlUninstallGuard = SqlUninstallGuard::new(
    "valuation",
    "inventory_accounting_history",
    FINANCIAL_EVIDENCE,
    "inventory_accounting_history",
    "Posted inventory and purchase clearing history must be retained for audit.",
    financial_history,
);
fn financial_history<'a>(read: &'a mut SqlGuardRead<'_>) -> BoxFuture<'a, Result<u64>> {
    Box::pin(async move {
        for model in FINANCIAL_EVIDENCE {
            let count = read.count_all(model).await?;
            if count > 0 {
                return Ok(count);
            }
        }
        Ok(0)
    })
}
