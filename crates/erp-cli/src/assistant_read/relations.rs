// SPDX-License-Identifier: MIT OR Apache-2.0
//! Discover the session's own registry metadata and follow one checked relationship per call.
use erp_fields::{Cell, Error, ErrorKind, FieldType, Result};
use erp_orm::{Elevation, FieldOp, Operation, PrincipalKind, Records, Transaction};
use erp_rpc::mcp::readable_field_descriptions;
use erp_sdk::ai::{DataSource, LabelledData, ToolCall, ToolName, ToolResult, ToolSpec};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

const DESCRIBE: &str = "describe_model";
const RELATION: &str = "read_relation";
const MAX_LIMIT: usize = 50;
const MAX_OFFSET: usize = 100_000;
fn default_limit() -> usize {
    25
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    model: String,
    field: Option<String>,
    id: Option<i64>,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_limit")]
    limit: usize,
}
fn identifier(value: &str) -> bool {
    value.len() <= 128
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
impl Arguments {
    fn parse(tool: &str, value: &Json) -> Result<Self> {
        let invalid = || {
            Error::validation(
                "Invalid model, field, source record or page bounds. Use describe_model for schema and read_relation for one record.",
            )
        };
        let args: Self = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
        let shape = match tool {
            DESCRIBE => args.id.is_none(),
            RELATION => args.field.is_some() && args.id.is_some_and(|id| id > 0),
            _ => false,
        };
        if !shape
            || args.model.len() > 128
            || !args.model.split('.').all(identifier)
            || args.field.as_deref().is_some_and(|f| !identifier(f))
            || !(1..=MAX_LIMIT).contains(&args.limit)
            || args.offset > MAX_OFFSET
        {
            return Err(invalid());
        }
        Ok(args)
    }
}

fn spec(name: &str, description: &str) -> Result<ToolSpec> {
    // Both provider families receive the same schema. Bounds are enforced by Arguments::parse.
    let mut properties = json!({
        "model": {"type":"string"},
        "offset": {"type":"integer","description":format!("Start at 0. Maximum offset is {MAX_OFFSET}.")},
        "limit": {"type":"integer","description":format!("Return 1 to {MAX_LIMIT} items. Use {} for the default page.", default_limit())},
    });
    let mut required = vec!["model", "offset", "limit", "field"];
    if name == RELATION {
        properties["field"] = json!({"type":"string"});
        properties["id"] = json!({"type":"integer","description":"Positive source record ID."});
        required.push("id");
    } else {
        properties["field"] = json!({"type":["string","null"],"description":"Technical field name, or null to list the model's fields."});
    }
    let schema = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
    let Json::Object(schema) = schema else {
        return Err(Error::programming("Invalid catalog tool schema."));
    };
    let tool = ToolName::new(name).map_err(|e| Error::programming(e.to_string()))?;
    ToolSpec::new(tool, description, schema).map_err(|e| Error::programming(e.to_string()))
}

/// Return the runtime schema lookup offered to the language model.
///
/// # Errors
/// Returns an error if the built-in tool declaration is invalid.
pub fn describe_model_spec() -> Result<ToolSpec> {
    spec(
        DESCRIBE,
        "Inspect the active company's permitted model fields, types and relation targets. Pass field for a specific lookup, or paginate fields. An unavailable item may be unknown or inaccessible.",
    )
}

/// Return the relationship traversal tool offered to the language model.
///
/// # Errors
/// Returns an error if the built-in tool declaration is invalid.
pub fn read_relation_spec() -> Result<ToolSpec> {
    spec(
        RELATION,
        "Follow one ERP relation on an authorized source record. Returns readable target IDs and available labels. For another hop call again. Only empty means a confirmed unset many2one. No visible members or unavailable data must not be reported as unset.",
    )
}

fn unavailable() -> Error {
    Error::missing("The requested model, field or record is unavailable in this scope.")
}
fn result(call: &ToolCall, model: Option<&str>, ids: Vec<i64>, data: Json) -> Result<ToolResult> {
    let tool = ToolName::new(call.name()).map_err(|e| Error::programming(e.to_string()))?;
    let source = DataSource::new(tool, model.map(str::to_owned), ids)
        .map_err(|e| Error::programming(e.to_string()))?;
    Ok(ToolResult::new(
        call.id().clone(),
        LabelledData::new(source, data),
        false,
    ))
}

async fn describe(
    tx: &mut Transaction,
    source: &Records,
    args: &Arguments,
    call: &ToolCall,
) -> Result<ToolResult> {
    let selection = args.field.as_deref().map(|name| [name]);
    let metadata = readable_field_descriptions(
        source,
        tx,
        selection.as_ref().map(<[_; 1]>::as_slice),
        &["readonly"],
        true,
    )
    .await?;
    let mut visibility = BTreeMap::new();
    let mut rows = Vec::new();
    let mut skipped = 0;
    for (name, attributes) in &metadata {
        let fs = source.spec().field(name).ok_or_else(unavailable)?;
        // A delegated field's physical owner can have a different field mask and ACL.
        let inherited = if fs.inherited.is_some() {
            match owner(tx, source.clone(), name).await {
                Ok(parent) => Some(parent),
                Err(e) if matches!(e.kind(), ErrorKind::Access | ErrorKind::Missing) => continue,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        if let Some(target) = fs.ty.comodel() {
            let allowed = if let Some(allowed) = visibility.get(target) {
                *allowed
            } else {
                let allowed = source
                    .env()
                    .records(target)?
                    .has_access(tx, Operation::Read)
                    .await?;
                visibility.insert(target, allowed);
                allowed
            };
            if !allowed {
                continue;
            }
        }
        if skipped < args.offset {
            skipped += 1;
            continue;
        }
        let mut field = json!({
            "name": name,
            "label": fs.string.chars().take(256).collect::<String>(),
            "type": fs.ty.type_name(),
            "required": fs.required,
            "readonly": matches!(attributes.get("readonly"), Some(erp_fields::Value::Bool(true))),
        });
        if let Some(target) = fs.ty.comodel() {
            field["relation"] = json!(target);
            let physical = match &inherited {
                Some((parent, name)) => parent.spec().field(name).ok_or_else(unavailable)?,
                None => fs,
            };
            field["traversable"] =
                json!(physical.compute.is_none() && physical.related.is_none() && physical.store);
        }
        rows.push(field);
        if rows.len() > args.limit {
            break;
        }
    }
    if args.field.is_some() && args.offset == 0 && rows.is_empty() {
        return Err(unavailable());
    }
    let (has_more, next) = page_end(&mut rows, args);
    result(
        call,
        Some(source.model_name()),
        vec![],
        json!({"model":source.model_name(),"fields":rows,"has_more":has_more,"next_offset":next}),
    )
}

fn page_end<T>(rows: &mut Vec<T>, args: &Arguments) -> (bool, Option<usize>) {
    if rows.len() <= args.limit {
        return (false, None);
    }
    rows.truncate(args.limit);
    let next = args.offset + args.limit;
    (true, (next <= MAX_OFFSET).then_some(next))
}

async fn visible(record: &Records, tx: &mut Transaction) -> Result<()> {
    if !record.has_access(tx, Operation::Read).await?
        || record.exists(tx).await?.len() != record.len()
    {
        return Err(unavailable());
    }
    Ok(())
}

// Do not traverse a delegated field using a cached relation label. Check the record and
// field on each delegate in the caller's environment before reaching the physical field.
async fn owner(
    tx: &mut Transaction,
    mut record: Records,
    requested: &str,
) -> Result<(Records, &'static str)> {
    let mut name = record.spec().field(requested).ok_or_else(unavailable)?.name;
    loop {
        visible(&record, tx).await?;
        let field = record.spec().field(name).ok_or_else(unavailable)?;
        if field.secret
            || field.encrypted
            || !tx
                .has_field_access(record.env(), record.model_name(), name, FieldOp::Read)
                .await?
        {
            return Err(unavailable());
        }
        let Some(inherited) = field.inherited else {
            return Ok((record, name));
        };
        let delegate = record.spec().field_by_id(inherited.delegate);
        if delegate.secret
            || delegate.encrypted
            || !tx
                .has_field_access(
                    record.env(),
                    record.model_name(),
                    delegate.name,
                    FieldOp::Read,
                )
                .await?
        {
            return Err(unavailable());
        }
        let parent = record.env().registry().model_by_id(inherited.parent);
        name = parent.field_by_id(inherited.parent_field).name;
        if record.is_empty() {
            // Model discovery has no source row. Only model and field checks apply.
            record = record.env().records(parent.name)?;
            continue;
        }
        let parent_record = record.related(tx, delegate.name).await?;
        if parent_record.len() != 1 {
            return Err(unavailable());
        }
        record = parent_record;
    }
}

async fn follow(
    tx: &mut Transaction,
    source: &Records,
    args: &Arguments,
    call: &ToolCall,
) -> Result<ToolResult> {
    let id = args.id.ok_or_else(unavailable)?;
    let name = args.field.as_deref().ok_or_else(unavailable)?;
    let (record, name) = owner(tx, source.browse([id])?, name).await?;
    let field = record.spec().field(name).ok_or_else(unavailable)?;
    let Some(comodel) = field.ty.comodel() else {
        return Err(Error::validation(
            "The selected field is not a relationship. Inspect describe_model to choose a relation.",
        ));
    };
    let targets = record.env().records(comodel)?;
    if !targets.has_access(tx, Operation::Read).await? {
        return Err(unavailable());
    }
    if !field.store || field.related.is_some() || field.compute.is_some() {
        return Err(Error::validation(
            "Computed or projected relations cannot be traversed directly. Follow their stored links individually.",
        ));
    }
    let mut ids = if field.ty.is_x2many() {
        record
            .read_x2many_page(tx, name, args.offset as u64, (args.limit + 1) as u64)
            .await?
    } else if matches!(field.ty, FieldType::Many2one { .. }) {
        match record.cell(tx, name).await? {
            Cell::Null => {
                return result(
                    call,
                    Some(comodel),
                    vec![],
                    json!({"status":"empty","target_model":comodel,"records":[],"has_more":false,"next_offset":null}),
                );
            }
            Cell::Id(id) => {
                visible(&targets.browse([id])?, tx).await?;
                if args.offset == 0 { vec![id] } else { vec![] }
            }
            _ => return Err(Error::invariant("Unexpected many2one value.")),
        }
    } else {
        return Err(Error::validation(
            "Only many2one, one2many and many2many fields can be traversed.",
        ));
    };
    let (has_more, next) = page_end(&mut ids, args);
    let page = targets.browse(ids.iter().copied())?;
    visible(&page, tx).await?;
    let mut rows: Vec<_> = ids.iter().map(|id| json!({"id":id})).collect();
    if let Some(rec_name) = page.spec().rec_name {
        let label = page.spec().field_by_id(rec_name);
        if matches!(label.ty, FieldType::Char { .. } | FieldType::Text)
            && label.store
            && label.compute.is_none()
            && label.related.is_none()
            && label.inherited.is_none()
            && !label.secret
            && !label.encrypted
            && tx
                .has_field_access(page.env(), comodel, label.name, FieldOp::Read)
                .await?
        {
            for (row, cell) in rows.iter_mut().zip(page.cells(tx, label.name).await?) {
                if let Cell::Str(text) = cell {
                    row["label"] = json!(text.chars().take(256).collect::<String>());
                }
            }
        }
    }
    let status = if rows.is_empty() {
        "no_visible_records"
    } else {
        "visible"
    };
    result(
        call,
        Some(comodel),
        ids,
        json!({"status":status,"target_model":comodel,"records":rows,"has_more":has_more,"next_offset":next}),
    )
}

/// Describe or traverse using the already authenticated chat turn's read transaction.
///
/// # Errors
/// Rejects elevated or invalid contexts, invalid shapes, unsupported fields and ORM failures.
/// Unknown and inaccessible fields/records have the same opaque result.
pub async fn execute(tx: &mut Transaction, call: &ToolCall) -> Result<ToolResult> {
    let env = tx.env();
    if env.su()
        || env.principal().kind() != PrincipalKind::User
        || env.principal().actor().is_some()
        || !matches!(env.principal().elevation(), Elevation::None)
        || env.company()?.is_none()
    {
        return Err(Error::access(
            "An ordinary signed-in user and current company are required.",
        ));
    }
    let args = Arguments::parse(call.name(), call.arguments())?;
    let hidden = || {
        result(
            call,
            None,
            vec![],
            json!({"status":"unavailable","hint":"The model, field or record could not be read in this scope. Do not infer a missing value or a user permission failure."}),
        )
    };
    if env
        .registry()
        .model(&args.model)
        .is_none_or(|s| s.is_abstract())
    {
        return hidden();
    }
    let source = env.records(&args.model)?;
    if !source.has_access(tx, Operation::Read).await? {
        return hidden();
    }
    let value = match call.name() {
        DESCRIBE => describe(tx, &source, &args, call).await,
        RELATION => follow(tx, &source, &args, call).await,
        _ => return Err(Error::validation("Unsupported schema tool.")),
    };
    match value {
        Err(e) if matches!(e.kind(), ErrorKind::Access | ErrorKind::Missing) => hidden(),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "validated test fixtures")]
    use super::*;

    #[test]
    fn relation_tools_support_openai_strict_mode_and_existing_page_defaults() {
        for tool in [
            describe_model_spec().unwrap(),
            read_relation_spec().unwrap(),
        ] {
            erp_addon_ai_base::encoding::validate_openai_tool_schema(tool.input_schema()).unwrap();
        }
        let args =
            Arguments::parse(DESCRIBE, &json!({"model":"product.template","field":null})).unwrap();
        assert_eq!((args.offset, args.limit), (0, default_limit()));
        assert!(
            Arguments::parse(
                RELATION,
                &json!({"model":"product.template","field":"categ_id","id":1,"offset":0,"limit":25})
            )
            .is_ok()
        );
    }

    #[test]
    fn relation_request_accepts_one_typed_hop_and_bounded_page() {
        let args =
            json!({"model":"product.template","field":"categ_id","id":1,"limit":2,"offset":2});
        let parsed = Arguments::parse(RELATION, &args).unwrap();
        let mut visible = vec![5, 9, 11];
        assert_eq!(page_end(&mut visible, &parsed), (true, Some(4)));
        assert_eq!(visible, [5, 9]);
        assert_eq!(page_end(&mut visible, &parsed), (false, None));
        let boundary = Arguments {
            offset: MAX_OFFSET,
            ..parsed
        };
        assert_eq!(page_end(&mut vec![1, 2, 3], &boundary), (true, None));
        for (key, bad) in [
            ("field", json!("product_id.categ_id")),
            ("id", json!(0)),
            ("limit", json!(0)),
            ("limit", json!(51)),
            ("offset", json!(100001)),
            ("context", json!({"sudo":true})),
        ] {
            let mut invalid = args.clone();
            invalid[key] = bad;
            assert!(Arguments::parse(RELATION, &invalid).is_err());
        }
    }
    #[test]
    fn metadata_accepts_exact_field_and_never_record_selection() {
        assert!(
            Arguments::parse(
                DESCRIBE,
                &json!({"model":"product.template","field":"categ_id"})
            )
            .is_ok()
        );
        assert!(Arguments::parse(DESCRIBE, &json!({"model":"product.template","id":1})).is_err());
        assert!(Arguments::parse(DESCRIBE, &json!({"model":"product..template"})).is_err());
    }
}
