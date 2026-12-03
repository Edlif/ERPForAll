// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;

/// The groups the settings registry looks up by external id.
pub async fn seed(tx: &mut Transaction, cost_centers: bool) {
    for (module, name, label) in [
        ("base", "group_user", "Internal User"),
        ("base", "group_system", "Settings"),
        ("base", "group_erp_manager", "Access Rights"),
        ("account", "group_account_readonly", "Accounting Readonly"),
        ("account", "group_account_user", "Accounting User"),
        ("account", "group_account_manager", "Accounting Manager"),
        ("account", "group_budget_override", "Budget Override"),
        (
            "account",
            "group_cost_center_controlling",
            "Cost Center Controlling",
        ),
        ("account", "group_asset_cip", "Asset & CIP"),
        ("account", "group_budget_avc", "Budget AVC"),
        (
            "account",
            "group_group_consolidation",
            "Group Consolidation",
        ),
    ] {
        let gid: i64 = tx
            .query(
                "INSERT INTO res_groups (name) VALUES (jsonb_build_object('en_US', $1::text)) RETURNING id::int8",
                &[&label],
            )
            .await
            .unwrap()[0]
            .get(0);
        tx.execute(
            "INSERT INTO ir_model_data (module, name, model, res_id, noupdate) \
             VALUES ($1, $2, 'res.groups', $3, true)",
            &[&module, &name, &gid],
        )
        .await
        .unwrap();
    }
    if cost_centers {
        let inserted = tx
            .execute(
                "INSERT INTO res_groups_implied_rel(gid,hid)
             SELECT u.res_id, f.res_id FROM ir_model_data u CROSS JOIN ir_model_data f
             WHERE u.module='base' AND u.name='group_user' AND f.module='account'
               AND f.name='group_cost_center_controlling'",
                &[],
            )
            .await
            .unwrap();
        assert_eq!(inserted, 1);
    }
}
