// SPDX-License-Identifier: MIT OR Apache-2.0
use super::{OPERATIONS, identifier, invalid};
use erp_fields::Result;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Debug)]
pub(crate) struct Request {
    pub kwargs: Value,
    pub fields: BTreeSet<String>,
    pub writes: BTreeSet<String>,
    pub requested: Value,
}

fn scalar(v: &Value) -> bool {
    v.is_null() || v.is_boolean() || v.is_number() || v.as_str().is_some_and(|s| s.len() <= 8192)
}

fn names(value: &Value, max: usize, min: usize) -> Result<Vec<&str>> {
    let list = value
        .as_array()
        .filter(|a| (min..=max).contains(&a.len()))
        .ok_or_else(invalid)?;
    let strings = list
        .iter()
        .map(|v| v.as_str().filter(|s| s.len() <= 128).ok_or_else(invalid))
        .collect::<Result<Vec<_>>>()?;
    if strings.iter().copied().collect::<BTreeSet<_>>().len() != strings.len() {
        return Err(invalid());
    }
    Ok(strings)
}

impl Request {
    pub fn new(method: &str, args: Value) -> Result<Self> {
        let definition = OPERATIONS
            .iter()
            .find(|op| op.method == method)
            .ok_or_else(invalid)?;
        let keys = definition.keys;
        let required = definition.required;
        let mut args = args.as_object().cloned().ok_or_else(invalid)?;
        if args.keys().any(|key| !keys.contains(&key.as_str()))
            || required.iter().any(|key| !args.contains_key(*key))
        {
            return Err(invalid());
        }
        let mut fields = BTreeSet::new();
        let mut writes = BTreeSet::new();
        if let Some(ids) = args.get("ids") {
            let ids = ids
                .as_array()
                .filter(|v| v.len() <= 100)
                .ok_or_else(invalid)?;
            if ids.is_empty() && !matches!(method, "has_access" | "onchange")
                || method == "copy" && ids.len() != 1
                || method == "onchange" && ids.len() > 1
                || ids.iter().any(|id| !id.as_i64().is_some_and(|i| i > 0))
                || ids
                    .iter()
                    .filter_map(Value::as_i64)
                    .collect::<BTreeSet<_>>()
                    .len()
                    != ids.len()
            {
                return Err(invalid());
            }
        }
        for arg in ["fields", "field_names"] {
            if let Some(list) = args.get(arg) {
                for f in names(list, 32, 1)? {
                    if !identifier(f) {
                        return Err(invalid());
                    }
                    fields.insert(f.to_owned());
                }
            }
        }
        if let Some(order) = args.get("order") {
            let order = order
                .as_str()
                .filter(|s| s.len() <= 256)
                .ok_or_else(invalid)?;
            let terms = order.split(',').collect::<Vec<_>>();
            if terms.len() > 4 {
                return Err(invalid());
            }
            for term in terms {
                let mut words = term.split_ascii_whitespace();
                let key = words.next().filter(|s| identifier(s)).ok_or_else(invalid)?;
                if !matches!(words.next(), None | Some("asc" | "desc")) || words.next().is_some() {
                    return Err(invalid());
                }
                fields.insert(key.to_owned());
            }
        } else if matches!(method, "search" | "search_read") {
            args.insert("order".into(), json!("id asc"));
        }
        if keys.contains(&"domain") {
            let domain = args
                .entry("domain")
                .or_insert(json!([]))
                .as_array()
                .filter(|a| a.len() <= 32)
                .ok_or_else(invalid)?;
            for term in domain {
                let [key, op, rhs] = term.as_array().map(Vec::as_slice).ok_or_else(invalid)? else {
                    return Err(invalid());
                };
                let key = key.as_str().filter(|s| identifier(s)).ok_or_else(invalid)?;
                let op = op.as_str().ok_or_else(invalid)?;
                let ok = match op {
                    "in" | "not in" => rhs
                        .as_array()
                        .is_some_and(|v| v.len() <= 100 && v.iter().all(scalar)),
                    "=" | "!=" | ">" | ">=" | "<" | "<=" => scalar(rhs),
                    "like" | "ilike" => rhs.as_str().is_some_and(|s| s.len() <= 256),
                    _ => false,
                };
                if !ok {
                    return Err(invalid());
                }
                fields.insert(key.to_owned());
            }
        }
        for arg in ["aggregates", "groupby"] {
            if let Some(list) = args.get(arg) {
                for expr in names(list, 16, usize::from(arg == "aggregates"))? {
                    if arg == "aggregates" && expr == "__count" {
                        continue;
                    }
                    let (key, modifier) = expr
                        .split_once(':')
                        .map_or((expr, None), |(k, m)| (k, Some(m)));
                    if !identifier(key)
                        || (arg == "aggregates"
                            && !matches!(
                                modifier,
                                Some("sum" | "avg" | "min" | "max" | "count" | "count_distinct")
                            ))
                        || (arg == "groupby"
                            && !matches!(
                                modifier,
                                None | Some("day" | "week" | "month" | "quarter" | "year")
                            ))
                    {
                        return Err(invalid());
                    }
                    fields.insert(key.to_owned());
                }
            }
        }
        if keys.contains(&"limit") {
            let limit = args.entry("limit").or_insert(json!(40));
            if !limit.as_u64().is_some_and(|n| (1..=100).contains(&n)) {
                return Err(invalid());
            }
        }
        if let Some(offset) = args.get("offset")
            && !offset.as_u64().is_some_and(|n| n <= 1_000_000)
        {
            return Err(invalid());
        }
        if let Some(name) = args.get("name") {
            if !name.as_str().is_some_and(|s| s.len() <= 256) {
                return Err(invalid());
            }
            fields.insert("name".into());
        }
        if let Some(op) = args.get("operation")
            && !matches!(op.as_str(), Some("read" | "write" | "create" | "unlink"))
        {
            return Err(invalid());
        }
        for key in ["vals_list", "values", "vals", "default"] {
            let Some(value) = args.get(key) else {
                continue;
            };
            let maps = if key == "vals_list" {
                value
                    .as_array()
                    .filter(|v| (1..=50).contains(&v.len()))
                    .ok_or_else(invalid)?
                    .as_slice()
            } else {
                std::slice::from_ref(value)
            };
            for map in maps {
                let map = map
                    .as_object()
                    .filter(|m| (1..=32).contains(&m.len()))
                    .ok_or_else(invalid)?;
                for (field, val) in map {
                    if !identifier(field) || !scalar(val) {
                        return Err(invalid());
                    }
                    fields.insert(field.to_owned());
                    writes.insert(field.to_owned());
                }
            }
        }
        fields.insert("id".into());
        let requested = Value::Object(args.clone());
        // One extra authorized row proves whether this page has a successor. The sentinel
        // is removed before relations are inspected or data is serialized to the client.
        if let Some(limit) = requested["limit"].as_u64() {
            args.insert("limit".into(), json!(limit + 1));
        }
        if matches!(method, "read" | "search_read") {
            args.insert("load".into(), Value::Null);
        }
        if method == "onchange" {
            let list = args.remove("fields").ok_or_else(invalid)?;
            let spec = names(&list, 32, 1)?
                .into_iter()
                .map(|f| (f.to_owned(), json!({})))
                .collect();
            args.insert("fields_spec".into(), Value::Object(spec));
        }
        Ok(Self {
            kwargs: Value::Object(args),
            requested,
            fields,
            writes,
        })
    }
}
