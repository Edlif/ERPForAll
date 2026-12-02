// SPDX-License-Identifier: MIT OR Apache-2.0
//! Feature prerequisites for the navigation and bookmark entry points.

use erp_sdk::settings::Feature;

erp_sdk::feature_gates!(&[
    (
        erp_addon_account::feature_gates::ANALYTIC_DIMENSIONS_FEATURE,
        &[
            "account_reporting.report_analytic_report",
            "account_reporting.action_analytic_report",
            "account_reporting.action_dimension_analysis",
        ],
    ),
    (
        Feature::Group(erp_addon_account::COST_CENTER_GROUP),
        &[
            "account_reporting.report_cost_center_performance",
            "account_reporting.action_cost_center_performance",
        ],
    ),
    (
        Feature::Group(erp_addon_account::ASSET_CIP_GROUP),
        &[
            "account_reporting.report_asset_register",
            "account_reporting.action_asset_register",
        ],
    ),
    (
        Feature::Group(erp_addon_account::BUDGET_AVC_GROUP),
        &[
            "account_reporting.report_budget_avc",
            "account_reporting.action_budget_avc_report",
        ],
    ),
    (
        Feature::Group(erp_addon_account::CONSOLIDATION_GROUP),
        &[
            "account_reporting.report_consolidated_bs",
            "account_reporting.report_consolidated_pl",
            "account_reporting.report_ic_reconciliation",
            "account_reporting.action_consolidated_bs",
            "account_reporting.action_consolidated_pl",
            "account_reporting.action_ic_reconciliation",
        ],
    ),
]);

use erp_sdk::prelude::*;

erp_sdk::model_ref!(DynamicReport = "reporting.report");
#[extend(DynamicReport, addon = "account_reporting")]
struct AccountingReportAudience {}

#[methods(DynamicReport, addon = "account_reporting")]
impl AccountingReportAudience {
    #[method(override)]
    async fn _check_report_viewer(
        this: &RecordSet<DynamicReport>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<()> {
        sup.call(tx, this.as_records(), ()).await?;
        let env = this.env();
        if env.principal().kind() == erp_sdk::PrincipalKind::System && env.su()
            || tx.has_group(env, "account.group_account_readonly").await?
        {
            return Ok(());
        }
        let id = this.as_records().ensure_one()?.int()?;
        if !tx.query("SELECT 1 FROM ir_model_data WHERE model='reporting.report' AND res_id=$1 AND module='account_reporting' LIMIT 1", &[&id]).await?.is_empty() {
            return Err(Error::access("Accounting access is required to view this financial report."));
        }
        Ok(())
    }
}
