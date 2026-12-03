// SPDX-License-Identifier: MIT OR Apache-2.0
//! Administrator links to provider metadata and company routing in General Settings.
use erp_sdk::prelude::*;
use erp_sdk::settings::{PanelItemDecl, PanelItemValue, ScopeKind, SettingsScope};

fn items() -> Result<Vec<PanelItemDecl>> {
    let mut items = [
        (
            "ai_base.providers",
            "Providers",
            "ai_base.provider_menu",
            10,
        ),
        ("ai_base.routes", "Company routes", "ai_base.route_menu", 20),
        ("ai_base.budgets", "Budgets", "ai_base.budget_menu", 30),
        ("ai_base.usage", "Usage", "ai_base.usage_menu", 40),
    ]
    .into_iter()
    .map(|(key, label, menu, order)| {
        PanelItemDecl::menu_link(key, label, menu)?
            .app("base")?
            .block("AI")?
            .sequence(order)
            .scope(ScopeKind::Global)
            .access(&["base.group_system"])
    })
    .collect::<Result<Vec<_>>>()?;
    for (key, label, target, order) in [
        (
            "ai_base.company_routes",
            "Company routes",
            "ai_base.settings_company_routes",
            20,
        ),
        (
            "ai_base.company_budgets",
            "Budgets",
            "ai_base.settings_company_budgets",
            30,
        ),
    ] {
        items.push(
            PanelItemDecl::action_link(key, label, target, false)?
                .app("base")?
                .block("AI")?
                .sequence(order)
                .scope(ScopeKind::Company)
                .access(&["base.group_system"])?,
        );
    }
    Ok(items)
}

// The Settings service resolves static menu links with the caller's access rules.
fn resolve<'a>(
    _: &'a Env,
    _: &'a mut Transaction,
    _: &'a SettingsScope,
    key: &'a str,
) -> erp_sdk::BoxFuture<'a, Result<PanelItemValue>> {
    Box::pin(async move {
        Err(Error::programming(format!(
            "AI settings have no dynamic value for {key}."
        )))
    })
}
erp_sdk::settings_panel_items!(items, resolve);

#[test]
fn company_setup_links_belong_to_the_company_scope() -> Result<()> {
    let links = items()?;
    for key in ["ai_base.company_routes", "ai_base.company_budgets"] {
        let item = links.iter().find(|item| item.key() == key).ok_or_else(|| {
            Error::programming(format!("Missing company configuration link {key}"))
        })?;
        assert!(item.shows_in(ScopeKind::Company));
        assert!(!item.shows_in(ScopeKind::Global));
        assert_eq!(item.read_groups(), &["base.group_system"]);
    }
    Ok(())
}
