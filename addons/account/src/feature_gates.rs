// SPDX-License-Identifier: MIT OR Apache-2.0
//! Feature prerequisites for the navigation and bookmark entry points.

use erp_sdk::{prelude::*, settings::Feature};

/// Analytic master data and posted analytic items serve both costing and native vendor bills.
pub const ANALYTIC_DIMENSIONS_FEATURE: Feature<'static> = Feature::Any(&[
    Feature::Group(crate::COST_CENTER_GROUP),
    Feature::CompanyField("native_bill_dimensions"),
]);

erp_sdk::feature_gates!(&[
    (
        Feature::Group(crate::COST_CENTER_GROUP),
        &[
            "account.action_analytic_distribution_model",
            "account.action_analytic_skf",
            "account.action_cost_allocation_cycle",
            "account.action_cost_allocation_run",
        ],
    ),
    (
        ANALYTIC_DIMENSIONS_FEATURE,
        &[
            "account.action_analytic_line",
            "account.action_analytic_plan",
            "account.action_analytic_account",
            "account.action_analytic_blocked_pairs",
            "account.menu_analytic_accounts"
        ],
    ),
    (
        Feature::Group(crate::ASSET_CIP_GROUP),
        &[
            "account.action_account_asset_category",
            "account.menu_account_asset_category",
            "account.action_account_asset_settlement",
            "account.action_account_asset",
            "account.action_account_asset_dep_run",
        ],
    ),
    (
        Feature::Group(crate::BUDGET_AVC_GROUP),
        &[
            "account.action_account_budget_profile",
            "account.menu_account_budget_profile",
            "account.action_budget_account_group",
            "account.menu_budget_account_group",
            "account.action_account_budget",
            "account.action_account_budget_amendment",
            "account.action_account_budget_reservation",
            "account.action_account_budget_commitment",
        ],
    ),
    (
        Feature::Group(crate::CONSOLIDATION_GROUP),
        &[
            "account.menu_consolidation_root",
            "account.action_consolidation_group",
            "account.menu_consolidation_groups",
            "account.action_consolidation_run",
        ],
    ),
    (
        Feature::CompanyField("account_cash_rounding_enabled"),
        &["account.action_account_cash_rounding"],
    ),
]);

/// Check whether the active company's users can work with shared analytic dimensions.
///
/// # Errors
/// Returns an access error when both sources of analytic facts are disabled.
pub async fn require_analytic_dimensions(env: &Env, tx: &mut Transaction) -> Result<()> {
    let requested = std::collections::BTreeSet::from([ANALYTIC_DIMENSIONS_FEATURE]);
    if erp_addon_base::feature_gate::disabled_features(env, tx, &requested)
        .await?
        .contains(&ANALYTIC_DIMENSIONS_FEATURE)
    {
        return Err(Error::access(
            "Enable Cost Center & Profit Center Controlling or Post Vendor Bill Dimensions to analyse entries.",
        ));
    }
    Ok(())
}

/// Refuse a manually requested operation if its accounting feature is disabled.
/// Caller authorization remains with the model and its accounting actions.
///
/// # Errors
/// Returns an access error for a disabled feature or propagates a configuration read error.
pub async fn require_feature(tx: &mut Transaction, group: &str) -> Result<()> {
    if erp_addon_base::feature_gate::group_enabled(tx, group).await? {
        return Ok(());
    }
    let label = match group {
        crate::COST_CENTER_GROUP => "Cost Center & Profit Center Controlling",
        crate::ASSET_CIP_GROUP => "Fixed Assets & Construction in Progress",
        crate::BUDGET_AVC_GROUP => "Advanced Budgeting & Availability Control",
        crate::CONSOLIDATION_GROUP => "Group Financial Statement Consolidation",
        _ => return Err(Error::programming("Unknown accounting feature.")),
    };
    Err(Error::access(format!(
        "Enable {label} in Accounting Settings to perform this operation."
    )))
}

pub(crate) use crate::accounting_feature::AccountingFeatureMixin;

fn owning_feature(model: &str) -> Result<&'static str> {
    match model.split('.').nth(1) {
        Some("asset") => Ok(crate::ASSET_CIP_GROUP),
        Some("budget") => Ok(crate::BUDGET_AVC_GROUP),
        Some("consolidation") => Ok(crate::CONSOLIDATION_GROUP),
        Some("cost") | Some("analytic") => Ok(crate::COST_CENTER_GROUP),
        _ => Err(Error::programming(format!(
            "Accounting feature is not defined for {model}."
        ))),
    }
}

async fn require_change(records: &Records, tx: &mut Transaction) -> Result<()> {
    if records.env().principal().kind() == erp_sdk::PrincipalKind::System && records.env().su() {
        return Ok(());
    }
    require_feature(tx, owning_feature(records.spec().name)?).await
}

#[methods(AccountingFeatureMixin, addon = "account")]
impl AccountingFeatureMixin {
    #[method(override)]
    async fn create(
        this: &RecordSet<AccountingFeatureMixin>,
        tx: &mut Transaction,
        vals_list: Vec<RawVals>,
        sup: Super,
    ) -> Result<Records> {
        require_change(this.as_records(), tx).await?;
        sup.call(tx, this.as_records(), (vals_list,)).await
    }

    #[method(override)]
    async fn write(
        this: &RecordSet<AccountingFeatureMixin>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        require_change(this.as_records(), tx).await?;
        sup.call(tx, this.as_records(), (vals,)).await
    }

    #[method(override)]
    async fn unlink(
        this: &RecordSet<AccountingFeatureMixin>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<()> {
        require_change(this.as_records(), tx).await?;
        sup.call(tx, this.as_records(), ()).await
    }
}

// Analytic plans, accounts, combination rules and items are also used by native vendor-bill
// dimensions and other addons. Only the dedicated allocation and SKF models use this mixin.
use erp_addon_analytic::{
    AccountAnalyticSkf, AccountAnalyticSkfLine,
    allocation::{
        AccountCostAllocationCycle, AccountCostAllocationReceiver, AccountCostAllocationRule,
    },
};

#[extend(AccountAnalyticSkf, addon = "account", inherit = [AccountingFeatureMixin])]
struct AccountAnalyticSkfGate {}

#[extend(AccountAnalyticSkfLine, addon = "account", inherit = [AccountingFeatureMixin])]
struct AccountAnalyticSkfLineGate {}

#[extend(AccountCostAllocationCycle, addon = "account", inherit = [AccountingFeatureMixin])]
struct AccountCostAllocationCycleGate {}

#[extend(AccountCostAllocationReceiver, addon = "account", inherit = [AccountingFeatureMixin])]
struct AccountCostAllocationReceiverGate {}

#[extend(AccountCostAllocationRule, addon = "account", inherit = [AccountingFeatureMixin])]
struct AccountCostAllocationRuleGate {}

/// Apply an accounting feature to a newly supplied commercial document dimension.
/// Field constraints see resolved context and persisted defaults, imports and nested lines.
/// Empty assignments are always legitimate, including when clearing an old allocation.
///
/// # Errors
/// Returns the ordinary field read errors or a disabled Accounting feature.
pub async fn check_commercial_dimension(
    tx: &mut Transaction,
    lines: &Records,
    field: &str,
) -> Result<()> {
    let group = match field {
        "analytic_account_id" | "analytic_distribution" => crate::COST_CENTER_GROUP,
        "asset_id" => crate::ASSET_CIP_GROUP,
        _ => {
            return Err(Error::programming(format!(
                "Unknown commercial dimension '{field}'."
            )));
        }
    };
    if lines.values(tx, field).await?.iter().any(Value::is_truthy) {
        require_feature(tx, group).await?;
    }
    Ok(())
}

#[cfg(test)]
mod activation_tests {
    use super::*;

    #[test]
    fn finance_entry_points_follow_their_feature_and_shared_dimension_masters_follow_either() {
        let gate = |id: &str| {
            FEATURE_GATES
                .1
                .iter()
                .find(|(_, records)| records.contains(&id))
                .map(|(feature, _)| *feature)
        };
        let shared = Feature::Any(&[
            Feature::Group(crate::COST_CENTER_GROUP),
            Feature::CompanyField("native_bill_dimensions"),
        ]);
        for id in [
            "account.action_analytic_line",
            "account.action_analytic_plan",
            "account.action_analytic_account",
            "account.action_analytic_blocked_pairs",
        ] {
            assert_eq!(gate(id), Some(shared));
        }
        for (id, feature) in [
            (
                "account.action_account_asset",
                Feature::Group(crate::ASSET_CIP_GROUP),
            ),
            (
                "account.action_account_budget_reservation",
                Feature::Group(crate::BUDGET_AVC_GROUP),
            ),
            (
                "account.action_consolidation_run",
                Feature::Group(crate::CONSOLIDATION_GROUP),
            ),
            (
                "account.action_cost_allocation_run",
                Feature::Group(crate::COST_CENTER_GROUP),
            ),
            (
                "account.action_account_cash_rounding",
                Feature::CompanyField("account_cash_rounding_enabled"),
            ),
        ] {
            assert_eq!(gate(id), Some(feature));
        }
        assert_eq!(gate("account.action_move_out_invoice_type"), None);
    }

    #[test]
    fn exclusive_accounting_mutations_have_a_feature_owner() {
        for (model, group) in [
            ("account.asset.depreciation.run", crate::ASSET_CIP_GROUP),
            ("account.budget.amendment.line", crate::BUDGET_AVC_GROUP),
            ("account.cost.allocation.cycle", crate::COST_CENTER_GROUP),
            ("account.consolidation.group", crate::CONSOLIDATION_GROUP),
        ] {
            assert_eq!(owning_feature(model).unwrap(), group);
        }
        assert!(owning_feature("account.move").is_err());
    }
}
