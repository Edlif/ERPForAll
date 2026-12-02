// SPDX-License-Identifier: MIT OR Apache-2.0
//! Inventory options gate the management workflows. Stock balances and historical documents
//! keep their original dimensions even after an option is switched off.

use erp_addon_base::feature_gate::group_enabled;
use erp_sdk::prelude::*;
use erp_sdk::settings::Feature;

pub(crate) const LOCATIONS: &str = "stock.group_stock_multi_locations";
pub(crate) const ROUTES: &str = "stock.group_adv_location";
pub(crate) const LOTS: &str = "stock.group_production_lot";
pub(crate) const PACKAGES: &str = "stock.group_tracking_lot";
pub(crate) const OWNERS: &str = "stock.group_tracking_owner";
pub(crate) const BATCH: &str = "stock.group_stock_picking_batch";
pub(crate) const SIGNATURE: &str = "stock.group_stock_sign_delivery";

erp_sdk::feature_gates!(&[
    (
        Feature::Group(LOCATIONS),
        &[
            "stock.menu_stock_internal",
            "stock.action_picking_tree_internal",
            "stock.menu_stock_location",
            "stock.action_stock_location",
            "stock.menu_stock_storage_category",
            "stock.action_stock_storage_category",
            "stock.menu_stock_putaway_rule",
            "stock.action_stock_putaway_rule",
        ]
    ),
    (
        Feature::Group(ROUTES),
        &[
            "stock.menu_stock_route",
            "stock.action_stock_route",
            "stock.menu_stock_rule",
            "stock.action_stock_rule",
        ]
    ),
    (
        Feature::Group(LOTS),
        &["stock.menu_stock_lot", "stock.action_stock_lot"]
    ),
    (
        Feature::Group(PACKAGES),
        &[
            "stock.menu_stock_package",
            "stock.action_stock_package",
            "stock.menu_stock_package_type",
            "stock.action_stock_package_type",
        ]
    ),
    (
        Feature::Group("stock.group_stock_lot_print_gs1"),
        &["stock.action_report_lot_label_gs1"]
    ),
    (
        Feature::Group(BATCH),
        &[
            "stock.menu_stock_picking_batch",
            "stock.action_picking_batch"
        ]
    ),
]);

pub(crate) async fn require(
    env: &Env,
    tx: &mut Transaction,
    group: &str,
    label: &str,
) -> Result<()> {
    // A sudo operation on behalf of a user is still subject to the switch.
    if system_maintenance(env)
        || (group_enabled(tx, group).await? && tx.has_group(&env.sudo(false), group).await?)
    {
        return Ok(());
    }
    Err(Error::access(format!(
        "Enable {label} in Inventory settings to use this feature."
    )))
}

fn system_maintenance(env: &Env) -> bool {
    env.principal().kind() == erp_sdk::PrincipalKind::System && env.su()
}

/// The ordinary workflow has already checked its caller and constructs these values itself:
/// generated warehouse topology and the internal movement document of a bundle assembly.
/// Keep the original ACLs. A client cannot supply this one-use transaction marker.
#[derive(Default)]
struct DerivedCreate(std::sync::Arc<std::sync::atomic::AtomicUsize>);

pub(crate) async fn create_derived(
    model: &Records,
    tx: &mut Transaction,
    values: Vec<RawVals>,
) -> Result<Records> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Reset(std::sync::Arc<AtomicUsize>, usize);
    impl Drop for Reset {
        fn drop(&mut self) {
            self.0.store(self.1, Ordering::Relaxed);
        }
    }
    let marker = tx.extension::<DerivedCreate>().0.clone();
    let previous = marker.swap(model.model_id().index() + 1, Ordering::Relaxed);
    let _reset = Reset(marker, previous);
    model.create(tx, values).await
}

pub(crate) async fn require_create(
    records: &Records,
    tx: &mut Transaction,
    group: &str,
    label: &str,
) -> Result<()> {
    use std::sync::atomic::Ordering;
    if tx
        .extension::<DerivedCreate>()
        .0
        .compare_exchange(
            records.model_id().index() + 1,
            0,
            Ordering::Relaxed,
            Ordering::Relaxed,
        )
        .is_ok()
    {
        return Ok(());
    }
    require(records.env(), tx, group, label).await
}

macro_rules! gated_master {
    ($module:ident, $ty:ident, $group:ident, $label:literal $(, $fields:expr)?) => {
        mod $module {
            use super::*;
            use crate::$ty;

            #[methods($ty, addon = "stock")]
            impl $ty {
                #[method(override)]
                async fn create(
                    this: &RecordSet<$ty>,
                    tx: &mut Transaction,
                    values: Vec<RawVals>,
                    sup: Super,
                ) -> Result<Records> {
                    require(this.env(), tx, $group, $label).await?;
                    $(check_inputs(this.as_records(), tx, &values, true, $fields).await?;)?
                    sup.call(tx, this.as_records(), (values,)).await
                }

                #[method(override)]
                async fn write(
                    this: &RecordSet<$ty>,
                    tx: &mut Transaction,
                    values: RawVals,
                    sup: Super,
                ) -> Result<()> {
                    require(this.env(), tx, $group, $label).await?;
                    $(check_inputs(this.as_records(), tx, std::slice::from_ref(&values), false, $fields).await?;)?
                    sup.call(tx, this.as_records(), (values,)).await
                }

                #[method(override)]
                async fn unlink(
                    this: &RecordSet<$ty>,
                    tx: &mut Transaction,
                    sup: Super,
                ) -> Result<()> {
                    require(this.env(), tx, $group, $label).await?;
                    sup.call(tx, this.as_records(), ()).await
                }

                #[method(override)]
                async fn upsert(
                    this: &RecordSet<$ty>,
                    tx: &mut Transaction,
                    call: erp_sdk::UpsertCall,
                    sup: Super,
                ) -> Result<erp_sdk::UpsertResult> {
                    require(this.env(), tx, $group, $label).await?;
                    $(check_inputs(this.as_records(), tx, call.rows(), true, $fields).await?;)?
                    sup.call(tx, this.as_records(), (call,)).await
                }
            }
        }
    };
}

gated_master!(lot, StockLot, LOTS, "Company-wide lot tracking");
gated_master!(
    serial_line,
    StockMoveLineSerial,
    LOTS,
    "Company-wide lot tracking",
    &[
        ("package_id", PACKAGES, "Packages"),
        ("result_package_id", PACKAGES, "Packages"),
        ("owner_id", OWNERS, "Consignment")
    ]
);
gated_master!(
    package_type,
    StockPackageType,
    PACKAGES,
    "Packages",
    ROUTE_ASSIGNMENT
);
gated_master!(
    storage_category,
    StockStorageCategory,
    LOCATIONS,
    "Multiple locations"
);
gated_master!(
    storage_capacity,
    StockStorageCategoryCapacity,
    LOCATIONS,
    "Multiple locations"
);
gated_master!(putaway, StockPutawayRule, LOCATIONS, "Multiple locations");

/// Check only options actually used by the incoming data. Most warehouse operations specify no
/// optional dimension. Read missing defaults once for a batch, before any stock is reserved.
pub(crate) async fn check_inputs(
    records: &Records,
    tx: &mut Transaction,
    rows: &[RawVals],
    create: bool,
    fields: &[(&str, &str, &str)],
) -> Result<()> {
    if system_maintenance(records.env()) || rows.is_empty() {
        return Ok(());
    }
    let missing: Vec<_> = fields
        .iter()
        .map(|(field, _, _)| *field)
        .filter(|field| {
            create
                && rows
                    .iter()
                    .any(|row| !row.contains(field) && row.commands(field).is_none())
        })
        .collect();
    let defaults = if missing.is_empty() {
        RawVals::new()
    } else {
        let defaults = records.default_get(tx, &missing).await?;
        records.vals_from_values(
            defaults
                .iter()
                .filter(|(field, _)| missing.contains(&field.as_str())),
        )?
    };
    let mut checked = std::collections::BTreeSet::new();
    for &(field, group, label) in fields {
        if !checked.contains(group) && rows.iter().any(|row| uses_option(row, &defaults, field)) {
            require(records.env(), tx, group, label).await?;
            checked.insert(group);
        }
    }
    Ok(())
}

fn uses_option(values: &RawVals, defaults: &RawVals, field: &str) -> bool {
    let input = if values.contains(field) || values.commands(field).is_some() {
        values
    } else {
        defaults
    };
    if let Some(commands) = input.commands(field) {
        return commands.iter().any(|command| match command {
            Command::Clear | Command::Unlink(_) => false,
            Command::Set(ids) => !ids.is_empty(),
            _ => true,
        });
    }
    match input.get(field) {
        None | Some(Cell::Null | Cell::Bool(false)) => false,
        Some(Cell::Ids(ids)) => !ids.is_empty(),
        Some(Cell::Str(value)) => {
            !value.is_empty()
                && !matches!(
                    (field, value.as_ref()),
                    ("tracking", "none")
                        | ("reception_steps", "one_step")
                        | ("delivery_steps", "ship_only")
                )
        }
        Some(_) => true,
    }
}

pub(crate) const ROUTE_ASSIGNMENT: &[(&str, &str, &str)] =
    &[("route_ids", ROUTES, "Advanced routes")];
pub(crate) const PRODUCT_FIELDS: &[(&str, &str, &str)] = &[
    ("tracking", LOTS, "Company-wide lot tracking"),
    ("route_ids", ROUTES, "Advanced routes"),
];
pub(crate) const WAREHOUSE_FIELDS: &[(&str, &str, &str)] = &[
    ("route_ids", ROUTES, "Advanced routes"),
    ("reception_steps", ROUTES, "Advanced routes"),
    ("delivery_steps", ROUTES, "Advanced routes"),
    ("reception_steps", LOCATIONS, "Multiple locations"),
    ("delivery_steps", LOCATIONS, "Multiple locations"),
];
pub(crate) const PICKING_FIELDS: &[(&str, &str, &str)] = &[
    ("signed_by", SIGNATURE, "Delivery signatures"),
    ("signature", SIGNATURE, "Delivery signatures"),
    ("owner_id", OWNERS, "Consignment"),
];
pub(crate) const LINE_FIELDS: &[(&str, &str, &str)] = &[
    ("package_id", PACKAGES, "Packages"),
    ("result_package_id", PACKAGES, "Packages"),
    ("owner_id", OWNERS, "Consignment"),
    ("lot_id", LOTS, "Company-wide lot tracking"),
    ("lot_name", LOTS, "Company-wide lot tracking"),
];
pub(crate) const SCRAP_FIELDS: &[(&str, &str, &str)] = &[
    ("package_id", PACKAGES, "Packages"),
    ("owner_id", OWNERS, "Consignment"),
    ("lot_id", LOTS, "Company-wide lot tracking"),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_empty_route_selection_keeps_the_one_step_workflow_available() {
        for ids in [vec![], RecId::from_real(7).into_iter().collect()] {
            let selected = RawVals::new().set_cell("route_ids", Cell::Ids(ids.clone().into()));
            assert_eq!(
                uses_option(&selected, &RawVals::new(), "route_ids"),
                !ids.is_empty()
            );
            assert_eq!(
                uses_option(&RawVals::new(), &selected, "route_ids"),
                !ids.is_empty()
            );
        }
    }

    #[test]
    fn optional_inputs_check_effective_values_including_defaults() {
        let defaults = RawVals::new()
            .set_cell("owner_id", Cell::Id(3))
            .set_cell("tracking", Cell::Str("none".into()))
            .set_commands("route_ids", [Command::create(RawVals::new())]);
        let vals = RawVals::new();
        assert!(uses_option(&vals, &defaults, "owner_id"));
        assert!(!uses_option(&vals, &defaults, "tracking"));
        assert!(!uses_option(&vals, &defaults, "package_id"));
        assert!(uses_option(&vals, &defaults, "route_ids"));
        assert!(!uses_option(
            &RawVals::new().set_commands("route_ids", [Command::Set(vec![])]),
            &defaults,
            "route_ids"
        ));
        assert!(!uses_option(
            &RawVals::new().set_cell("owner_id", Cell::Null),
            &defaults,
            "owner_id"
        ));
        assert!(uses_option(
            &RawVals::new().set_cell("tracking", Cell::Str("serial".into())),
            &defaults,
            "tracking"
        ));
    }
}
