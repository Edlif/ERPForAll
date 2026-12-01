// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use super::{BUILTINS, builtin_tools};

pub(super) const MAX_ENTRIES: usize = 128;
pub(super) const MAX_FILE: usize = 16 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Definition {
    pub key: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub read_models: Vec<String>,
    #[serde(default)]
    pub phrases: Vec<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub instruction: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolFile {
    key: String,
    name: String,
    description: String,
    target: String,
    model: Option<String>,
}

pub(super) fn identifier(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= 63
        && word.as_bytes()[0].is_ascii_lowercase()
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
pub(super) fn model_name(word: &str) -> bool {
    !word.is_empty() && word.len() <= 127 && word.split('.').all(identifier)
}
fn short(text: &str, max: usize) -> bool {
    !text.trim().is_empty()
        && text.trim() == text
        && text.len() <= max
        && !text.chars().any(char::is_control)
}
fn list(input: Option<&String>, default: Vec<String>) -> Result<Vec<String>> {
    let Some(input) = input else {
        return Ok(default);
    };
    serde_json::from_str::<Vec<String>>(input)
        .map_err(|_| Error::validation("Skill lists must be inline JSON arrays of strings."))
}
fn skill_file(file: &str) -> Result<Definition> {
    let file = file.replace("\r\n", "\n");
    let (header, body) = file
        .trim_start_matches('\u{feff}')
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .ok_or_else(|| Error::validation("SKILL.md needs front matter between two --- lines."))?;
    let mut fields = std::collections::BTreeMap::new();
    for line in header.lines().filter(|s| !s.trim().is_empty()) {
        let (k, v) = line
            .split_once(':')
            .ok_or_else(|| Error::validation("Invalid SKILL.md front matter."))?;
        if !matches!(
            k,
            "name" | "description" | "phrases" | "read_models" | "tools"
        ) || fields.insert(k, v.trim().to_string()).is_some()
        {
            return Err(Error::validation("Unknown or duplicate SKILL.md header."));
        }
    }
    let key = fields
        .remove("name")
        .ok_or_else(|| Error::validation("Missing skill name."))?;
    let description = fields
        .remove("description")
        .ok_or_else(|| Error::validation("Missing skill description."))?;
    let phrase = key.replace(['-', '_', '.'], " ");
    let phrases = list(fields.get("phrases"), vec![phrase.clone()])?;
    let instruction = body.trim().to_string();
    if key.len() > 96
        || !key.split(['-', '.']).all(identifier)
        || instruction.is_empty()
        || instruction.len() > 8192
        || instruction
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(Error::validation(
            "Skill needs a lowercase technical name and 1–8192 bytes of Markdown instructions.",
        ));
    }
    let tools = list(fields.get("tools"), vec!["describe_model".into()])?;
    let read_models = list(fields.get("read_models"), vec![])?;
    for (items, max) in [(&phrases, 32), (&tools, 8), (&read_models, 8)] {
        if items.len() > max || items.iter().collect::<BTreeSet<_>>().len() != items.len() {
            return Err(Error::validation(
                "Skill references must be unique and within the declared limits.",
            ));
        }
    }
    if tools.is_empty()
        || tools.iter().any(|k| !identifier(k))
        || phrases.is_empty()
        || phrases
            .iter()
            .any(|p| !short(p, 80) || !p.chars().any(char::is_alphanumeric))
        || read_models.iter().any(|m| !model_name(m))
    {
        return Err(Error::validation(
            "Invalid skill phrases, required models or required tools.",
        ));
    }
    Ok(Definition {
        key,
        name: phrase,
        description,
        target: String::new(),
        model: None,
        read_models,
        phrases,
        tools,
        instruction,
    })
}

pub(super) fn parse(kind: &str, file: &str) -> Result<Definition> {
    if file.len() > MAX_FILE {
        return Err(Error::validation("The import exceeds 16 KiB."));
    }
    let def = match kind {
        "tool" => {
            let tool: ToolFile=serde_json::from_str(file).map_err(|_| Error::validation("Expected a tool JSON object with key, name, description, target, and optional model."))?;
            if !identifier(&tool.key)
                || tool.key.starts_with("erp_")
                || builtin_tools().contains(&tool.key.as_str())
            {
                return Err(Error::validation("Invalid or reserved uploaded tool key."));
            }
            let portable = matches!(
                tool.target.as_str(),
                "describe_model" | "search_records" | "aggregate_records" | "read_relation"
            );
            if portable && !tool.model.as_deref().is_some_and(model_name)
                || !portable
                    && (tool.model.is_some()
                        || !tool
                            .target
                            .rsplit_once('.')
                            .is_some_and(|(m, n)| model_name(m) && identifier(n)))
            {
                return Err(Error::validation(
                    "Set a fixed model for a schema, relation, search or aggregate tool, or name a registered ERP action as model.method.",
                ));
            }
            Definition {
                key: tool.key,
                name: tool.name,
                description: tool.description,
                target: tool.target,
                model: tool.model,
                read_models: vec![],
                phrases: vec![],
                tools: vec![],
                instruction: String::new(),
            }
        }
        "skill" => skill_file(file)?,
        _ => return Err(Error::validation("Expected tool or skill.")),
    };
    if !short(&def.name, 120) || !short(&def.description, 512) {
        return Err(Error::validation(
            "A title up to 120 bytes and description up to 512 bytes are required.",
        ));
    }
    Ok(def)
}

pub(super) fn native_model(tool: &Definition) -> Option<&str> {
    if BUILTINS.iter().any(|(key, _)| *key == tool.target) {
        tool.model.as_deref()
    } else {
        tool.target.rsplit_once('.').map(|(m, _)| m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_tool_accepts_only_scoped_native_bindings() {
        let spec = include_str!("../../examples/product-schema.json");
        assert!(parse("tool", spec).is_ok());
        for invalid in [
            spec.replace("product_schema", "find_models"),
            spec.replace("describe_model", "exec"),
            spec.replace("product.template", ""),
            spec.replace("\"model\":", "\"override_acl\":true,\"model\":"),
            spec.replace("product_schema", "erp_shell"),
        ] {
            assert!(parse("tool", &invalid).is_err());
        }
        assert!(parse("tool",r#"{"key":"confirm","name":"Confirm","description":"Confirm a document","target":"sale.order.action_confirm"}"#).is_ok());
    }
    #[test]
    fn skill_supports_kit_headers_and_optional_bound_references() -> Result<()> {
        let skill = parse(
            "skill",
            include_str!("../../examples/erpforall-knowledge-graph/SKILL.md"),
        )?;
        assert!(skill.tools.contains(&"read_relation".into()));
        assert_eq!(skill.key, "erpforall-knowledge-graph");
        let simple = "---\nname: relation-lookup\ndescription: Inspect relations\n---\nCheck visible fields.";
        let imported = parse("skill", simple)?;
        assert_eq!(imported.tools, ["describe_model"]);
        assert_eq!(imported.phrases, ["relation lookup"]);
        assert!(
            parse(
                "skill",
                &simple.replace("description:", "name: another\ndescription:")
            )
            .is_err()
        );
        assert!(
            parse(
                "skill",
                &simple.replace(
                    "description:",
                    "tools: [\"missing\",\"missing\"]\ndescription:"
                )
            )
            .is_err()
        );
        Ok(())
    }
}
