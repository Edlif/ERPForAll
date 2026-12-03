// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pure metadata checks; these do not open a database.
#![allow(clippy::expect_used, reason = "registry metadata assertions")]
#[path = "common/native.rs"]
mod native;
use erp_data::{DataOperation, FieldValue, parse_xml_str};
use erp_modules::Manifest;
use erp_orm::dispatch::Dispatch;
use erp_sdk::RegistryBuilder;
use erp_views::{OwnerBoundViewTypes, ViewCatalogue, ViewDescriptor};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
#[test]
fn manufactured_inputs_outputs_and_transactions_compose_with_stock() {
    let registry = std::sync::Arc::new(
        RegistryBuilder::new(
            native::linked()
                .expect("native manufacturing provider")
                .into_iter()
                .chain([&erp_data::model_data::ADDON]),
        )
        .with_decls(
            erp_modules::base_models::DECLS
                .iter()
                .copied()
                .chain([&erp_data::IR_MODEL_DATA]),
        )
        .require_sql_objects([
            &erp_addon_account::reconcile::history_guard::MANIFEST,
            &erp_addon_stock::schema_guards::MANIFEST,
            &erp_addon_stock_account::history_guards::MANIFEST,
            &erp_addon_valuation::MANIFEST,
        ])
        .build()
        .expect("manufacturing registry"),
    );
    let dispatch = Dispatch::build(&registry, &erp_modules::base_models::IMPLS)
        .expect("manufacturing method resolution");
    layouts(registry.clone(), &dispatch).expect("manufacturing views");
    for (name, fields) in [
        (
            "mrp.production",
            &[
                "state",
                "bom_id",
                "warehouse_id",
                "material_ids",
                "workorder_ids",
                "event_ids",
            ][..],
        ),
        (
            "mrp.bom",
            &[
                "revision",
                "effective_from",
                "effective_to",
                "line_ids",
                "operation_ids",
            ],
        ),
        (
            "mrp.event",
            &[
                "production_id",
                "material_id",
                "original_id",
                "move_id",
                "lot_id",
            ],
        ),
        (
            "mrp.workorder",
            &["actual_minutes", "planned_start", "planned_end"],
        ),
    ] {
        let model = registry.model(name).expect("installed manufacturing model");
        for field in fields {
            assert!(model.field(field).is_some(), "{name}.{field}");
        }
    }
}

fn layouts(
    registry: std::sync::Arc<erp_sdk::Registry>,
    dispatch: &Dispatch,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut renderers = Vec::from(erp_addon_web::view_type_contributions());
    renderers.extend(erp_addon_web_gantt::view_type_contributions());
    renderers.extend(erp_addon_web_grid::view_type_contributions());
    let renderers = OwnerBoundViewTypes::bind(registry.clone(), &renderers)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons");
    let mut layouts = 0;
    let mut views = BTreeMap::new();
    let mut roots = BTreeSet::new();
    let mut errors = Vec::new();
    for addon in native::linked()
        .expect("native manufacturing provider")
        .iter()
        .map(|descriptor| descriptor.name)
        .chain(["manufacturing"])
    {
        let owned = addon.starts_with("mrp") || addon == "manufacturing";
        let folder = root.join(addon);
        let manifest =
            Manifest::from_toml(addon, &fs::read_to_string(folder.join("manifest.toml"))?)?;
        for file in manifest
            .data()
            .iter()
            .chain(manifest.demo())
            .filter(|file| file.ends_with(".xml"))
        {
            let path = folder.join(file);
            for op in parse_xml_str(
                &fs::read_to_string(&path)?,
                &path.display().to_string(),
                addon,
                false,
            )? {
                let DataOperation::Record(row) = op else {
                    continue;
                };
                if owned {
                    let model = registry.model(row.model()).ok_or_else(|| {
                        format!("Unknown model {} in {}", row.model(), path.display())
                    })?;
                    for f in row.fields() {
                        assert!(
                            model.field(f.name()).is_some(),
                            "Unknown {}.{} in {}",
                            model.name,
                            f.name(),
                            path.display()
                        );
                    }
                }
                if row.model() != "ir.ui.view" {
                    continue;
                }
                let field = |key| row.field(key).map(|f| f.value());
                let (Some(FieldValue::Xml(arch)), Some(FieldValue::Text(model))) =
                    (field("arch"), field("model"))
                else {
                    continue;
                };
                let xid = row.id().ok_or("Missing view id")?.complete_name(addon);
                let parent = match field("inherit_id") {
                    Some(FieldValue::Ref(parent)) => Some(parent.complete_name(addon)),
                    None => None,
                    _ => return Err(format!("Invalid parent for {xid}").into()),
                };
                let id = i64::try_from(views.len() + 1)?;
                // Operators enter and trace manufacturing materials through the shared Inventory forms.
                let inventory_workflow = addon == "stock_barcode"
                    || matches!(
                        xid.as_str(),
                        "stock.view_stock_placement_preview_form"
                            | "stock.view_stock_putaway_rule_form"
                            | "stock.view_stock_move_form"
                            | "stock.view_stock_move_line_serial_list"
                            | "stock.view_stock_move_line_serial_form"
                            | "stock.view_stock_lot_form"
                            | "stock.view_stock_package_form"
                    );
                if owned || inventory_workflow {
                    roots.insert(xid.clone());
                }
                views.insert(xid, (id, model.clone(), arch.clone(), parent));
            }
        }
    }
    // Include the installed extensions of each manufacturing view's real, recursively resolved
    // primary. Unrelated views may depend on optional addons outside this test installation.
    let primary = |id: &str| -> Option<String> {
        let mut name = id;
        let mut seen = BTreeSet::new();
        while seen.insert(name) {
            let (_, _, _, parent) = views.get(name)?;
            if let Some(parent) = parent {
                name = parent;
            } else {
                return Some(name.to_owned());
            }
        }
        None
    };
    let roots = roots
        .iter()
        .map(|name| {
            primary(name).ok_or_else(|| format!("Missing parent or inheritance cycle for {name}"))
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    let selected: Vec<_> = views
        .iter()
        .filter(|(xid, _)| primary(xid).is_some_and(|root| roots.contains(&root)))
        .collect();
    let mut descriptors = Vec::new();
    for (xid, (id, model, arch, parent)) in &selected {
        let mut descriptor = ViewDescriptor::new(*id, xid.as_str(), model, arch);
        if let Some(p) = parent {
            descriptor = descriptor.extension_of(
                views
                    .get(p)
                    .ok_or_else(|| format!("Unknown view {p} inherited by {xid}"))?
                    .0,
            );
        }
        descriptors.push(descriptor);
    }
    let catalogue = ViewCatalogue::new(descriptors)?;
    // These actions deliberately use their own visible labels. A statistic is optional.
    // Check the real inherited forms so the inventory and manufacturing actions coexist.
    let mut navigation = BTreeMap::from([
        (
            "mrp.bom_form",
            &[("action_bom_overview", "BoM Overview")][..],
        ),
        (
            "stock.view_stock_lot_form",
            &[
                ("action_view_bin_stock", "Current Stock"),
                ("action_view_movement_history", "Movement History"),
                ("action_view_customer_deliveries", "Customer Deliveries"),
                ("action_upstream_lots", "Upstream lots"),
                ("action_downstream_lots", "Downstream lots"),
                (
                    "action_recall_deliveries",
                    "Potentially affected deliveries",
                ),
            ][..],
        ),
    ]);
    for (xid, (id, model, _, parent)) in &selected {
        if parent.is_some() {
            continue;
        }
        let mut layout = catalogue.combine(*id)?;
        let _feature_guards = layout.take_feature_attributes();
        let kind = layout.arch().root().tag();
        let (_, decl) = renderers
            .declarations()
            .find(|(_, decl)| decl.key() == kind)
            .ok_or_else(|| format!("No renderer for {kind}"))?;
        let model = registry
            .model(model)
            .ok_or_else(|| format!("Missing model for {xid}"))?;
        if let Some(actions) = navigation.remove(xid.as_str()) {
            assert_eq!(kind, "form", "{xid} must resolve to a form");
            let mut buttons = BTreeSet::new();
            let mut pending = vec![layout.arch().root()];
            while let Some(node) = pending.pop() {
                if node.tag() == "button"
                    && node.attr("type") == Some("object")
                    && let (Some(name), Some(label)) = (node.attr("name"), node.attr("string"))
                {
                    buttons.insert((name, label));
                }
                pending.extend(node.children());
            }
            for &(method, label) in actions {
                assert!(
                    buttons.contains(&(method, label)),
                    "{xid} is missing the '{label}' object button for {method}"
                );
                assert!(
                    !dispatch.targets(model.id, method).is_empty(),
                    "{xid} cannot dispatch {}.{method}",
                    model.name
                );
            }
        }
        if matches!(kind, "grid" | "gantt") {
            // These renderers supply their own lowering callbacks. Binding their declarations
            // and compiling their inherited layout still checks ownership and view composition.
            continue;
        }
        if let Err(e) =
            erp_addon_web::metadata_test_support::test_native_layout(layout.arch(), model, decl)
        {
            errors.push(format!("{xid}: {e}"));
        }
        layouts += 1;
    }
    assert!(
        navigation.is_empty(),
        "Missing composed forms for navigation: {:?}",
        navigation.keys()
    );
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    assert!(
        layouts > 25,
        "Expected manufacturing orders, engineering, execution, planning, and bridge views"
    );
    Ok(())
}
