//! Office Blue: an optional, database-wide appearance owned by an installed addon.
//! Registered declaratively via [`erp_sdk::theme_declaration!`] so it appears in the
//! centralized **General Settings → Themes** manager without creating a separate Settings tab.

erp_sdk::addon!(name = "theme_office_blue", depends = ["base", "web"]);

erp_sdk::theme_declaration!(
    id: "office-blue",
    name: "Office Blue",
    description: "Compact blue office sidebar appearance for the web client.",
    stylesheet: "static/src/theme.css",
    shell: erp_sdk::theme::ThemeShell::OfficeSidebar,
    preview_colors: ["#1d5a8a", "#eff4f8", "#ffffff"],
);

#[cfg(test)]
mod tests {
    #[test]
    fn office_blue_theme_declaration_is_valid() {
        let decl = erp_sdk::theme::THEME_CONTRIBUTIONS
            .iter()
            .find(|d| d.id == "office-blue")
            .expect("office-blue theme declaration must be registered");
        decl.validate().unwrap();
        assert_eq!(decl.addon.name, "theme_office_blue");
        assert_eq!(decl.name, "Office Blue");
        assert_eq!(
            decl.stylesheet_url(),
            "/theme_office_blue/static/src/theme.css"
        );
        assert_eq!(decl.shell, erp_sdk::theme::ThemeShell::OfficeSidebar);
    }
}
