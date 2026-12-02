// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;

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
