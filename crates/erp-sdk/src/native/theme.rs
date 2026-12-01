//! Native database-wide UI theme declarations collected across theme addons.
//!
//! A theme addon registers one [`ThemeDecl`] via [`crate::theme_declaration!`]. The Settings
//! service (`erp_addon_base::ir_config_setting`) discovers installed and available theme addons
//! from [`THEME_CONTRIBUTIONS`] and stores the single active theme id in
//! [`ACTIVE_THEME_SETTING_KEY`] (`web.active_theme`), preventing per-theme Settings tabs and
//! conflicting multi-theme selections.

use erp_fields::{Error, Result};

/// Built-in default theme identifier (owned by `web`, always available).
pub const DEFAULT_THEME_ID: &str = "default";

/// Single global setting key storing the active database theme identifier.
pub const ACTIVE_THEME_SETTING_KEY: &str = "web.active_theme";

/// Shell layout style paired with a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ThemeShell {
    /// Standard top app-bar shell (compatible with the default Apple Liquid Glass layout).
    Topbar,
    /// Classic left-sidebar office shell (sets `data-office-theme` on `<html>`).
    OfficeSidebar,
}

/// Static declaration for an optional addon-provided UI theme.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct ThemeDecl {
    /// Native addon identity that owns this theme and its stylesheet.
    pub addon: &'static crate::AddonDescriptor,
    /// Stable theme identifier (`^[a-z][a-z0-9-]{0,63}$`, never `"default"`).
    pub id: &'static str,
    /// Human-readable title shown in General Settings → Themes.
    pub name: &'static str,
    /// Concise summary shown on the theme card.
    pub description: &'static str,
    /// Relative asset path declared in the addon's `static/dist/manifest.json`
    /// (for example `"static/src/theme.css"`).
    pub stylesheet: &'static str,
    /// Shell layout paired with this theme.
    pub shell: ThemeShell,
    /// Three hex swatch colors `[primary, canvas, surface]` rendered in the Settings preview card.
    pub preview_colors: [&'static str; 3],
}

impl ThemeDecl {
    /// Construct a theme declaration bound to a native addon descriptor.
    #[must_use]
    pub const fn new(
        addon: &'static crate::AddonDescriptor,
        id: &'static str,
        name: &'static str,
        description: &'static str,
        stylesheet: &'static str,
        shell: ThemeShell,
        preview_colors: [&'static str; 3],
    ) -> Self {
        Self {
            addon,
            id,
            name,
            description,
            stylesheet,
            shell,
            preview_colors,
        }
    }

    /// Public stylesheet URL served from the tenant's admitted asset bundle.
    #[must_use]
    pub fn stylesheet_url(&self) -> String {
        format!("/{}/{}", self.addon.name, self.stylesheet)
    }

    /// Validate token syntax, bounds and preview colors.
    ///
    /// # Errors
    /// `Validation` when any declared field violates theme identifier, path or color rules.
    pub fn validate(&self) -> Result<()> {
        if self.id == DEFAULT_THEME_ID || !is_valid_theme_id(self.id) {
            return Err(Error::validation(format!(
                "Invalid theme identifier '{}' declared by addon '{}'.",
                self.id, self.addon.name
            )));
        }
        if self.name.is_empty() || self.name.len() > 128 || self.name.chars().any(char::is_control)
        {
            return Err(Error::validation(format!(
                "Invalid theme name declared by addon '{}'.",
                self.addon.name
            )));
        }
        if self.description.is_empty()
            || self.description.len() > 256
            || self.description.chars().any(char::is_control)
        {
            return Err(Error::validation(format!(
                "Invalid theme description declared by addon '{}'.",
                self.addon.name
            )));
        }
        if !is_valid_stylesheet_path(self.stylesheet) {
            return Err(Error::validation(format!(
                "Invalid theme stylesheet path '{}' declared by addon '{}'.",
                self.stylesheet, self.addon.name
            )));
        }
        if self
            .preview_colors
            .iter()
            .any(|hex| !is_valid_hex_color(hex))
        {
            return Err(Error::validation(format!(
                "Invalid theme preview colors declared by addon '{}'.",
                self.addon.name
            )));
        }
        Ok(())
    }
}

/// Validate a non-default theme token (`^[a-z][a-z0-9-]{0,63}$`).
#[must_use]
pub fn is_valid_theme_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 || !bytes[0].is_ascii_lowercase() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn is_valid_stylesheet_path(path: &str) -> bool {
    if path.is_empty()
        || path.len() > 256
        || path.starts_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || !path.starts_with("static/")
        || !path.ends_with(".css")
    {
        return false;
    }
    path.split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn is_valid_hex_color(color: &str) -> bool {
    let bytes = color.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

/// Every native addon-declared theme linked into the application.
///
/// Merely linking an addon does not install it; runtime consumers filter by installed addons
/// (and use the process addon catalogue to identify installable themes).
#[linkme::distributed_slice]
pub static THEME_CONTRIBUTIONS: [ThemeDecl];

/// Register this addon's UI theme using its generated `ADDON` descriptor.
#[macro_export]
#[allow(
    clippy::crate_in_macro_def,
    reason = "the invoking addon crate owns the generated ADDON descriptor"
)]
macro_rules! theme_declaration {
    (
        id: $id:expr,
        name: $name:expr,
        description: $description:expr,
        stylesheet: $stylesheet:expr,
        shell: $shell:expr,
        preview_colors: $colors:expr $(,)?
    ) => {
        #[$crate::__private::linkme::distributed_slice($crate::theme::THEME_CONTRIBUTIONS)]
        #[linkme(crate = $crate::__private::linkme)]
        static THEME_CONTRIBUTION: $crate::theme::ThemeDecl = $crate::theme::ThemeDecl::new(
            &crate::ADDON,
            $id,
            $name,
            $description,
            $stylesheet,
            $shell,
            $colors,
        );
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    static DEMO_ADDON: crate::AddonDescriptor = crate::AddonDescriptor {
        name: "theme_demo",
        depends: &["base", "web"],
        exact_only: false,
    };

    #[test]
    fn valid_theme_declaration_passes_and_formats_url() {
        let decl = ThemeDecl::new(
            &DEMO_ADDON,
            "office-blue",
            "Office Blue",
            "Compact blue office sidebar appearance.",
            "static/src/theme.css",
            ThemeShell::OfficeSidebar,
            ["#1d5a8a", "#eff4f8", "#ffffff"],
        );
        decl.validate().unwrap();
        assert_eq!(decl.stylesheet_url(), "/theme_demo/static/src/theme.css");
    }

    #[test]
    fn rejects_default_id_traversal_paths_and_bad_hex() {
        let bad_id = ThemeDecl::new(
            &DEMO_ADDON,
            "default",
            "Default",
            "Reserved id.",
            "static/src/theme.css",
            ThemeShell::Topbar,
            ["#111111", "#222222", "#333333"],
        );
        assert!(bad_id.validate().is_err());

        let bad_path = ThemeDecl::new(
            &DEMO_ADDON,
            "warm",
            "Warm",
            "Warm theme.",
            "static/../secret.css",
            ThemeShell::Topbar,
            ["#111111", "#222222", "#333333"],
        );
        assert!(bad_path.validate().is_err());

        let bad_hex = ThemeDecl::new(
            &DEMO_ADDON,
            "warm",
            "Warm",
            "Warm theme.",
            "static/src/theme.css",
            ThemeShell::Topbar,
            ["red", "#222222", "#333333"],
        );
        assert!(bad_hex.validate().is_err());
    }
}
