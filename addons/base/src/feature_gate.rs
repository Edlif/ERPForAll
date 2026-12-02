// SPDX-License-Identifier: MIT OR Apache-2.0
//! Evaluate feature activation in the caller's transaction, separately from ACLs and record rules.
use std::collections::{BTreeMap, BTreeSet};

use erp_sdk::Load;
use erp_sdk::prelude::*;
use erp_sdk::settings::{FEATURE_GATES, Feature, SettingsScope};
use erp_sdk::views::wire::SettingValue;

/// Which of the requested switches are currently off. Batch each source of truth, so opening
/// a menu tree or form does not require one settings read per menu or field.
///
/// # Errors
/// Propagates malformed switches, invalid company selection and database errors.
pub async fn disabled_features<'a>(
    env: &Env,
    tx: &mut Transaction,
    features: &BTreeSet<Feature<'a>>,
) -> Result<BTreeSet<Feature<'a>>> {
    let mut disabled = BTreeSet::new();
    let mut settings = Vec::new();
    let mut groups = Vec::new();
    let mut fields = Vec::new();
    let mut leaves = BTreeSet::new();
    for &feature in features {
        collect_leaves(feature, &mut leaves);
    }
    for feature in leaves {
        match feature {
            Feature::Setting(key) => settings.push(key),
            Feature::Group(group) => groups.push(group),
            Feature::CompanyField(field) => fields.push(field),
            Feature::Any(_) => unreachable!("collect_leaves returns only leaf features"),
        }
    }
    if !settings.is_empty() {
        let read = crate::ir_config_setting::read_values(
            &env.sudo(true),
            tx,
            SettingsScope::Global {},
            settings.iter().map(|key| (*key).to_owned()).collect(),
        )
        .await?;
        for (key, entry) in settings.into_iter().zip(read.values) {
            match entry.value {
                SettingValue::Boolean(true) => (),
                SettingValue::Boolean(false) => {
                    disabled.insert(Feature::Setting(key));
                }
                _ => {
                    return Err(Error::validation(format!(
                        "Feature {key} requires a boolean setting."
                    )));
                }
            }
        }
    }
    if !groups.is_empty() {
        let mut refs = groups.clone();
        refs.push(crate::group_graph::GROUP_USER);
        let mut ids = crate::group_graph::groups_by_xmlid(tx, &refs).await?;
        let internal = ids.pop().flatten();
        // Traverse only the internal group's implication chain. The graph may have many
        // unrelated role groups; UNION also keeps a malformed cycle from revisiting a row.
        let mut implied = BTreeSet::new();
        if let Some(internal) = internal {
            for row in tx
                .query(
                    "WITH RECURSIVE implied(id) AS (
                    SELECT $1::bigint
                    UNION
                    SELECT r.hid::bigint FROM res_groups_implied_rel r
                    JOIN implied i ON r.gid = i.id
                 ) SELECT id FROM implied",
                    &[&internal],
                )
                .await?
            {
                implied.insert(
                    row.try_get::<_, i64>(0)
                        .map_err(|_| Error::db("Unreadable feature group implication."))?,
                );
            }
        }
        for (group, id) in groups.into_iter().zip(ids) {
            if !id.is_some_and(|id| implied.contains(&id)) {
                disabled.insert(Feature::Group(group));
            }
        }
    }
    if !fields.is_empty() {
        if let Some(company) = env.company_id()? {
            let model = env
                .registry()
                .model("res.company")
                .ok_or_else(|| Error::invariant("Missing company model."))?;
            if let Some(field) = fields.iter().find(|field| {
                !model
                    .field(field)
                    .is_some_and(|f| matches!(f.ty, erp_sdk::FieldType::Boolean))
            }) {
                return Err(Error::validation(format!(
                    "Company feature {field} requires a boolean field."
                )));
            }
            let rows = env
                .records("res.company")?
                .sudo(true)
                .browse([company])?
                .read_with(tx, &fields, Load::Raw)
                .await?;
            for field in fields {
                match rows.first().and_then(|r| r.get(field)) {
                    Some(Value::Bool(true)) => (),
                    Some(Value::Bool(false) | Value::False) => {
                        disabled.insert(Feature::CompanyField(field));
                    }
                    _ => {
                        return Err(Error::validation(format!(
                            "Company feature {field} requires a boolean field."
                        )));
                    }
                }
            }
        } else {
            disabled.extend(fields.into_iter().map(Feature::CompanyField));
        }
    }
    Ok(features
        .iter()
        .copied()
        .filter(|&f| is_disabled(f, &disabled))
        .collect())
}

fn collect_leaves<'a>(feature: Feature<'a>, leaves: &mut BTreeSet<Feature<'a>>) {
    match feature {
        Feature::Any(options) => {
            for &option in options {
                collect_leaves(option, leaves);
            }
        }
        single => {
            leaves.insert(single);
        }
    }
}

fn is_disabled(feature: Feature<'_>, disabled: &BTreeSet<Feature<'_>>) -> bool {
    match feature {
        Feature::Any(options) => options.iter().all(|&option| is_disabled(option, disabled)),
        single => disabled.contains(&single),
    }
}

/// Whether Settings enables this group for internal users. Direct grants do not change
/// feature activation. Use the caller's own ACL and group checks alongside this result.
///
/// # Errors
/// Returns database or settings metadata errors.
pub async fn group_enabled(tx: &mut Transaction, group: &str) -> Result<bool> {
    let feature = Feature::Group(group);
    Ok(disabled_features(&tx.env(), tx, &BTreeSet::from([feature]))
        .await?
        .is_empty())
}

type DisabledRecords = BTreeMap<String, BTreeSet<i64>>;

async fn disabled_matching(
    env: &Env,
    tx: &mut Transaction,
    models: &[&str],
    id: Option<i64>,
) -> Result<DisabledRecords> {
    let mut rules = BTreeMap::<(&str, &str), Vec<Feature<'_>>>::new();
    for &(owner, mappings) in FEATURE_GATES {
        if !env
            .registry()
            .addons()
            .iter()
            .any(|installed| installed.name == owner.name)
        {
            continue;
        }
        for &(feature, xmlids) in mappings {
            for &xmlid in xmlids {
                let identity = xmlid.split_once('.').ok_or_else(|| {
                    Error::programming(format!("Invalid gated record identity {xmlid}."))
                })?;
                rules.entry(identity).or_default().push(feature);
            }
        }
    }
    if rules.is_empty() || models.is_empty() {
        return Ok(BTreeMap::new());
    }
    let data = env
        .registry()
        .model("ir.model.data")
        .ok_or_else(|| Error::programming("Feature gates require external record IDs."))?
        .id;
    tx.flush_model(data).await?;
    let (modules, names): (Vec<_>, Vec<_>) = rules.keys().copied().unzip();
    let rows = tx.query(
        "SELECT d.module, d.name, d.model, d.res_id::bigint FROM unnest($1::text[], $2::text[]) k(module,name) JOIN ir_model_data d ON d.module=k.module AND d.name=k.name WHERE d.res_id IS NOT NULL AND d.model = ANY($3::text[]) AND ($4::bigint IS NULL OR d.res_id=$4)",
        &[&modules,&names,&models,&id],
    ).await?;
    let mut matches = Vec::new();
    let mut requested = BTreeSet::new();
    for row in &rows {
        let col = |_| Error::db("Unreadable feature identity metadata.");
        let module: &str = row.try_get(0).map_err(col)?;
        let name: &str = row.try_get(1).map_err(col)?;
        let model: String = row.try_get(2).map_err(col)?;
        let id: i64 = row.try_get(3).map_err(col)?;
        let gates = rules
            .get(&(module, name))
            .ok_or_else(|| Error::invariant("Feature metadata returned an unrequested record."))?;
        requested.extend(gates.iter().copied());
        matches.push((model, id, gates));
    }
    let disabled = disabled_features(env, tx, &requested).await?;
    let mut records = BTreeMap::<String, BTreeSet<i64>>::new();
    for (model, id, gates) in matches {
        if gates.iter().any(|f| disabled.contains(f)) {
            records.entry(model).or_default().insert(id);
        }
    }
    Ok(records)
}

/// Resolve feature-disabled record IDs in a single batch. The caller still enforces normal access.
///
/// # Errors
/// Propagates database, configuration and registry failures.
pub async fn disabled_records(
    env: &Env,
    tx: &mut Transaction,
    models: &[&str],
) -> Result<DisabledRecords> {
    disabled_matching(env, tx, models, None).await
}

/// Reject a bookmarked action or a report when its feature was switched off after the menu loaded.
///
/// # Errors
/// Access when activation is required, or the underlying configuration error.
pub async fn require_record(env: &Env, tx: &mut Transaction, model: &str, id: i64) -> Result<()> {
    if !disabled_matching(env, tx, &[model], Some(id))
        .await?
        .is_empty()
    {
        return Err(Error::access("This feature is disabled in Settings."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_record_remains_available_while_either_capability_is_on() {
        let controlling = Feature::Group("account.controlling");
        let dimensions = Feature::CompanyField("dimensions");
        let choices = [controlling, dimensions];
        let feature = Feature::Any(&choices);
        let mut leaves = BTreeSet::new();
        collect_leaves(feature, &mut leaves);
        assert_eq!(leaves, BTreeSet::from(choices));
        assert!(!is_disabled(feature, &BTreeSet::from([controlling])));
        assert!(is_disabled(feature, &leaves));
        assert!(is_disabled(Feature::Any(&[]), &BTreeSet::new()));
    }
}
