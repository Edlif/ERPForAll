// SPDX-License-Identifier: MIT OR Apache-2.0
//! Validate the stock reports with and without the optional lot expiry addon, offline.
use erp_data::{DataOperation, parse_xml_str};
use erp_report::{ReportLimits, validate_arch};
use erp_views::{ViewCatalogue, ViewDescriptor};

#[test]
fn delivery_lot_details_and_optional_expiry_fit_the_print_profile()
-> Result<(), Box<dyn std::error::Error>> {
    let mut views = Vec::new();
    let mut ids = std::collections::BTreeMap::new();
    let quantities = "stock.report_picking_quantities";
    let delivery = "stock.report_deliveryslip_document";
    for (addon, xml) in [
        (
            "stock",
            include_str!("../../../addons/stock/views/stock_reports.xml"),
        ),
        (
            "product_expiry",
            include_str!("../../../addons/product_expiry/views/product_expiry_views.xml"),
        ),
    ] {
        for op in parse_xml_str(xml, "stock-print.xml", addon, false)? {
            let DataOperation::Template(template) = op else {
                continue;
            };
            let key = template.full_id();
            let parent = template.inherit_id().map(|id| id.complete_name(addon));
            if ![quantities, delivery].contains(&parent.as_deref().unwrap_or(key)) {
                continue;
            }
            let id = i64::try_from(views.len())? + 1;
            let mut view = ViewDescriptor::new(id, key, "", template.arch());
            if let Some(parent) = parent {
                view = view.extension_of(*ids.get(&parent).ok_or("missing stock report template")?);
            }
            views.push(view);
            ids.insert(key.to_owned(), id);
        }
        let catalogue = ViewCatalogue::new(views.clone())?;
        for key in [quantities, delivery] {
            let merged =
                catalogue.combine(*ids.get(key).ok_or("missing stock report to validate")?)?;
            validate_arch(key, merged.arch(), ReportLimits::default())?;
            let marker = if key == quantities {
                "line.expiration_date"
            } else {
                "o.print_expiry"
            };
            assert_eq!(
                merged.to_xml().contains(marker),
                addon == "product_expiry",
                "{key}"
            );
        }
    }
    Ok(())
}
