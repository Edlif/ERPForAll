// SPDX-License-Identifier: MIT OR Apache-2.0
//! Native administration dialogs. All catalog changes use the same operator methods as RPC.
use super::{
    admin,
    definition::{self, Definition},
    models::AiCapability,
};
use erp_sdk::{Operation, prelude::*};
use serde_json::{Value as Json, json};

const CONFIGURE: &str = "ai.capability.configure.wizard";
const IMPORT: &str = "ai.capability.import.wizard";
const REVIEW: &str = "ai.capability.review.wizard";

#[model(name = "ai.capability.configure.wizard", description = "Configure Assistant Capability",
    kind = "transient", transient_max_age_seconds = 3600,
    company_access = direct(field = "company_id", branch = "exact", empty = "deny"))]
struct ConfigureWizard {
    #[field(many2one, comodel = "ai.capability", required, ondelete = "cascade")]
    capability_id: Option<RecId>,
    #[field(many2one, comodel = "res.company", required, ondelete = "cascade")]
    company_id: Option<RecId>,
    #[field(boolean, string = "Enabled by default")]
    default_enabled: bool,
    #[field(selection, required, selection = [("inherit", "Use global default"), ("enabled", "Enabled"), ("disabled", "Disabled")], string = "Company override")]
    override_mode: Option<Arc<str>>,
    #[field(boolean)]
    original_default: bool,
    #[field(char, required)]
    original_mode: Option<Arc<str>>,
}

#[model(
    name = "ai.capability.import.wizard",
    description = "Import Assistant Definition",
    kind = "transient",
    transient_max_age_seconds = 3600
)]
struct ImportWizard {
    #[field(selection, required, selection = [("tool", "Tool"), ("skill", "Skill")])]
    kind: Option<Arc<str>>,
    #[field(many2one, comodel = "ai.capability", ondelete = "cascade")]
    capability_id: Option<RecId>,
    #[field(binary, string = "Definition file")]
    upload: Option<Blob>,
    #[field(char, string = "Filename")]
    filename: Option<Arc<str>>,
    #[field(text, string = "Paste definition")]
    content: Option<Arc<str>>,
}

#[model(name = "ai.capability.review.wizard", description = "Review Assistant Definition",
    kind = "transient", transient_max_age_seconds = 3600, rec_name = "name",
    company_access = direct(field = "company_id", branch = "exact", empty = "deny"))]
struct ReviewWizard {
    #[field(selection, required, selection = [("draft", "Save draft"), ("publish", "Publish")])]
    operation: Option<Arc<str>>,
    #[field(many2one, comodel = "ai.capability", ondelete = "cascade")]
    capability_id: Option<RecId>,
    #[field(many2one, comodel = "res.company", required, ondelete = "cascade")]
    company_id: Option<RecId>,
    #[field(selection, required, selection = [("tool", "Tool"), ("skill", "Skill")])]
    kind: Option<Arc<str>>,
    #[field(char, required)]
    name: Option<Arc<str>>,
    #[field(char, required)]
    key: Option<Arc<str>>,
    #[field(integer, required, string = "Version")]
    version: i32,
    #[field(text, required)]
    description: Option<Arc<str>>,
    #[field(char, required)]
    effect: Option<Arc<str>>,
    #[field(text, required, string = "Definition")]
    preview: Option<Arc<str>>,
    #[field(text)]
    content: Option<Arc<str>>,
    #[field(boolean, string = "Enabled by default")]
    default_enabled: bool,
}

fn action(value: Json) -> Value {
    Value::Json(Arc::new(value))
}
fn close() -> Value {
    action(json!({"type":"ir.actions.act_window_close"}))
}

fn invalid() -> Error {
    Error::validation("Reopen the Assistant configuration dialog.")
}
async fn string(tx: &mut Transaction, rec: &Records, field: &str) -> Result<String> {
    match rec.cell(tx, field).await? {
        Cell::Str(s) => Ok(s.to_string()),
        _ => Err(invalid()),
    }
}
async fn checked(tx: &mut Transaction, rec: &Records) -> Result<()> {
    rec.ensure_one()?;
    rec.check_access(tx, Operation::Read).await?;
    if rec.exists(tx).await?.is_empty() {
        return Err(Error::missing("This Assistant record is unavailable."));
    }
    Ok(())
}
async fn capability(tx: &mut Transaction, id: i64) -> Result<Records> {
    let rec = tx.env().records("ai.capability")?.browse([id])?;
    checked(tx, &rec).await?;
    if rec.cell(tx, "catalog_visible").await? != Cell::Bool(true) {
        return Err(Error::missing("This Assistant capability is unavailable."));
    }
    Ok(rec)
}
async fn selected(tx: &mut Transaction, rec: &Records) -> Result<Records> {
    let Cell::Id(id) = rec.cell(tx, "capability_id").await? else {
        return Err(invalid());
    };
    capability(tx, id).await
}
async fn current_company(tx: &mut Transaction, rec: &Records) -> Result<()> {
    let (_, cid) = admin::operator(tx).await?;
    checked(tx, rec).await?;
    if rec.cell(tx, "company_id").await? != Cell::Id(cid) {
        return Err(Error::validation(
            "Open this dialog in its original company.",
        ));
    }
    Ok(())
}
async fn saved_dialog(
    tx: &mut Transaction,
    model: &str,
    title: &str,
    vals: RawVals,
) -> Result<Value> {
    let rec = tx.env().records(model)?.create(tx, vec![vals]).await?;
    Ok(action(
        json!({"type":"ir.actions.act_window","target":"new","name":title,
        "res_model":model,"res_id":rec.ids()[0],"views":[[false,"form"]]}),
    ))
}
fn review_values(
    tx: &Transaction,
    op: &str,
    cid: i64,
    kind: &str,
    d: &Definition,
    version: i32,
) -> Result<RawVals> {
    let (effect, preview) = if kind == "skill" {
        let mut sections = Vec::new();
        for (label, values) in [
            ("Match phrases", &d.phrases),
            ("Required tools", &d.tools),
            ("Required models", &d.read_models),
        ] {
            if !values.is_empty() {
                sections.push(format!("{label} · {}", values.join(", ")));
            }
        }
        sections.push(d.instruction.clone());
        ("Guidance", sections.join("\n\n"))
    } else {
        let effect = if super::target_write(tx, d)? {
            "Write with approval"
        } else {
            "Read"
        };
        (
            effect,
            serde_json::to_string_pretty(d).map_err(|e| Error::invariant(e.to_string()))?,
        )
    };
    Ok(RawVals::new()
        .set_cell("operation", Cell::Str(op.into()))
        .set_cell("company_id", Cell::Id(cid))
        .set_cell("kind", Cell::Str(kind.into()))
        .set_cell("key", Cell::Str(d.key.as_str().into()))
        .set_cell("name", Cell::Str(d.name.as_str().into()))
        .set_cell("version", Cell::Int(version))
        .set_cell("effect", Cell::Str(effect.into()))
        .set_cell("description", Cell::Str(d.description.as_str().into()))
        .set_cell("preview", Cell::Str(preview.into())))
}
fn import_version(value: Value) -> Result<i32> {
    let Value::Json(result) = value else {
        return Err(invalid());
    };
    result["version"]
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(invalid)
}

#[methods(AiCapability, addon = "ai_base")]
impl AiCapability {
    #[method(sealed)]
    #[rpc(effect=write)]
    async fn action_open_configure(
        this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let (_, cid) = admin::operator(tx).await?;
        let rec = capability(tx, this.ensure_one()?.as_records().ids()[0]).await?;
        let default = rec.cell(tx, "default_enabled").await?;
        let mode = string(tx, &rec, "override_mode").await?;
        let vals = RawVals::new()
            .set_cell("capability_id", Cell::Id(rec.ids()[0]))
            .set_cell("company_id", Cell::Id(cid))
            .set_cell("default_enabled", default.clone())
            .set_cell("original_default", default)
            .set_cell("override_mode", Cell::Str(mode.as_str().into()))
            .set_cell("original_mode", Cell::Str(mode.into()));
        saved_dialog(tx, CONFIGURE, "Configure availability", vals).await
    }

    #[method(sealed)]
    #[rpc(effect=read)]
    async fn action_open_import(
        this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        admin::operator(tx).await?;
        let rec = capability(tx, this.ensure_one()?.as_records().ids()[0]).await?;
        let kind = string(tx, &rec, "kind").await?;
        if string(tx, &rec, "source").await? != "upload" {
            return Err(Error::validation(
                "Only uploaded definitions can be revised.",
            ));
        }
        Ok(action(
            json!({"type":"ir.actions.act_window","target":"new","name":"Import revision",
            "res_model":IMPORT,"views":[[false,"form"]],"context":{"default_capability_id":rec.ids()[0],"default_kind":kind}}),
        ))
    }

    #[method(sealed)]
    #[rpc(effect=write)]
    async fn action_open_publish(
        this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let (_, cid) = admin::operator(tx).await?;
        let rec = capability(tx, this.ensure_one()?.as_records().ids()[0]).await?;
        let Cell::Json(raw) = rec.cell(tx, "draft").await? else {
            return Err(Error::validation("Save a draft before publishing."));
        };
        let Cell::Int(version) = rec.cell(tx, "draft_version").await? else {
            return Err(invalid());
        };
        let d: Definition = serde_json::from_value(raw.as_ref().clone())
            .map_err(|e| Error::invariant(e.to_string()))?;
        let kind = string(tx, &rec, "kind").await?;
        let vals = review_values(tx, "publish", cid, &kind, &d, version)?
            .set_cell("capability_id", Cell::Id(rec.ids()[0]))
            .set_cell("default_enabled", rec.cell(tx, "default_enabled").await?);
        saved_dialog(tx, REVIEW, "Publish definition", vals).await
    }

    #[method(sealed)]
    #[rpc(effect=read)]
    async fn action_open_history(
        this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let (_, cid) = admin::operator(tx).await?;
        let rec = capability(tx, this.ensure_one()?.as_records().ids()[0]).await?;
        Ok(action(
            json!({"type":"ir.actions.act_window","target":"current","name":"Configuration history","res_model":"ai.capability.audit","views":[[false,"list"],[false,"form"]],"domain":[["capability_id","=",rec.ids()[0]],["company_id","=",cid]],"context":{"create":false}}),
        ))
    }
}

#[methods(ConfigureWizard, addon = "ai_base")]
impl ConfigureWizard {
    #[method(sealed)]
    #[rpc(effect=write)]
    async fn action_apply(
        this: &RecordSet<ConfigureWizard>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let wizard = this.ensure_one()?.as_records();
        current_company(tx, wizard).await?;
        admin::lock_policy(tx).await?;
        let rec = selected(tx, wizard).await?;
        let mode = string(tx, wizard, "override_mode").await?;
        let Cell::Bool(default) = wizard.cell(tx, "default_enabled").await? else {
            return Err(invalid());
        };
        let current = string(tx, &rec, "override_mode").await?;
        let cur_default = rec.cell(tx, "default_enabled").await?;
        if (cur_default != Cell::Bool(default) || current != mode)
            && (cur_default != wizard.cell(tx, "original_default").await?
                || current != string(tx, wizard, "original_mode").await?)
        {
            return Err(Error::validation(
                "The settings changed. Reopen the dialog to review them.",
            ));
        }
        let kind = string(tx, &rec, "kind").await?;
        let key = string(tx, &rec, "key").await?;
        tx.env()
            .records("ai.capability")?
            .call::<_, bool>(tx, "configure", (kind, key, default, mode))
            .await?;
        Ok(close())
    }
}

fn input(
    kind: &str,
    file: Option<&[u8]>,
    name: Option<&str>,
    pasted: Option<&str>,
) -> Result<String> {
    let content = match (file, pasted.filter(|s| !s.trim().is_empty())) {
        (Some(data), None) => {
            if data.len() > definition::MAX_FILE {
                return Err(Error::validation("The definition must fit within 16 KiB."));
            }
            if let Some(name) = name {
                let ext = if kind == "tool" { ".json" } else { ".md" };
                if !name.to_ascii_lowercase().ends_with(ext) {
                    return Err(Error::validation(format!("Choose a {ext} file.")));
                }
            }
            std::str::from_utf8(data).map_err(|_| Error::validation("Upload a UTF-8 text file."))?
        }
        (None, Some(content)) => content,
        _ => {
            return Err(Error::validation(
                "Upload one file or paste one definition.",
            ));
        }
    };
    if content.len() > definition::MAX_FILE {
        return Err(Error::validation("The definition must fit within 16 KiB."));
    }
    Ok(content.to_owned())
}

#[methods(ImportWizard, addon = "ai_base")]
impl ImportWizard {
    #[method(sealed)]
    #[rpc(effect = write)]
    async fn action_load_example(
        this: &RecordSet<ImportWizard>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        admin::operator(tx).await?;
        let wizard = this.ensure_one()?.as_records();
        checked(tx, wizard).await?;
        if wizard.cell(tx, "capability_id").await? != Cell::Null {
            return Err(Error::validation(
                "Open Import Tool or Import Skill to load a sample.",
            ));
        }
        let kind = string(tx, wizard, "kind").await?;
        let example = admin::example(&kind)?;
        let values = RawVals::new()
            .set_cell("kind", Cell::Str(kind.into()))
            .set_cell("content", Cell::Str(example.into()));
        saved_dialog(tx, IMPORT, "Import definition", values).await
    }

    #[method(sealed)]
    #[rpc(effect=write)]
    async fn action_preview(this: &RecordSet<ImportWizard>, tx: &mut Transaction) -> Result<Value> {
        let (_, cid) = admin::operator(tx).await?;
        let wizard = this.ensure_one()?.as_records();
        checked(tx, wizard).await?;
        let kind = string(tx, wizard, "kind").await?;
        let upload = wizard.cell(tx, "upload").await?;
        let content = wizard.cell(tx, "content").await?;
        let filename = wizard.cell(tx, "filename").await?;
        let content = input(
            &kind,
            if let Cell::Bytes(b) = &upload {
                Some(b.as_bytes())
            } else {
                None
            },
            if let Cell::Str(n) = &filename {
                Some(n.as_ref())
            } else {
                None
            },
            if let Cell::Str(s) = &content {
                Some(s.as_ref())
            } else {
                None
            },
        )?;
        let d = definition::parse(&kind, &content)?;
        let selected_id = wizard.cell(tx, "capability_id").await?;
        if let Cell::Id(id) = selected_id {
            let rec = capability(tx, id).await?;
            if string(tx, &rec, "kind").await? != kind || string(tx, &rec, "key").await? != d.key {
                return Err(Error::validation(
                    "The revision must use the selected definition's key and kind.",
                ));
            }
        }
        let preview = tx
            .env()
            .records("ai.capability")?
            .call::<_, Value>(tx, "preview_import", (kind.clone(), content.clone()))
            .await?;
        let vals = review_values(tx, "draft", cid, &kind, &d, import_version(preview)?)?
            .set_cell("capability_id", selected_id)
            .set_cell("content", Cell::Str(content.into()));
        saved_dialog(tx, REVIEW, "Review import", vals).await
    }
}

#[methods(ReviewWizard, addon = "ai_base")]
impl ReviewWizard {
    #[method(sealed)]
    #[rpc(effect=write)]
    async fn action_confirm(this: &RecordSet<ReviewWizard>, tx: &mut Transaction) -> Result<Value> {
        let wizard = this.ensure_one()?.as_records();
        current_company(tx, wizard).await?;
        let kind = string(tx, wizard, "kind").await?;
        let key = string(tx, wizard, "key").await?;
        let Cell::Int(version) = wizard.cell(tx, "version").await? else {
            return Err(invalid());
        };
        let service = tx.env().records("ai.capability")?;
        let id = match string(tx, wizard, "operation").await?.as_str() {
            "draft" => {
                let content = string(tx, wizard, "content").await?;
                let d = definition::parse(&kind, &content)?;
                if d.key != key {
                    return Err(invalid());
                }
                if let Cell::Id(id) = wizard.cell(tx, "capability_id").await? {
                    let rec = capability(tx, id).await?;
                    if string(tx, &rec, "key").await? != key
                        || string(tx, &rec, "kind").await? != kind
                    {
                        return Err(invalid());
                    }
                }
                let result = service
                    .call::<_, Value>(tx, "save_draft", (kind.clone(), content))
                    .await?;
                if import_version(result)? != version {
                    return Err(Error::validation(
                        "The draft changed. Preview the import again.",
                    ));
                }
                let matching = Domain::condition("kind", Operator::Eq, kind.as_str())?
                    & Domain::condition("key", Operator::Eq, key.as_str())?;
                service.search(tx, &matching).await?.ensure_one()?.ids()[0]
            }
            "publish" => {
                let rec = selected(tx, wizard).await?;
                if string(tx, &rec, "kind").await? != kind || string(tx, &rec, "key").await? != key
                {
                    return Err(invalid());
                }
                let Cell::Bool(enabled) = wizard.cell(tx, "default_enabled").await? else {
                    return Err(invalid());
                };
                service
                    .call::<_, bool>(tx, "publish", (kind, key, i64::from(version), enabled))
                    .await?;
                rec.ids()[0]
            }
            _ => return Err(invalid()),
        };
        Ok(action(
            json!({"type":"ir.actions.act_window","target":"current","name":"Assistant capability","res_model":"ai.capability","res_id":id,"views":[[false,"form"]]}),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_and_paste_share_content_bounds_and_ambiguous_inputs_are_rejected() {
        assert_eq!(
            input("skill", Some(b"# Setup"), Some("SKILL.md"), None).unwrap(),
            "# Setup"
        );
        assert_eq!(input("tool", None, None, Some("{}")).unwrap(), "{}");
        assert!(input("tool", Some(b"{}"), Some("data.txt"), None).is_err());
        assert!(input("tool", Some(b"{}"), Some("data.json"), Some("{}")).is_err());
        assert!(input("skill", Some(&[255]), None, None).is_err());
        assert!(
            input(
                "skill",
                None,
                None,
                Some(&"a".repeat(definition::MAX_FILE + 1))
            )
            .is_err()
        );
    }
}
