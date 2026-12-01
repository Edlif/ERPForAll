// SPDX-License-Identifier: MIT OR Apache-2.0
//! Centralized database-wide theme catalog, activation, legacy migration and uninstall cleanup.
//!
//! Theme addons register themselves declaratively via [`erp_sdk::theme_declaration!`].
//! Exactly one active theme id is stored per database in `web.active_theme` (`ScopeKind::Global`),
//! eliminating per-theme Settings tabs and multi-theme selection conflicts.

use erp_sdk::prelude::*;
use erp_sdk::serde_json::{self, Value as Json, json};
use erp_sdk::settings::SettingsScope;
use erp_sdk::theme::{
    ACTIVE_THEME_SETTING_KEY, DEFAULT_THEME_ID, THEME_CONTRIBUTIONS, ThemeDecl, ThemeShell,
};
use erp_sdk::views::wire::SettingValue;
use std::collections::{BTreeMap, BTreeSet};

const LEGACY_OFFICE_BLUE_KEY: &str = "theme_office_blue.appearance";

/// Single theme entry returned by `ir.config.setting.erp_list_themes`.
#[derive(Debug, Clone)]
pub struct ThemeEntry {
    pub id: String,
    pub addon: String,
    pub name: String,
    pub description: String,
    pub stylesheet: Option<String>,
    pub shell: ThemeShell,
    pub preview_colors: [String; 3],
    pub state: String,
    pub builtin: bool,
}

/// Complete theme catalog payload returned by `ir.config.setting.erp_list_themes` and `erp_activate_theme`.
#[derive(Debug, Clone)]
pub struct ThemeCatalog {
    pub wire_major: u32,
    pub registry_version: String,
    pub active_theme: String,
    pub revision: String,
    pub can_manage: bool,
    pub themes: Vec<ThemeEntry>,
}

impl ThemeCatalog {
    /// Encode this catalog into its versioned JSON wire payload.
    #[must_use]
    pub fn to_json(&self) -> Json {
        let themes: Vec<Json> = self
            .themes
            .iter()
            .map(|entry| {
                let shell = match entry.shell {
                    ThemeShell::OfficeSidebar => "office_sidebar",
                    _ => "topbar",
                };
                json!({
                    "id": entry.id,
                    "addon": entry.addon,
                    "name": entry.name,
                    "description": entry.description,
                    "stylesheet": entry.stylesheet,
                    "shell": shell,
                    "preview_colors": entry.preview_colors,
                    "state": entry.state,
                    "builtin": entry.builtin,
                })
            })
            .collect();
        json!({
            "wire_major": self.wire_major,
            "registry_version": self.registry_version,
            "active_theme": self.active_theme,
            "revision": self.revision,
            "can_manage": self.can_manage,
            "themes": themes,
        })
    }
}

fn installed_addons(env: &Env) -> BTreeSet<&str> {
    env.registry().addons().iter().map(|a| a.name).collect()
}

fn descriptor_matches(env: &Env, addon: &erp_sdk::AddonDescriptor) -> bool {
    env.registry()
        .addons()
        .iter()
        .find(|a| a.name == addon.name)
        .is_some_and(|actual| actual.depends == addon.depends)
}

/// Validate all installed [`ThemeDecl`] contributions and return them sorted by `(name, id)`.
///
/// # Errors
/// `Validation` on malformed declarations, descriptor mismatch or duplicate theme identifiers.
pub(crate) fn installed_themes(env: &Env) -> Result<Vec<&'static ThemeDecl>> {
    let installed = installed_addons(env);
    let mut seen_ids = BTreeSet::new();
    let mut out = Vec::new();
    for decl in THEME_CONTRIBUTIONS {
        if !installed.contains(decl.addon.name) {
            continue;
        }
        if !descriptor_matches(env, decl.addon) {
            return Err(Error::validation(format!(
                "Theme '{}' addon descriptor '{}' does not match installed addon.",
                decl.id, decl.addon.name
            )));
        }
        decl.validate()?;
        if !seen_ids.insert(decl.id) {
            return Err(Error::validation(format!(
                "Duplicate installed theme identifier '{}'.",
                decl.id
            )));
        }
        out.push(decl);
    }
    out.sort_by(|a, b| a.name.cmp(b.name).then_with(|| a.id.cmp(b.id)));
    Ok(out)
}

/// Validate all installed theme declarations during registry publication.
///
/// # Errors
/// As [`installed_themes`].
pub(crate) fn validate_declarations(env: &Env) -> Result<()> {
    installed_themes(env).map(drop)
}

/// Validate a proposed value for `web.active_theme` against the database's installed themes.
///
/// # Errors
/// `Validation` when the value is not a string or does not name `"default"` or an installed theme.
pub(crate) fn validate_active_theme_value(env: &Env, value: &Value) -> Result<()> {
    let Value::Str(id) = value else {
        return Err(Error::validation(
            "web.active_theme takes a theme identifier string.",
        ));
    };
    if id.as_ref() == DEFAULT_THEME_ID {
        return Ok(());
    }
    let themes = installed_themes(env)?;
    if themes.iter().any(|decl| decl.id == id.as_ref()) {
        return Ok(());
    }
    Err(Error::validation(format!(
        "Theme '{}' is not installed in this database.",
        id.as_ref()
    )))
}

async fn available_themes(
    env: &Env,
    tx: &mut Transaction,
    installed_ids: &BTreeSet<&str>,
) -> Result<Vec<&'static ThemeDecl>> {
    let installed = installed_addons(env);
    let mut candidates: Vec<&'static ThemeDecl> = THEME_CONTRIBUTIONS
        .iter()
        .filter(|decl| {
            !installed.contains(decl.addon.name)
                && !installed_ids.contains(decl.id)
                && decl.validate().is_ok()
        })
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let catalogue = erp_sdk::settings::addon_catalogue().await?;
    let mut allowed_addons: BTreeSet<String> = BTreeSet::new();
    if let Some(cat) = catalogue {
        for decl in &candidates {
            if cat.knows(decl.addon.name) {
                allowed_addons.insert(decl.addon.name.to_owned());
            }
        }
    } else {
        let names: Vec<String> = candidates
            .iter()
            .map(|decl| decl.addon.name.to_owned())
            .collect();
        for row in tx
            .query(
                "SELECT name::text FROM ir_module_module WHERE name = ANY($1) AND state IN ('uninstalled', 'to install')",
                &[&names],
            )
            .await?
        {
            let name: String = row
                .try_get(0)
                .map_err(|_| Error::internal("Unreadable theme module state row."))?;
            allowed_addons.insert(name);
        }
    }
    candidates.retain(|decl| allowed_addons.contains(decl.addon.name));
    candidates.sort_by(|a, b| a.name.cmp(b.name).then_with(|| a.id.cmp(b.id)));
    let mut dedup = BTreeSet::new();
    candidates.retain(|decl| dedup.insert(decl.id));
    Ok(candidates)
}

/// List all database themes (built-in default, installed theme addons, and for admins,
/// available uninstalled theme addons) together with the active theme and CAS revision.
///
/// # Errors
/// Access denial for non-internal users, invalid stored active theme, or database errors.
pub async fn list_themes(env: &Env, tx: &mut Transaction) -> Result<ThemeCatalog> {
    if !env.su() && !tx.has_group(env, "base.group_user").await? {
        return Err(Error::access(
            "Database themes are available only to internal users.",
        ));
    }
    let can_manage = env.su() || tx.has_group(env, "base.group_system").await?;
    let installed = installed_themes(env)?;
    let has_web = installed_addons(env).contains("web");
    let (active_theme, revision) = if has_web {
        let values = crate::ir_config_setting::read_values(
            env,
            tx,
            SettingsScope::Global {},
            vec![ACTIVE_THEME_SETTING_KEY.to_owned()],
        )
        .await?;
        let active = match values.values.first().map(|entry| &entry.value) {
            Some(SettingValue::String(id)) => id.clone(),
            _ => {
                return Err(Error::validation(
                    "Stored setting web.active_theme is invalid.",
                ));
            }
        };
        (active, values.revision)
    } else {
        (DEFAULT_THEME_ID.to_owned(), "0".to_owned())
    };
    if active_theme != DEFAULT_THEME_ID && !installed.iter().any(|d| d.id == active_theme) {
        return Err(Error::validation(
            "Stored setting web.active_theme is invalid.",
        ));
    }

    let mut themes = Vec::with_capacity(installed.len() + 1);
    themes.push(ThemeEntry {
        id: DEFAULT_THEME_ID.to_owned(),
        addon: "web".to_owned(),
        name: "Default (Apple Liquid Glass)".to_owned(),
        description: "Adaptive light and dark top-bar workspace with Apple Liquid Glass surfaces."
            .to_owned(),
        stylesheet: None,
        shell: ThemeShell::Topbar,
        preview_colors: [
            "#0f766e".to_owned(),
            "#f3f6f9".to_owned(),
            "#ffffff".to_owned(),
        ],
        state: if active_theme == DEFAULT_THEME_ID {
            "active".to_owned()
        } else {
            "installed".to_owned()
        },
        builtin: true,
    });

    let mut installed_ids = BTreeSet::new();
    for decl in installed {
        installed_ids.insert(decl.id);
        themes.push(ThemeEntry {
            id: decl.id.to_owned(),
            addon: decl.addon.name.to_owned(),
            name: decl.name.to_owned(),
            description: decl.description.to_owned(),
            stylesheet: Some(decl.stylesheet_url()),
            shell: decl.shell,
            preview_colors: [
                decl.preview_colors[0].to_owned(),
                decl.preview_colors[1].to_owned(),
                decl.preview_colors[2].to_owned(),
            ],
            state: if active_theme == decl.id {
                "active".to_owned()
            } else {
                "installed".to_owned()
            },
            builtin: false,
        });
    }

    if can_manage {
        for decl in available_themes(env, tx, &installed_ids).await? {
            themes.push(ThemeEntry {
                id: decl.id.to_owned(),
                addon: decl.addon.name.to_owned(),
                name: decl.name.to_owned(),
                description: decl.description.to_owned(),
                stylesheet: None,
                shell: decl.shell,
                preview_colors: [
                    decl.preview_colors[0].to_owned(),
                    decl.preview_colors[1].to_owned(),
                    decl.preview_colors[2].to_owned(),
                ],
                state: "available".to_owned(),
                builtin: false,
            });
        }
    }

    Ok(ThemeCatalog {
        wire_major: 1,
        registry_version: env.registry().generation().to_string(),
        active_theme,
        revision,
        can_manage,
        themes,
    })
}

/// Atomically activate `theme_id` (`"default"` or an installed theme's id) for the entire database.
///
/// Enforces `base.group_system`, CAS revision concurrency control and `ir_config_setting_audit`.
///
/// # Errors
/// `Access` for non-administrators, `Validation` for unknown/uninstalled theme ids, `Conflict`
/// for stale revisions, or database errors.
pub async fn activate_theme(
    env: &Env,
    tx: &mut Transaction,
    theme_id: &str,
    expected_revision: String,
) -> Result<ThemeCatalog> {
    if !env.su() && !tx.has_group(env, "base.group_system").await? {
        return Err(Error::access(
            "Only Settings administrators may change the database theme.",
        ));
    }
    let proposed = Value::str(theme_id);
    validate_active_theme_value(env, &proposed)?;
    crate::ir_config_setting::write_values(
        env,
        tx,
        SettingsScope::Global {},
        expected_revision,
        vec![(ACTIVE_THEME_SETTING_KEY.to_owned(), proposed)],
    )
    .await?;
    list_themes(env, tx).await
}

/// Reconcile stored `web.active_theme` during registry publication (`_register_hook`):
/// 1. One-time migration: if `web.active_theme` has no stored row yet and legacy
///    `theme_office_blue.appearance` stores an installed non-default theme id, copy it across.
/// 2. Uninstall cleanup: if `web.active_theme` stores a theme whose addon was uninstalled, reset it
///    atomically to `"default"` with an audit record so the database never strands on a missing theme.
///
/// Performs zero writes when the database is already consistent (safe on read-only loads).
pub(crate) async fn reconcile_active_theme(env: &Env, tx: &mut Transaction) -> Result<()> {
    if !installed_addons(env).contains("web") {
        return Ok(());
    }
    let themes = installed_themes(env)?;
    let rows = tx
        .query(
            "SELECT s.id::int8, s.revision, v.setting_key, v.value_text \
             FROM ir_config_setting_scope s \
             JOIN ir_config_setting_value v ON v.scope_id = s.id \
             WHERE s.identity = 'global' AND v.setting_key = ANY($1)",
            &[&vec![
                ACTIVE_THEME_SETTING_KEY.to_owned(),
                LEGACY_OFFICE_BLUE_KEY.to_owned(),
            ]],
        )
        .await?;
    if rows.is_empty() {
        return Ok(());
    }
    let mut scope_id = 0_i64;
    let mut current_rev = String::new();
    let mut stored = BTreeMap::new();
    for row in rows {
        let unreadable = |_| Error::internal("Unreadable theme setting storage row.");
        scope_id = row.try_get(0).map_err(unreadable)?;
        current_rev = row.try_get(1).map_err(unreadable)?;
        let key: String = row.try_get(2).map_err(unreadable)?;
        let val: String = row.try_get(3).map_err(unreadable)?;
        stored.insert(key, val);
    }

    let parse_str = |raw: &str| -> Option<String> {
        serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
    };

    let target: Option<(&str, String)> = match stored.get(ACTIVE_THEME_SETTING_KEY) {
        Some(raw) => {
            let active = parse_str(raw);
            let still_valid = active.as_deref().is_some_and(|id| {
                id == DEFAULT_THEME_ID || themes.iter().any(|decl| decl.id == id)
            });
            if still_valid {
                None
            } else {
                Some((DEFAULT_THEME_ID, raw.clone()))
            }
        }
        None => {
            let legacy = stored
                .get(LEGACY_OFFICE_BLUE_KEY)
                .and_then(|raw| parse_str(raw))
                .filter(|id| id != DEFAULT_THEME_ID && themes.iter().any(|decl| decl.id == id));
            legacy.map(|id| {
                let target_id: &'static str = themes
                    .iter()
                    .find(|decl| decl.id == id)
                    .map_or(DEFAULT_THEME_ID, |decl| decl.id);
                (target_id, "\"default\"".to_owned())
            })
        }
    };

    let Some((new_id, old_text)) = target else {
        return Ok(());
    };
    let next_rev = current_rev
        .parse::<u64>()
        .unwrap_or(0)
        .saturating_add(1)
        .to_string();
    let new_text = serde_json::to_string(new_id)
        .map_err(|_| Error::internal("Failed to encode reconciled theme value."))?;
    tx.execute(
        "INSERT INTO ir_config_setting_value(scope_id, setting_key, value_text) \
         VALUES ($1, $2, $3) \
         ON CONFLICT(scope_id, setting_key) DO UPDATE SET value_text = EXCLUDED.value_text",
        &[&scope_id, &ACTIVE_THEME_SETTING_KEY, &new_text],
    )
    .await?;
    tx.execute(
        "INSERT INTO ir_config_setting_audit(scope_id, actor, setting_key, old_value, new_value, revision, subject_uid, create_date) \
         VALUES ($1, 'system', $2, $3, $4, $5, '1', CURRENT_TIMESTAMP AT TIME ZONE 'UTC')",
        &[
            &scope_id,
            &ACTIVE_THEME_SETTING_KEY,
            &old_text,
            &new_text,
            &next_rev,
        ],
    )
    .await?;
    tx.execute(
        "UPDATE ir_config_setting_scope SET revision = $2 WHERE id = $1",
        &[&scope_id, &next_rev],
    )
    .await?;
    tx.invalidate_ormcache("declared_settings");
    Ok(())
}
