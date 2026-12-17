// SPDX-License-Identifier: MIT OR Apache-2.0
//! The constrained A2UI catalog shared by interactive turns and reusable insights.
//! Business data, RPC arguments and authorization never come from the layout.
use erp_sdk::{
    ai::{ToolName, ToolSpec},
    prelude::*,
};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};

pub const VERSION: &str = "1.0";
pub const CATALOG_ID: &str = "urn:erpforall:assistant:1";

fn identifier(s: &str, max: usize, lower: bool) -> bool {
    s.len() <= max
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes().all(|b| {
            (b.is_ascii_alphanumeric() || b == b'_') && (!lower || !b.is_ascii_uppercase())
        })
}

fn qualified(s: &str) -> bool {
    s.len() <= 128 && s.split('.').all(|part| identifier(part, 63, true))
}

fn plain(value: &Json, max: usize) -> bool {
    value.as_str().is_some_and(|s| {
        !s.trim().is_empty()
            && s.len() <= max
            && !s.contains(['<', '>'])
            && !s.chars().any(|c| c.is_control() && c != '\n')
    })
}

/// Describe only the version of the catalog mounted by this browser.
///
/// # Errors
/// Refuses malformed extension keys or an invalid built-in tool.
pub fn spec(keys: &[String]) -> Result<ToolSpec> {
    if keys.len() > 64 || keys.iter().any(|k| !qualified(k) || !k.contains('.')) {
        return Err(Error::validation("Invalid assistant component key."));
    }
    let mut description = String::from(
        "JSON array of up to 64 flat nodes with unique id and component, root id root, depth <=8. Row/Column/Grid/Card: children (id array). Tabs/Stepper: children and labels. Text/Badge/Alert: text (plain). Divider. Metric/Chart/Table: panel (zero-based index in successful aggregate_records results of this turn, in order, max 8), optional title, Chart variant bar/line. Metric needs ungrouped totals. Filter: field, panels (indices), kind date or choice, label. One choice filter lets the user select one or more groups. Link it only to panels grouped by that field. ActionForm: name (exact offered action); no values. Artifact: index of existing render_canvas output (zero-based). No HTML, code, URLs or raw figures.",
    );
    if !keys.is_empty() {
        description.push_str(&format!(
            " Addon: optional panel and key from {}.",
            keys.join(", ")
        ));
    }
    let Json::Object(schema) = json!({"type":"object","additionalProperties":false,
        "properties":{"title":{"type":"string"},"components_json":{"type":"string","description":description},
         "revise":{"type":"boolean","description":"True only when replacing the preceding analysis. Rerun queries; keep stable component ids."}},
        "required":["title","components_json","revise"]})
    else {
        return Err(Error::programming("Invalid composition schema."));
    };
    ToolSpec::new(ToolName::new("compose_ui").map_err(|e|Error::programming(e.to_string()))?,
        "Build an interactive dashboard, form or workflow in chat and Canvas. Call once, last, after authorized queries. Discover actions before reads with find_actions. Use ActionForm for changes and let the user review each step. Reuse a panel for several views. Never claim a form has executed.",schema)
        .map_err(|e|Error::programming(e.to_string()))
}

/// Check every edge and property, including unreachable nodes and alternate entry points.
///
/// # Errors
/// Rejects unknown component types, dangling references, cycles and unsupported properties.
pub fn validate_layout(components: &Json, panel_count: usize) -> Result<()> {
    let invalid = || {
        Error::validation(
            "Invalid assistant layout. Use one rooted tree of catalog components and valid panel references.",
        )
    };
    let nodes = components
        .as_array()
        .filter(|v| (1..=64).contains(&v.len()))
        .ok_or_else(invalid)?;
    let mut graph = BTreeMap::new();
    let panel = |value: &Json| value.as_u64().is_some_and(|v| v < panel_count as u64);
    let mut uses = BTreeSet::new();
    for node in nodes {
        let obj = node.as_object().ok_or_else(invalid)?;
        let id = node["id"]
            .as_str()
            .filter(|s| identifier(s, 48, false))
            .ok_or_else(invalid)?;
        let kind = node["component"].as_str().ok_or_else(invalid)?;
        let mut children = Vec::new();
        let allowed: &[&str] = match kind {
            "Column" | "Grid" | "Row" | "Card" | "Tabs" | "Stepper" => {
                for v in node["children"]
                    .as_array()
                    .filter(|v| !v.is_empty() && v.len() <= 63)
                    .ok_or_else(invalid)?
                {
                    children.push(v.as_str().ok_or_else(invalid)?);
                }
                if matches!(kind, "Tabs" | "Stepper") {
                    if !node["labels"].as_array().is_some_and(|v| {
                        v.len() == children.len() && v.iter().all(|s| plain(s, 160))
                    }) {
                        return Err(invalid());
                    }
                    &["children", "labels"]
                } else {
                    &["children"]
                }
            }
            "Text" | "Badge" | "Alert" if plain(&node["text"], 1024) => &["text"],
            "Divider" => &[],
            "Metric" | "Chart" | "Table"
                if panel(&node["panel"]) && obj.get("title").is_none_or(|t| plain(t, 160)) =>
            {
                uses.insert(node["panel"].as_u64());
                if kind == "Chart"
                    && obj
                        .get("variant")
                        .is_none_or(|v| matches!(v.as_str(), Some("bar" | "line")))
                {
                    &["panel", "title", "variant"]
                } else {
                    &["panel", "title"]
                }
            }
            "Filter"
                if plain(&node["label"], 160)
                    && node["field"]
                        .as_str()
                        .is_some_and(|s| identifier(s, 63, true))
                    && matches!(node["kind"].as_str(), Some("date" | "choice")) =>
            {
                let slots = node["panels"].as_array().ok_or_else(invalid)?;
                if slots.is_empty()
                    || slots.len() > panel_count
                    || !slots.iter().all(panel)
                    || slots
                        .iter()
                        .map(Json::as_u64)
                        .collect::<BTreeSet<_>>()
                        .len()
                        != slots.len()
                {
                    return Err(invalid());
                }
                &["field", "kind", "label", "panels"]
            }
            "ActionForm" if node["name"].as_str().is_some_and(qualified) => &["name"],
            "Artifact" if node["index"].as_u64().is_some_and(|i| i < 12) => &["index"],
            "Addon"
                if node["key"]
                    .as_str()
                    .is_some_and(|s| s.contains('.') && qualified(s))
                    && obj.get("panel").is_none_or(panel) =>
            {
                if obj.contains_key("panel") {
                    uses.insert(node["panel"].as_u64());
                }
                &["key", "panel"]
            }
            _ => return Err(invalid()),
        };
        if obj
            .keys()
            .any(|k| k != "id" && k != "component" && !allowed.contains(&k.as_str()))
            || graph.insert(id, children).is_some()
        {
            return Err(invalid());
        }
    }
    let mut pending = vec![("root", 1)];
    while let Some((id, depth)) = pending.pop() {
        if depth > 8 {
            return Err(invalid());
        }
        for child in graph.remove(id).ok_or_else(invalid)? {
            pending.push((child, depth + 1));
        }
    }
    if !graph.is_empty() || uses.len() != panel_count {
        return Err(invalid());
    }
    Ok(())
}

/// Validate a transient layout and the live query metadata in the caller's environment.
///
/// # Errors
/// Fails if the reader no longer has access or a filter or query is unsupported.
pub async fn check(tx: &mut Transaction, definition: &str) -> Result<()> {
    crate::insights::validate_surface(tx, definition).await
}

/// Save only the structure needed to refine an analysis, without values or user-entered text.
///
/// # Errors
/// Fails if the submission is no longer owned by this user.
pub async fn remember(
    tx: &mut Transaction,
    session: i64,
    request: Uuid,
    components: &Json,
) -> Result<()> {
    let Some(nodes) = components.as_array() else {
        return Err(Error::invariant("Missing UI components."));
    };
    let mut shape = Vec::new();
    for node in nodes {
        if matches!(node["component"].as_str(), Some("ActionForm" | "Artifact")) {
            return Ok(());
        }
        let mut item = node
            .as_object()
            .cloned()
            .ok_or_else(|| Error::invariant("Invalid UI component."))?;
        item.retain(|key, _| !matches!(key.as_str(), "text" | "title" | "label" | "labels"));
        shape.push(item);
    }
    let uid = tx.env().user_id().get();
    if tx.execute("UPDATE ai_submission SET ui_layout=$1::text::jsonb WHERE session_id=$2 AND request_id=$3::text::uuid AND owner_user_id=$4",
        &[&json!(shape).to_string(),&session,&request.to_string(),&uid]).await? !=1 {
        return Err(Error::access("The assistant conversation is unavailable."));
    }
    Ok(())
}

/// Return a layout hint for an already authorized conversation. It confers no action rights.
///
/// # Errors
/// Refuses a database failure or missing company.
pub async fn previous(tx: &mut Transaction, session: i64) -> Result<Option<String>> {
    let env = tx.env();
    let company = env
        .company_id()?
        .ok_or_else(|| Error::access("Select a company."))?;
    let rows=tx.query("SELECT q.ui_layout::text FROM ai_submission q JOIN ai_session s ON s.id=q.session_id
        WHERE s.id=$1 AND s.owner_user_id=$2 AND s.company_id=$3 AND q.ui_layout IS NOT NULL ORDER BY q.id DESC LIMIT 1",
        &[&session,&env.user_id().get(),&company]).await?;
    Ok(rows.first().map(|r| r.get(0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_tree_binds_valid_sources_only() {
        let tree = json!([{"id":"root","component":"Grid","children":["chart","form"]},
            {"id":"chart","component":"Chart","panel":0},{"id":"form","component":"ActionForm","name":"sale.order.action_confirm"}]);
        validate_layout(&tree, 1).unwrap();
        for (pointer, value) in [
            ("/0/children/0", json!("root")),
            ("/0/children/1", json!("chart")),
            ("/0/children/1", json!("missing")),
            ("/1/panel", json!(1)),
            ("/2/name", json!("/api")),
            ("/1/component", json!("Html")),
        ] {
            let mut bad = tree.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(validate_layout(&bad, 1).is_err());
        }
        let mut bad = tree;
        bad[2]["arguments"] = json!({"ids":[1]});
        assert!(validate_layout(&bad, 1).is_err());
        assert!(
            validate_layout(
                &json!([{"id":"root","component":"Text","text":"<script>"}]),
                0
            )
            .is_err()
        );
        assert!(spec(&["sale.card".into()]).is_ok());
        assert!(spec(&["sale;bad".into()]).is_err());
    }
}
