// SPDX-License-Identifier: MIT OR Apache-2.0
//! The company's theme and background: two company-scope settings in General Settings, block Themes.

use erp_addon_base::ir_config_setting::{IrConfigSetting, read_values};
use erp_sdk::prelude::*;
use erp_sdk::serde_json;
use erp_sdk::settings::{ScopeKind, SettingDecl};
use erp_sdk::theme::{DEFAULT_THEME_ID, THEME_CONTRIBUTIONS};
use erp_sdk::views::wire::{SettingsScope, WireId};

/// Setting key of the company's theme: [`FOLLOW_DATABASE`], `default` or the id of an installed theme.
pub(crate) const THEME: &str = "web_appearance.company_theme";
/// Setting key of the company's background: [`MATCH_THEME`] or a background of the web client.
pub(crate) const WALLPAPER: &str = "web_appearance.company_wallpaper";
/// The company keeps the theme of the database.
pub(crate) const FOLLOW_DATABASE: &str = "database";
/// The background that goes with the theme.
pub(crate) const MATCH_THEME: &str = "theme";

/// The backgrounds of the web client (`WALLPAPER_PRESETS` in `addons/web`, `wallpaper.ts`), by their ids there.
const WALLPAPERS: [(&str, &str); 6] = [
    ("none", "Clean Canvas"),
    ("liquid-teal", "Liquid Teal"),
    ("tahoe-ribbon", "Tahoe Ribbon"),
    ("alpine-horizon", "Alpine Horizon"),
    ("architectural-silk", "Architectural Silk"),
    ("midnight-aurora", "Midnight Aurora"),
];

/// The choices of the company theme: the database's, the built-in one and every theme this program ships. A theme
/// whose addon is not installed is refused when it is saved, because declarations do not know the database.
fn theme_choices() -> Vec<(&'static str, &'static str)> {
    let mut shipped: Vec<(&str, &str)> = THEME_CONTRIBUTIONS
        .iter()
        .filter(|theme| theme.validate().is_ok())
        .map(|theme| (theme.id, theme.name))
        .collect();
    shipped.sort_unstable_by_key(|(id, name)| (*name, *id));
    shipped.dedup_by_key(|(id, _)| *id);
    let mut choices = vec![
        (FOLLOW_DATABASE, "Theme of the database"),
        (DEFAULT_THEME_ID, "Default (Apple Liquid Glass)"),
    ];
    choices.extend(shipped);
    choices
}

fn settings() -> Result<Vec<SettingDecl>> {
    let mut wallpapers = vec![(MATCH_THEME, "Match the theme")];
    wallpapers.extend(WALLPAPERS);
    Ok(vec![
        SettingDecl::selection(
            THEME,
            "Company theme",
            ScopeKind::Company,
            FOLLOW_DATABASE,
            &theme_choices(),
        )?
        .help(
            "The theme everyone in this company sees, unless they choose their own in My Preferences. \
             Open pages follow after a reload.",
        )?
        .app("base")?
        .block("Themes")?
        .sequence(96)
        .access(&["base.group_user"], &["base.group_system"])?,
        SettingDecl::selection(
            WALLPAPER,
            "Company background",
            ScopeKind::Company,
            MATCH_THEME,
            &wallpapers,
        )?
        .help(
            "The background behind the pages of this company, unless a user chooses their own in My Preferences.",
        )?
        .app("base")?
        .block("Themes")?
        .sequence(97)
        .access(&["base.group_user"], &["base.group_system"])?,
    ])
}
erp_sdk::setting_declarations!(settings);

/// Whether this database can show theme `id`.
pub(crate) fn theme_installed(env: &Env, id: &str) -> bool {
    id == DEFAULT_THEME_ID
        || THEME_CONTRIBUTIONS.iter().any(|theme| {
            theme.id == id
                && env
                    .registry()
                    .addons()
                    .iter()
                    .any(|addon| addon.name == theme.addon.name)
        })
}

/// The refusal of a theme this database cannot show.
pub(crate) fn not_installed(id: &str) -> Error {
    Error::validation(format!(
        "The theme '{id}' is not installed in this database. Install its addon first."
    ))
}

/// The stored theme and background of `company`. The settings are read with elevated rights: they decide only how the
/// caller's own pages look.
///
/// # Errors
///
/// Settings read failures; a stored value that is not a text.
pub(crate) async fn appearance(tx: &mut Transaction, company: i64) -> Result<(String, String)> {
    let env = tx.env().sudo(true).with_company(company)?;
    let company_id = u64::try_from(company)
        .ok()
        .and_then(|id| WireId::try_from(id).ok())
        .ok_or_else(|| Error::validation(format!("company id {company} is invalid")))?;
    let read = read_values(
        &env,
        tx,
        SettingsScope::Company { company_id },
        vec![THEME.to_owned(), WALLPAPER.to_owned()],
    )
    .await?;
    let read = serde_json::to_value(&read)
        .map_err(|error| Error::internal(format!("appearance settings: {error}")))?;
    let text = |key: &str| {
        read["values"]
            .as_array()
            .and_then(|values| values.iter().find(|entry| entry["key"] == key))
            .and_then(|entry| entry["value"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| Error::internal(format!("{key} was not read as a text")))
    };
    Ok((text(THEME)?, text(WALLPAPER)?))
}

#[extend(IrConfigSetting, addon = "web_appearance")]
struct CompanyAppearance {}

#[methods(IrConfigSetting, addon = "web_appearance")]
impl CompanyAppearance {
    /// Refuse a company theme whose addon is not installed, before the setting is saved.
    #[method(override)]
    async fn _apply_value_changes(
        this: &RecordSet<IrConfigSetting>,
        tx: &mut Transaction,
        company: Option<i64>,
        changes: erp_sdk::ValueMap,
        sup: Super,
    ) -> Result<()> {
        if let Some(Value::Str(id)) = changes.get(THEME)
            && id.as_ref() != FOLLOW_DATABASE
            && !theme_installed(this.env(), id)
        {
            return Err(not_installed(id));
        }
        sup.call(tx, this.as_records(), (company, changes)).await
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn both_settings_belong_to_the_company_and_change_nothing_by_default() {
        let declarations = settings().unwrap();
        assert_eq!(declarations.len(), 2);
        for (setting, key, default) in [
            (&declarations[0], THEME, FOLLOW_DATABASE),
            (&declarations[1], WALLPAPER, MATCH_THEME),
        ] {
            assert_eq!(setting.key(), key);
            assert_eq!(setting.scope(), ScopeKind::Company);
            assert_eq!(setting.default_value(), &Value::str(default));
            assert_eq!(setting.read_groups(), &["base.group_user"]);
            assert_eq!(setting.write_groups(), &["base.group_system"]);
            assert_eq!(setting.target_app(), "base");
            assert_eq!(setting.block_title(), "Themes");
        }
    }

    #[test]
    fn the_theme_choices_start_with_the_database_and_the_built_in_theme() {
        let choices = theme_choices();
        assert_eq!(choices[0].0, FOLLOW_DATABASE);
        assert_eq!(choices[1].0, DEFAULT_THEME_ID);
        let mut ids: Vec<&str> = choices.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), choices.len(), "a theme is offered once");
    }
}
