// SPDX-License-Identifier: MIT OR Apache-2.0
//! Admission of compiled report data dependencies for MCP binary resources.

use std::collections::{BTreeMap, BTreeSet};

use erp_fields::{Digits, Error, FieldType, Value};
use erp_orm::{Env, Operation, Transaction, rpc::McpModel};
use erp_registry::FieldSpec;
use erp_report::PrefetchPlan;

use super::{DataError, Kind};

pub(super) fn denied() -> DataError {
    Error::access("This report uses data unavailable through this MCP connection.").into()
}

fn projection(
    env: &Env,
    model: &str,
    allowed: &BTreeSet<String>,
) -> Result<&'static McpModel, DataError> {
    if !allowed.contains(model)
        || env.su()
        || env
            .principal()
            .scope()
            .is_some_and(|scope| !scope.models().allows(model))
    {
        return Err(denied());
    }
    McpModel::for_registry(env.registry(), model)
        .filter(|declaration| declaration.fields.contains(&"id"))
        .ok_or_else(denied)
}

fn supported(ty: &FieldType) -> bool {
    matches!(
        ty,
        FieldType::Id
            | FieldType::Boolean
            | FieldType::Integer
            | FieldType::Char { .. }
            | FieldType::Text
            | FieldType::Date
            | FieldType::Datetime
            | FieldType::Selection {
                values: Some(_),
                method: None
            }
            | FieldType::Float {
                digits: None | Some(Digits::Fixed { .. } | Digits::Unrounded)
            }
            | FieldType::Monetary {
                currency_field: Some(_)
            }
            | FieldType::Many2one { .. }
    )
}

fn check_field(
    env: &Env,
    declaration: &McpModel,
    field: &FieldSpec,
    allowed: &BTreeSet<String>,
) -> Result<(), DataError> {
    // Derived values and company-dependent defaults can read beyond the planner's visible path.
    if !declaration.fields.contains(&field.name)
        || field.secret
        || field.encrypted
        || field.is_computed()
        || field.inherited.is_some()
        || field.company_dependent
        || (!field.store && field.ty != FieldType::Id)
        || !supported(&field.ty)
    {
        return Err(denied());
    }
    if let FieldType::Many2one { comodel, .. } = &field.ty {
        projection(env, comodel, allowed)?;
    }
    Ok(())
}

pub(super) async fn check_plan(
    tx: &mut Transaction,
    env: &Env,
    plan: &PrefetchPlan,
    roots: &[(&str, &[i64])],
    allowed: &BTreeSet<String>,
) -> Result<(), DataError> {
    // Host code behind helpers and display labels can perform reads not represented as fields.
    // Named precisions resolve through an auxiliary table outside the projection.
    if plan.helpers().next().is_some() || plan.precision_names().len() > 0 {
        return Err(denied());
    }
    for (binding, model) in plan.roots() {
        let (_, ids) = roots
            .iter()
            .find(|(name, _)| *name == binding)
            .ok_or_else(denied)?;
        check_ids(tx, env, model, ids, allowed).await?;
    }
    for level in plan.levels() {
        let model = level.model();
        if level.display_name() {
            return Err(denied());
        }
        let fields: Vec<_> = level.fields().iter().map(String::as_str).collect();
        check_mcp_fields(tx, env, model, &fields, allowed).await?;
    }
    Ok(())
}

/// Check explicit fields consumed by a report's compiled plan or implicit bindings, such as
/// the company link used to select its letterhead. Record rules are checked on the actual rows.
///
/// # Errors
///
/// Any field, model or relation target excluded by MCP or by the caller's access is refused.
pub async fn check_mcp_fields(
    tx: &mut Transaction,
    env: &Env,
    model: &str,
    fields: &[&str],
    allowed: &BTreeSet<String>,
) -> Result<(), DataError> {
    let declaration = projection(env, model, allowed)?;
    let model_spec = env.registry().model(model).ok_or_else(denied)?;
    for field in fields {
        check_field(
            env,
            declaration,
            model_spec.field(field).ok_or_else(denied)?,
            allowed,
        )?;
    }
    let records = env.records(model)?;
    if !records.has_access(tx, Operation::Read).await? {
        return Err(denied());
    }
    let visible = records
        .fields_get(tx, Some(fields), Some(&["readonly"]))
        .await?;
    if fields.iter().any(|field| !visible.contains_key(*field)) {
        return Err(denied());
    }
    Ok(())
}

pub(super) async fn check_ids(
    tx: &mut Transaction,
    env: &Env,
    model: &str,
    ids: &[i64],
    allowed: &BTreeSet<String>,
) -> Result<(), DataError> {
    projection(env, model, allowed)?;
    let records = env.records(model)?.browse(ids.iter().copied())?;
    // A regular access error can describe a hidden record. Compare the visible IDs directly
    // so that no display label or evidence for such a record needs to be loaded.
    let visible = if records.is_empty() {
        records.has_access(tx, Operation::Read).await?
    } else {
        records.filtered_access(tx, Operation::Read).await?.len() == records.len()
            && records.exists(tx).await?.len() == records.len()
    };
    if !visible {
        return Err(denied());
    }
    Ok(())
}

pub(super) async fn check_targets(
    tx: &mut Transaction,
    env: &Env,
    columns: &[(&str, Kind<'_>)],
    rows: &[BTreeMap<String, Value>],
    allowed: &BTreeSet<String>,
) -> Result<(), DataError> {
    let mut targets: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    for (field, kind) in columns {
        if let Kind::One(target) = kind {
            let ids = targets.entry(target).or_default();
            for row in rows {
                match row.get(*field) {
                    Some(Value::Int(id)) if *id > 0 => {
                        ids.insert(*id);
                    }
                    Some(Value::False) => {}
                    _ => return Err(denied()),
                }
            }
        }
    }
    for (model, ids) in targets {
        check_ids(
            tx,
            env,
            model,
            &ids.into_iter().collect::<Vec<_>>(),
            allowed,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_statically_readable_types_are_admitted() {
        assert!(supported(&FieldType::Text));
        assert!(supported(&FieldType::Float { digits: None }));
        assert!(!supported(&FieldType::Float {
            digits: Some(Digits::Named("Unit"))
        }));
        assert!(!supported(&FieldType::Selection {
            values: None,
            method: Some("list".into())
        }));
        assert!(!supported(&FieldType::Html));
        assert!(!supported(&FieldType::Binary { image: None }));
        assert!(!supported(&FieldType::Reference {
            models: None,
            method: None
        }));
    }
}
