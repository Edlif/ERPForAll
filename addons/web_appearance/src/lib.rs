// SPDX-License-Identifier: MIT OR Apache-2.0
//! Web Appearance: the theme and the background of the web client per company, with each user's own choice in My
//! Preferences. The database theme (`web.active_theme`) stays the fallback; the client side in `static/` asks
//! `res.users.erp_appearance` once per page and applies the narrowest choice.

erp_sdk::addon!(name = "web_appearance", depends = ["base", "web"]);

mod company;
mod user;

/// `web_appearance.theme_choice`: a text field shown as a choice of the installed themes.
#[erp_sdk::__private::linkme::distributed_slice(erp_sdk::views::FIELD_WIDGETS)]
#[linkme(crate = erp_sdk::__private::linkme)]
static THEME_CHOICE_WIDGET: erp_sdk::views::WidgetDecl =
    erp_sdk::views::WidgetDecl::new("web_appearance.theme_choice", &["char"]);
