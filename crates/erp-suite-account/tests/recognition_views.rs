// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::unwrap_used, reason = "integration fixture")]
#[allow(dead_code, reason = "shared installation fixture")]
mod installed;
#[path = "../../../testdata/native_view_layouts.rs"]
#[allow(dead_code, reason = "shared fixture also supports complete XML files")]
mod native_view_layouts;

use erp_addon_web::metadata_test_support::test_get_views;
use erp_sdk::{SUPERUSER_ID, UserId, Value, serde_json::json};
use installed::xml_id;

#[test]
fn recurring_period_and_manual_deferral_run_views_render() -> Result<(), Box<dyn std::error::Error>>
{
    let registry = erp_sdk::RegistryBuilder::new([
        &erp_addon_base::ADDON,
        &erp_addon_web::ADDON,
        &erp_addon_uom::ADDON,
        &erp_addon_product::ADDON,
        &erp_addon_analytic::ADDON,
        &erp_addon_account::ADDON,
    ])
    .require_sql_objects([&erp_addon_account::reconcile::history_guard::MANIFEST])
    .build()?;
    native_view_layouts::check(
        registry,
        &[
            (
                "account",
                "security/account_security.xml",
                include_str!("../../../addons/account/security/account_security.xml"),
            ),
            (
                "account",
                "views/account_recurring_views.xml",
                include_str!("../../../addons/account/views/account_recurring_views.xml"),
            ),
        ],
        13,
    )
}

/// The original installments of an imported invoice are a JSON document, which only the `json` widget draws.
#[test]
fn accounting_managers_see_the_original_installments_of_an_invoice() {
    installed::big_stack(|| async {
        let (db, orm) = installed::install("account").await;
        let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
            .await
            .unwrap();
        let company = xml_id(&mut tx, "base", "main_company").await;
        let form = xml_id(&mut tx, "account", "view_invoice_form").await;
        let mut users = Vec::new();
        for (role, widget) in [("manager", Some("json")), ("user", None)] {
            let group = xml_id(&mut tx, "account", &format!("group_account_{role}")).await;
            let user = installed::user(&mut tx, company, group, role).await;
            users.push((user, widget));
        }
        tx.commit().await.unwrap();
        drop(tx);
        let policy = installed::policy_orm(&db, &orm).await;
        for (user, widget) in users {
            let mut tx = policy.begin(UserId::new(user).unwrap()).await.unwrap();
            let views = test_get_views(
                &tx.env(),
                &mut tx,
                "account.move",
                vec![Value::list([Value::Int(form), Value::str("form")])],
                32 * 1024 * 1024,
            )
            .await
            .unwrap();
            let nodes = json!(views.views[0].nodes);
            let shown = nodes
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["field"]["name"] == "issued_installments");
            assert_eq!(shown.map(|node| node["widget"].as_str().unwrap()), widget);
            tx.rollback().await.unwrap();
        }
    });
}

/// Every view of invoices and bills, with the service period and the taxes at their own rate, and the company's
/// deferral policy.
#[test]
fn invoice_and_company_views_render() -> Result<(), Box<dyn std::error::Error>> {
    let registry = erp_sdk::RegistryBuilder::new([
        &erp_addon_base::ADDON,
        &erp_addon_web::ADDON,
        &erp_addon_uom::ADDON,
        &erp_addon_product::ADDON,
        &erp_addon_analytic::ADDON,
        &erp_addon_account::ADDON,
    ])
    .require_sql_objects([&erp_addon_account::reconcile::history_guard::MANIFEST])
    .build()?;
    native_view_layouts::check_matching(
        registry,
        &[
            (
                "base",
                "data/bootstrap_groups.xml",
                include_str!("../../../addons/base/data/bootstrap_groups.xml"),
            ),
            (
                "account",
                "security/account_security.xml",
                include_str!("../../../addons/account/security/account_security.xml"),
            ),
            (
                "account",
                "views/account_invoice_views.xml",
                include_str!("../../../addons/account/views/account_invoice_views.xml"),
            ),
            (
                "account",
                "views/res_company_views.xml",
                include_str!("../../../addons/account/views/res_company_views.xml"),
            ),
        ],
        8,
        // the button on the partner form extends a view of `base`
        |name| name != "account.res_partner_form_account_invoices_button",
    )
}

/// The Deferral Scheduler's switch, reason field and filter apply to the forms they extend.
#[test]
fn the_deferral_scheduler_extends_the_company_and_schedule_views()
-> Result<(), Box<dyn std::error::Error>> {
    let registry = erp_sdk::RegistryBuilder::new([
        &erp_addon_base::ADDON,
        &erp_addon_web::ADDON,
        &erp_addon_uom::ADDON,
        &erp_addon_product::ADDON,
        &erp_addon_analytic::ADDON,
        &erp_addon_account::ADDON,
        &erp_addon_account_deferral_scheduler::ADDON,
    ])
    .require_sql_objects([&erp_addon_account::reconcile::history_guard::MANIFEST])
    .build()?;
    let views = [
        "account.company_accounting_form",
        "account.view_account_recurring_entry_form",
        "account.view_account_recurring_entry_search",
        "account_deferral_scheduler.company_accounting_form_auto_post",
        "account_deferral_scheduler.recurring_entry_form_post_error",
        "account_deferral_scheduler.recurring_entry_search_post_error",
    ];
    native_view_layouts::check_matching(
        registry,
        &[
            (
                "base",
                "data/bootstrap_groups.xml",
                include_str!("../../../addons/base/data/bootstrap_groups.xml"),
            ),
            (
                "account",
                "security/account_security.xml",
                include_str!("../../../addons/account/security/account_security.xml"),
            ),
            (
                "account",
                "views/res_company_views.xml",
                include_str!("../../../addons/account/views/res_company_views.xml"),
            ),
            (
                "account",
                "views/account_recurring_views.xml",
                include_str!("../../../addons/account/views/account_recurring_views.xml"),
            ),
            (
                "account_deferral_scheduler",
                "views/deferral_scheduler_views.xml",
                include_str!(
                    "../../../addons/account_deferral_scheduler/views/deferral_scheduler_views.xml"
                ),
            ),
        ],
        views.len(),
        |name| views.contains(&name),
    )
}

/// A view that names an icon the web client does not ship keeps the whole form from opening
/// ("Unknown button icon"), which no server-side view check notices.
#[test]
fn accounting_views_name_icons_the_web_client_ships() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut seen = 0;
    let views = ["account", "account_exceptions"]
        .into_iter()
        .flat_map(|addon| std::fs::read_dir(root.join(format!("addons/{addon}/views"))).unwrap());
    for entry in views {
        let path = entry.unwrap().path();
        let xml = std::fs::read_to_string(&path).unwrap();
        for part in xml.split("lucide:").skip(1) {
            let name: String = part
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
                .collect();
            let icon = root
                .join("web/vendor/lucide/icons")
                .join(format!("{name}.svg"));
            assert!(
                icon.is_file(),
                "{}: the web client does not ship the icon {name}",
                path.display()
            );
            seen += 1;
        }
    }
    assert!(seen > 0, "no icon found in the accounting views");
}
