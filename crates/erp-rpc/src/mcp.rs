// SPDX-License-Identifier: MIT OR Apache-2.0
//! Credential-scoped business operations available to native MCP clients.
mod catalog;
mod request;
pub use catalog::readable_field_descriptions;
pub(crate) use catalog::{available, project, recheck_cached, require_existing};
use erp_fields::{Error, Result};
pub(crate) use request::Request;
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

const SEARCH: &[&str] = &["domain", "order", "limit", "offset"];
struct Definition {
    name: &'static str,
    method: &'static str,
    keys: &'static [&'static str],
    required: &'static [&'static str],
    description: &'static str,
}

impl Definition {
    fn effect(&self) -> erp_orm::rpc::Effect {
        use erp_orm::rpc::Effect;
        match self.method {
            "unlink" => Effect::Destructive,
            "create" | "write" | "copy" | "onchange" | "default_get" => Effect::Write,
            _ => Effect::Read,
        }
    }
}

const fn operation(
    name: &'static str,
    method: &'static str,
    keys: &'static [&'static str],
    required: &'static [&'static str],
    description: &'static str,
) -> Definition {
    Definition {
        name,
        method,
        keys,
        required,
        description,
    }
}
const OPERATIONS: &[Definition] = &[
    operation(
        "erp_search",
        "search",
        SEARCH,
        &[],
        "Find authorized record IDs matching a domain.",
    ),
    operation(
        "erp_search_count",
        "search_count",
        &["domain"],
        &[],
        "Count matching authorized records.",
    ),
    operation(
        "erp_search_read",
        "search_read",
        &["fields", "domain", "order", "limit", "offset"],
        &["fields"],
        "Search records and return the explicitly selected fields.",
    ),
    operation(
        "erp_read",
        "read",
        &["ids", "fields"],
        &["ids", "fields"],
        "Read selected fields for record IDs.",
    ),
    operation(
        "erp_read_group",
        "formatted_read_group",
        &["domain", "groupby", "aggregates", "limit", "offset"],
        &["groupby", "aggregates"],
        "Aggregate authorized records. Group monetary measures by currency.",
    ),
    operation(
        "erp_name_search",
        "name_search",
        &["name", "domain", "limit"],
        &["name"],
        "Look up ids and names by the explicitly readable name field.",
    ),
    operation(
        "erp_has_access",
        "has_access",
        &["ids", "operation"],
        &["operation"],
        "Check an operation for a model or named records within this connection.",
    ),
    operation(
        "erp_default_get",
        "default_get",
        &["fields"],
        &["fields"],
        "Request authorized form defaults for explicit fields.",
    ),
    operation(
        "erp_onchange",
        "onchange",
        &["ids", "values", "field_names", "fields"],
        &["values", "field_names", "fields"],
        "Simulate form changes with caller-visible fields.",
    ),
    operation(
        "erp_create",
        "create",
        &["vals_list"],
        &["vals_list"],
        "Create one or more records with explicit scalar values.",
    ),
    operation(
        "erp_write",
        "write",
        &["ids", "vals"],
        &["ids", "vals"],
        "Update the editable fields of selected records.",
    ),
    operation(
        "erp_copy",
        "copy",
        &["ids", "default"],
        &["ids"],
        "Copy one record of an opted-in model.",
    ),
    operation(
        "erp_unlink",
        "unlink",
        &["ids"],
        &["ids"],
        "Delete selected records of an opted-in model.",
    ),
];

fn invalid() -> Error {
    Error::validation(
        "Invalid MCP business operation arguments. Discover the model and its fields first.",
    )
}
fn denied() -> Error {
    Error::access("The requested model, operation, record or field is unavailable.")
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
fn property(name: &str) -> Value {
    let ident = json!({"type":"string","pattern":"^[a-z][a-z0-9_]*$","maxLength":128});
    let scalar = json!({"type":["string","number","boolean","null"]});
    let vals =
        json!({"type":"object","maxProperties":32,"minProperties":1,"additionalProperties":scalar});
    match name {
        "model" => {
            json!({"type":"string","maxLength":128,"description":"Installed technical model returned by model discovery."})
        }
        "ids" => {
            json!({"type":"array","maxItems":100,"uniqueItems":true,"items":{"type":"integer","minimum":1}})
        }
        "fields" | "field_names" => {
            json!({"type":"array","minItems":1,"maxItems":32,"items":ident,"uniqueItems":true})
        }
        "aggregates" | "groupby" => {
            json!({"type":"array","maxItems":16,"items":{"type":"string","maxLength":128},"uniqueItems":true})
        }
        "domain" => {
            json!({"type":"array","maxItems":32,"items":{"type":"array","minItems":3,"maxItems":3},"description":"AND of [field, operator, scalar] triples. in and not in take a bounded scalar array."})
        }
        "offset" => json!({"type":"integer","minimum":0,"maximum":1000000}),
        "limit" => json!({"type":"integer","minimum":1,"maximum":100,"default":40}),
        "name" | "order" => json!({"type":"string","maxLength":256}),
        "operation" => json!({"type":"string","enum":["read","create","write","unlink"]}),
        "vals_list" => json!({"type":"array","minItems":1,"maxItems":50,"items":vals}),
        _ => vals,
    }
}

/// Client schemas for the bounded generic operations. Target admission is always per call.
pub fn tools() -> Vec<Value> {
    OPERATIONS
        .iter()
        .map(|op| {
            let mut properties = serde_json::Map::new();
            properties.insert("model".into(), property("model"));
            for key in op.keys {
                properties.insert((*key).into(), property(key));
            }
            let write_effect = op.effect() != erp_orm::rpc::Effect::Read;
            if write_effect {
                properties.insert(
                    "idempotency_key".into(),
                    json!({
                        "type": "string", "format": "uuid",
                        "description": "Use the same key for retries and resumption after approval."
                    }),
                );
            }
            let mut required = op.required.to_vec();
            required.push("model");
            json!({
                "name": op.name,
                "description": op.description,
                "inputSchema": {
                    "type": "object", "properties": properties,
                    "required": required, "additionalProperties": false
                },
                "annotations": {
                    "readOnlyHint": !write_effect, "destructiveHint": matches!(op.method,"write"|"unlink"),
                    "openWorldHint": false
                }
            })
        })
        .collect()
}

/// Resolve the public tool to its audited native RPC route and raw business arguments.
/// Calling code must mark the resulting request with [`crate::RpcCall::mcp_business`].
///
/// # Errors
/// Refuses unknown tools, technical model names and malformed arguments.
pub fn prepare_call(name: &str, args: &Value) -> Result<(String, Vec<u8>)> {
    let method = OPERATIONS
        .iter()
        .find(|op| op.name == name)
        .ok_or_else(invalid)?
        .method;
    let mut args = args.as_object().cloned().ok_or_else(invalid)?;
    let model = args.remove("model").ok_or_else(invalid)?;
    let model = model
        .as_str()
        .filter(|s| s.len() <= 128 && s.split('.').all(identifier))
        .ok_or_else(invalid)?;
    let args = Value::Object(args);
    let request = Request::new(method, args.clone())?;
    // The native display_name resolver can use computed labels (sometimes under elevated
    // rights). Search the permitted name field and request only its scalar value instead.
    let (method, args) = if method == "name_search" {
        let mut domain = request.kwargs["domain"]
            .as_array()
            .cloned()
            .ok_or_else(invalid)?;
        if domain.len() >= 32 {
            return Err(invalid());
        }
        domain.push(json!(["name", "ilike", request.kwargs["name"]]));
        (
            "search_read",
            json!({"fields":["id","name"],"domain":domain,"limit":request.requested["limit"]}),
        )
    } else {
        (method, args)
    };
    Ok((
        format!("/json/2/{model}/{method}"),
        serde_json::to_vec(&args).map_err(|_| invalid())?,
    ))
}
