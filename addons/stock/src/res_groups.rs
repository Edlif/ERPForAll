// SPDX-License-Identifier: MIT OR Apache-2.0
//! Inventory feature identities compose with the base and catalog light-group classification.

use erp_addon_base::ResGroups;
use erp_sdk::prelude::*;
use erp_sdk::settings::Feature;
use std::collections::BTreeSet;

#[extend(ResGroups, addon = "stock")]
struct StockGroups {}

#[methods(ResGroups, addon = "stock")]
impl StockGroups {
    #[method(override)]
    async fn write(
        this: &RecordSet<ResGroups>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        let implied_changed = vals.contains("implied_ids")
            || vals.commands("implied_ids").is_some()
            || vals.contains("implied_by_ids")
            || vals.commands("implied_by_ids").is_some();
        if !implied_changed {
            return sup.call(tx, this.as_records(), (vals,)).await;
        }
        let locations = Feature::Group(crate::features::LOCATIONS);
        let routes = Feature::Group(crate::features::ROUTES);
        let switches = BTreeSet::from([locations, routes]);
        tx.flush().await?;
        let before =
            erp_addon_base::feature_gate::disabled_features(this.env(), tx, &switches).await?;
        sup.call(tx, this.as_records(), (vals,)).await?;
        tx.flush().await?;
        let after =
            erp_addon_base::feature_gate::disabled_features(this.env(), tx, &switches).await?;
        if !after.is_subset(&before) {
            let multi_step = tx
                .query(
                    "SELECT 1 FROM stock_warehouse WHERE active AND \
                     (reception_steps <> 'one_step' OR delivery_steps <> 'ship_only') LIMIT 1",
                    &[],
                )
                .await?;
            if !multi_step.is_empty() {
                return Err(Error::validation(
                    "Set active warehouses to one-step receipts and deliveries before turning off Multiple locations or Advanced routes.",
                ));
            }
        }
        // Only a location switch transition changes generated operation types. Other group
        // edits preserve a warehouse manager's decision to archive one.
        if before.contains(&locations) != after.contains(&locations) {
            let enabled = !after.contains(&locations);
            tx.execute(
                "UPDATE stock_picking_type pt \
                     SET active = $1 \
                     FROM stock_warehouse w \
                     WHERE w.int_type_id = pt.id AND w.active IS TRUE AND pt.active IS DISTINCT FROM $1",
                &[&enabled],
            )
            .await?;
            tx.invalidate_model("stock.picking.type", Some(&["active"]))
                .await?;
        }
        Ok(())
    }

    #[method(override)]
    async fn _get_light_group_xmlids(
        this: &RecordSet<ResGroups>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<Vec<String>> {
        let mut groups: Vec<String> = sup.call(tx, this.as_records(), ()).await?;
        // Structural group identities, not configurable policy values. Administrators edit
        // memberships and implications on the group records; this hook classifies feature groups.
        for xmlid in [
            "stock.group_production_lot",
            "stock.group_adv_location",
            "stock.group_stock_multi_locations",
            "stock.group_stock_picking_batch",
            "stock.group_tracking_lot",
            "stock.group_tracking_owner",
            "stock.group_lot_on_delivery_slip",
            "stock.group_stock_lot_print_gs1",
            "stock.group_stock_sign_delivery",
            "stock.group_warning_stock",
        ] {
            if !groups.iter().any(|id| id == xmlid) {
                groups.push(xmlid.to_owned());
            }
        }
        Ok(groups)
    }

    /// Reclassify after the manifest has published the inventory group identities, including
    /// upgrades. This installation service exposes no RPC method and grants no permissions.
    #[method]
    #[data_callable(model)]
    async fn _stock_reclassify_light_groups(
        this: &RecordSet<ResGroups>,
        tx: &mut Transaction,
    ) -> Result<()> {
        this.as_records()
            .call::<(), ()>(tx, "_apply_group_regular", ())
            .await
    }
}
