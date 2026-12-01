// SPDX-License-Identifier: MIT OR Apache-2.0
//! Searchable Assistant metadata. The final registry hook runs in the lifecycle transaction
//! after all installed addons have contributed their actions and skills.
use super::{definition::Definition, models::AiCapability, *};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct CatalogRecord {
    kind: String,
    key: String,
    name: String,
    description: String,
    target: Option<String>,
    target_model: Option<String>,
    effect: String,
    source: &'static str,
    state: &'static str,
    read_models: Option<String>,
    required_tools: Option<String>,
    phrases: Option<String>,
    instructions: Option<String>,
}

fn names(items: &[String]) -> Option<String> {
    (!items.is_empty()).then(|| items.join(", "))
}

fn title(key: &str) -> String {
    let words = key.rsplit('.').next().unwrap_or(key).replace('_', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => words,
    }
}

impl CatalogRecord {
    fn uploaded(tx: &Transaction, kind: &str, definition: &Definition, published: bool) -> Self {
        let skill = kind == "skill";
        let effect = if skill {
            "guidance"
        } else {
            match target_write(tx, definition) {
                Ok(true) => "write",
                Ok(false) => "read",
                Err(_) => "unavailable",
            }
        };
        Self {
            kind: kind.to_owned(),
            key: definition.key.clone(),
            name: definition.name.clone(),
            description: definition.description.clone(),
            target: (!definition.target.is_empty()).then(|| definition.target.clone()),
            target_model: native_model(definition).map(str::to_owned),
            effect: effect.to_owned(),
            source: "upload",
            state: if !published {
                "draft"
            } else if effect == "unavailable" {
                "unavailable"
            } else {
                "active"
            },
            read_models: names(&definition.read_models),
            required_tools: names(&definition.tools),
            phrases: names(&definition.phrases),
            instructions: (!definition.instruction.is_empty())
                .then(|| definition.instruction.clone()),
        }
    }

    fn builtin(kind: &str, raw: Json) -> Result<Self> {
        // The Settings RPC and the native window share one enumeration of installed metadata.
        #[derive(Deserialize)]
        struct Entry {
            key: String,
            description: String,
            effect: String,
            target: String,
            #[serde(default)]
            read_models: Vec<String>,
            #[serde(default)]
            tools: Vec<String>,
            #[serde(default)]
            phrases: Vec<String>,
        }
        let entry: Entry = serde_json::from_value(raw).map_err(shape)?;
        let skill = kind == "skill";
        let target = (!entry.target.is_empty()).then_some(entry.target);
        let target_model = target
            .as_deref()
            .and_then(|t| t.rsplit_once('.'))
            .map(|(m, _)| m.to_owned());
        let description = if skill {
            entry
                .description
                .split_once(". ")
                .map_or(entry.description.as_str(), |(intro, _)| intro)
                .trim()
                .to_owned()
        } else {
            entry.description.clone()
        };
        Ok(Self {
            kind: kind.to_owned(),
            name: title(&entry.key),
            key: entry.key,
            source: "builtin",
            state: "active",
            target,
            target_model,
            description,
            effect: entry.effect,
            read_models: names(&entry.read_models),
            required_tools: names(&entry.tools),
            phrases: names(&entry.phrases),
            instructions: skill.then_some(entry.description),
        })
    }
}

// MERGE preserves record IDs, policies and pending imports. An unchanged registry causes no
// row updates or sequence allocations. Removing an addon hides its rows and retains their audit.
async fn merge(tx: &mut Transaction, records: &[CatalogRecord], complete: bool) -> Result<u64> {
    let payload = serde_json::to_value(records).map_err(shape)?;
    tx.execute(
        "MERGE INTO ai_capability AS c
         USING jsonb_to_recordset($1) AS r(kind text,key text,name text,description text,target text,target_model text,
             effect text,source text,state text,read_models text,required_tools text,phrases text,instructions text)
            ON c.kind=r.kind AND c.key=r.key
         WHEN MATCHED AND (c.name,c.description,c.target,c.target_model,c.effect,c.source,c.state,c.read_models,c.required_tools,c.phrases,c.instructions,c.catalog_visible)
             IS DISTINCT FROM (r.name,r.description,r.target,r.target_model,r.effect,r.source,r.state,r.read_models,r.required_tools,r.phrases,r.instructions,true)
           THEN UPDATE SET name=r.name,description=r.description,target=r.target,target_model=r.target_model,effect=r.effect,
             source=r.source,state=r.state,read_models=r.read_models,required_tools=r.required_tools,phrases=r.phrases,instructions=r.instructions,catalog_visible=true
         WHEN NOT MATCHED BY TARGET THEN INSERT (kind,key,name,description,target,target_model,effect,source,state,read_models,required_tools,phrases,instructions,catalog_visible,version,draft_version,default_enabled)
           VALUES (r.kind,r.key,r.name,r.description,r.target,r.target_model,r.effect,r.source,r.state,r.read_models,r.required_tools,r.phrases,r.instructions,true,1,0,true)
         WHEN NOT MATCHED BY SOURCE AND $2::boolean AND (c.state,c.catalog_visible) IS DISTINCT FROM ('unavailable',false)
           THEN UPDATE SET source='builtin',state='unavailable',catalog_visible=false",
        &[&payload,&complete],
    ).await
}

pub(super) async fn refresh_upload(tx: &mut Transaction, id: i64) -> Result<()> {
    let rows = tx.query("SELECT kind, definition IS NOT NULL, COALESCE(definition,draft) FROM ai_capability WHERE id=$1", &[&id]).await?;
    let row = rows
        .first()
        .ok_or_else(|| Error::invariant("Missing Assistant configuration record."))?;
    let definition: Definition =
        serde_json::from_value(row.try_get(2).map_err(shape)?).map_err(shape)?;
    let metadata = CatalogRecord::uploaded(
        tx,
        row.try_get(0).map_err(shape)?,
        &definition,
        row.try_get(1).map_err(shape)?,
    );
    merge(tx, &[metadata], false).await?;
    // A new draft can change version and content even when the published display is identical.
    tx.invalidate_model("ai.capability", None).await
}

#[methods(AiCapability, addon = "ai_base")]
impl AiCapability {
    #[method(override)]
    async fn _register_hook(
        this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
        sup: Super,
    ) -> Result<()> {
        sup.call(tx, this.as_records(), ()).await?;
        // A public ORM method call must not be able to run module installation bookkeeping.
        tx.require_system_full("Assistant capability catalog synchronization")?;
        let mut records = Vec::new();
        for kind in ["tool", "skill"] {
            for entry in builtin_catalog(tx, kind)?.into_values() {
                records.push(CatalogRecord::builtin(kind, entry)?);
            }
        }
        let native: BTreeSet<_> = records
            .iter()
            .map(|r| (r.kind.clone(), r.key.clone()))
            .collect();
        let rows = tx
            .query(
                "SELECT kind,key,definition IS NOT NULL,COALESCE(definition,draft)
            FROM ai_capability WHERE definition IS NOT NULL OR draft IS NOT NULL",
                &[],
            )
            .await?;
        for row in rows {
            let kind: String = row.try_get(0).map_err(shape)?;
            let key: String = row.try_get(1).map_err(shape)?;
            if native.contains(&(kind.clone(), key)) {
                continue;
            }
            let definition: Definition =
                serde_json::from_value(row.try_get(3).map_err(shape)?).map_err(shape)?;
            records.push(CatalogRecord::uploaded(
                tx,
                &kind,
                &definition,
                row.try_get(2).map_err(shape)?,
            ));
        }
        let updated = merge(tx, &records, true).await?;
        // Historical publications kept their last draft number after the draft was consumed.
        let reset = tx
            .execute(
                "UPDATE ai_capability SET draft_version=0 WHERE draft IS NULL AND draft_version<>0",
                &[],
            )
            .await?;
        if updated > 0 || reset > 0 {
            tx.invalidate_model("ai.capability", None).await?;
        }
        Ok(())
    }

    #[compute(depends = ["default_enabled","state"], depends_context = ["uid","company","allowed_company_ids"])]
    async fn _compute_company_policy(
        this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
        out: &mut Assign<'_, AiCapability>,
    ) -> Result<()> {
        let ids = this.as_records().ids();
        let cid = this.env().company_id()?;
        let rows = tx.query("SELECT c.id, COALESCE(c.state='active',false) AND COALESCE(o.enabled,c.default_enabled), o.enabled
              FROM ai_capability c LEFT JOIN ai_capability_company o ON o.capability_id=c.id AND o.company_id=$2
             WHERE c.id=ANY($1::bigint[])", &[&ids,&cid]).await?;
        let mut policies = BTreeMap::new();
        for row in rows {
            policies.insert(
                row.try_get::<_, i64>(0).map_err(shape)?,
                (
                    row.try_get::<_, bool>(1).map_err(shape)?,
                    row.try_get::<_, Option<bool>>(2).map_err(shape)?,
                ),
            );
        }
        for (index, id) in this.rec_ids().iter().enumerate() {
            let (enabled, override_value) = id
                .as_real()
                .and_then(|id| policies.get(&id.get()))
                .copied()
                .unwrap_or((false, None));
            let mode = match override_value {
                None => "inherit",
                Some(true) => "enabled",
                Some(false) => "disabled",
            };
            out.set(index, AiCapability::ENABLED, enabled)?;
            out.set(index, AiCapability::OVERRIDE_MODE, Some(Arc::from(mode)))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_detail_metadata_keeps_technical_identity_and_skill_instructions() -> Result<()> {
        let tool = CatalogRecord::builtin(
            "tool",
            json!({
                "key":"account.move.revenue_by_product_category", "target":"account.move.revenue_by_product_category",
                "description":"Group posted invoices.", "effect":"read"
            }),
        )?;
        assert_eq!(tool.name, "Revenue by product category");
        assert_eq!(tool.target_model.as_deref(), Some("account.move"));
        assert!(tool.instructions.is_none());
        let skill = CatalogRecord::builtin(
            "skill",
            json!({
                "key":"ai_base.knowledge_graph","target":"","effect":"guidance","description":"Use the registry. Respect the actor.",
                "read_models":["res.partner"],"tools":["describe_model","read_relation"],"phrases":["field","relation"]
            }),
        )?;
        assert_eq!(skill.source, "builtin");
        assert_eq!(skill.name, "Knowledge graph");
        assert_eq!(skill.phrases.as_deref(), Some("field, relation"));
        assert_eq!(
            skill.required_tools.as_deref(),
            Some("describe_model, read_relation")
        );
        assert_eq!(
            skill.instructions.as_deref(),
            Some("Use the registry. Respect the actor.")
        );
        assert!(skill.target.is_none());
        Ok(())
    }
}
