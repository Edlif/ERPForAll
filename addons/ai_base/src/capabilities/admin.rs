// SPDX-License-Identifier: MIT OR Apache-2.0
use super::{definition::parse, models::AiCapability, *};

pub(super) async fn operator(tx: &mut Transaction) -> Result<(i64, i64)> {
    let cid = company(tx)?;
    let env = tx.env();
    if !tx.has_group(&env, "base.group_system").await? {
        return Err(Error::access("Settings administrator access is required."));
    }
    Ok((env.user_id().get(), cid))
}
fn settings_actions() -> Result<Vec<erp_sdk::client_actions::ClientActionDecl>> {
    use erp_sdk::client_actions::ClientActionDecl;
    Ok(vec![
        ClientActionDecl::new("ai_base.tools", "Assistant tools", open_settings)?,
        ClientActionDecl::new("ai_base.skills", "Assistant skills", open_settings)?,
    ])
}
erp_sdk::client_action_declarations!(settings_actions);

fn open_settings<'a>(
    _env: &'a Env,
    tx: &'a mut Transaction,
    params: &'a serde_json::Map<String, Json>,
) -> erp_sdk::BoxFuture<'a, Result<serde_json::Map<String, Json>>> {
    Box::pin(async move {
        operator(tx).await?;
        if !params.is_empty() {
            return Err(Error::validation(
                "Assistant settings take no action parameters.",
            ));
        }
        Ok(serde_json::Map::new())
    })
}

pub(super) fn example(kind: &str) -> Result<&'static str> {
    match kind {
        "tool" => Ok(include_str!("../../examples/product-schema.json")),
        "skill" => Ok(include_str!(
            "../../examples/erpforall-knowledge-graph/SKILL.md"
        )),
        _ => Err(Error::validation("Choose a tool or skill.")),
    }
}

fn value(j: Json) -> Value {
    Value::Json(Arc::new(j))
}
pub(super) async fn lock_policy(tx: &mut Transaction) -> Result<()> {
    tx.query(
        "SELECT pg_advisory_xact_lock(hashtext('ai_base.capability.policy')::bigint)",
        &[],
    )
    .await?;
    Ok(())
}

fn validate_mode(mode: &str) -> Result<()> {
    if matches!(mode, "inherit" | "enabled" | "disabled") {
        Ok(())
    } else {
        Err(Error::validation("Choose inherit, enabled or disabled."))
    }
}
async fn validate(tx: &mut Transaction, kind: &str, def: &Definition) -> Result<&'static str> {
    if builtin_catalog(tx, kind)?.contains_key(&def.key) {
        return Err(Error::validation(
            "This key belongs to an installed capability.",
        ));
    }
    // A temporarily uninstalled addon may return. Keep its capability identity, company
    // overrides and audit tied to the native declaration across uninstall and reinstall.
    if !tx.query("SELECT id FROM ai_capability WHERE kind=$1 AND key=$2 AND definition IS NULL AND draft IS NULL",
        &[&kind,&def.key]).await?.is_empty() {
        return Err(Error::validation("This key is reserved by a native capability. Choose a different key."));
    }
    if kind == "tool" {
        return Ok(if target_write(tx, def)? {
            "write"
        } else {
            "read"
        });
    }
    for m in &def.read_models {
        tx.env()
            .records(m)
            .map_err(|_| Error::validation("A required skill model is not installed."))?;
    }
    for k in &def.tools {
        if builtin_tools().contains(&k.as_str()) {
            continue;
        }
        let published = tx.query(
            "SELECT id FROM ai_capability WHERE kind='tool' AND key=$1 AND definition IS NOT NULL",
            &[k],
        ).await?;
        if published.is_empty() {
            return Err(Error::validation(format!(
                "The skill requires an unknown or unpublished tool: {k}."
            )));
        }
    }
    Ok("guidance")
}
fn details(d: &Definition, effect: &str, version: i32) -> Json {
    json!({"key":d.key,"name":d.name,"description":d.description,"target":d.target,"effect":effect,"version":version,"model":d.model,"read_models":d.read_models,"tools":d.tools,"phrases":d.phrases})
}
struct Stored {
    id: i64,
    default_enabled: bool,
    version: i32,
    draft_version: i32,
    definition: Option<Json>,
    draft: Option<Json>,
}
async fn stored(tx: &mut Transaction, kind: &str, key: &str, lock: bool) -> Result<Option<Stored>> {
    let suffix = if lock { " FOR UPDATE" } else { "" };
    let sql = format!(
        "SELECT id, default_enabled, version, draft_version, definition, draft
                         FROM ai_capability WHERE kind=$1 AND key=$2{suffix}"
    );
    tx.query(&sql, &[&kind, &key])
        .await?
        .into_iter()
        .next()
        .map(|r| {
            Ok(Stored {
                id: r.try_get(0).map_err(shape)?,
                default_enabled: r.try_get(1).map_err(shape)?,
                version: r.try_get(2).map_err(shape)?,
                draft_version: r.try_get(3).map_err(shape)?,
                definition: r.try_get(4).map_err(shape)?,
                draft: r.try_get(5).map_err(shape)?,
            })
        })
        .transpose()
}
fn activates(old_default: bool, old_mode: &str, default: bool, mode: &str) -> bool {
    let enabled = |global, setting| match setting {
        "enabled" => true,
        "disabled" => false,
        _ => global,
    };
    (!old_default && default) || (!enabled(old_default, old_mode) && enabled(default, mode))
}

async fn overrides(tx: &mut Transaction, id: i64, cid: i64) -> Result<&'static str> {
    let row = tx
        .query(
            "SELECT enabled FROM ai_capability_company WHERE capability_id=$1 AND company_id=$2",
            &[&id, &cid],
        )
        .await?
        .into_iter()
        .next();
    Ok(
        match row
            .map(|r| r.try_get::<_, bool>(0))
            .transpose()
            .map_err(shape)?
        {
            Some(true) => "enabled",
            Some(false) => "disabled",
            None => "inherit",
        },
    )
}
struct Event<'a> {
    action: &'a str,
    version: i32,
    default_enabled: bool,
    mode: &'a str,
}
async fn record(tx: &mut Transaction, id: i64, actor: (i64, i64), event: Event<'_>) -> Result<()> {
    tx.execute("INSERT INTO ai_capability_audit(capability_id,company_id,actor_id,action,version,default_enabled,override_mode,occurred_at) VALUES ($1,$2,$3,$4,$5,$6,$7,clock_timestamp() AT TIME ZONE 'UTC')",
        &[&id,&actor.1,&actor.0,&event.action,&event.version,&event.default_enabled,&event.mode]).await?;
    Ok(())
}
fn next_version(row: Option<&Stored>, definition: &Json) -> Result<i32> {
    let Some(row) = row else {
        return Ok(1);
    };
    if row.draft.as_ref() == Some(definition) {
        return Ok(row.draft_version);
    }
    if row.draft.is_none() && row.definition.as_ref() == Some(definition) {
        return Ok(row.version);
    }
    row.draft_version
        .max(row.version)
        .checked_add(1)
        .ok_or_else(|| Error::validation("Capability version exhausted."))
}

#[methods(AiCapability, addon = "ai_base")]
impl AiCapability {
    #[method(sealed)]
    #[rpc(effect = read, model)]
    async fn catalog(
        _this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
        kind: String,
    ) -> Result<Value> {
        let (_, cid) = operator(tx).await?;
        let mut entries = builtin_catalog(tx, &kind)?;
        let example = example(&kind)?;
        let rows = tx.query(
            "SELECT c.key,c.version,c.draft_version,c.definition,c.draft,c.default_enabled,o.enabled
               FROM ai_capability c LEFT JOIN ai_capability_company o ON o.capability_id=c.id AND o.company_id=$1
              WHERE c.kind=$2 ORDER BY c.key",
            &[&cid,&kind],
        ).await?;
        for r in rows {
            let key: String = r.try_get(0).map_err(shape)?;
            let version: i32 = r.try_get(1).map_err(shape)?;
            let draft_version: i32 = r.try_get(2).map_err(shape)?;
            let published: Option<Json> = r.try_get(3).map_err(shape)?;
            let draft: Option<Json> = r.try_get(4).map_err(shape)?;
            let default_enabled: bool = r.try_get(5).map_err(shape)?;
            let explicit: Option<bool> = r.try_get(6).map_err(shape)?;
            let native = entries.contains_key(&key);
            let published_or_native = published.is_some() || native;
            let has_draft = draft.is_some();
            let item = if let Some(raw) = published.or(draft) {
                let d: Definition = serde_json::from_value(raw).map_err(shape)?;
                let effect = if kind == "skill" {
                    "guidance"
                } else {
                    match target_write(tx, &d) {
                        Ok(true) => "write",
                        Ok(false) => "read",
                        Err(_) => "unavailable",
                    }
                };
                let mut item = details(&d, effect, version);
                item["source"] = json!("upload");
                entries.entry(key.clone()).or_insert(item)
            } else if let Some(item) = entries.get_mut(&key) {
                item
            } else {
                continue;
            };
            item["version"] = json!(version);
            item["draft_version"] = json!(if has_draft { draft_version } else { 0 });
            item["state"] = json!(if published_or_native {
                "active"
            } else {
                "draft"
            });
            item["enabled"] = json!(published_or_native && explicit.unwrap_or(default_enabled));
            item["default_enabled"] = json!(default_enabled);
            item["override_mode"] = json!(match explicit {
                Some(true) => "enabled",
                Some(false) => "disabled",
                None => "inherit",
            });
        }
        Ok(value(
            json!({"company_id":cid,"example":example,"items":entries.into_values().collect::<Vec<_>>()}),
        ))
    }

    #[method(sealed)]
    #[rpc(effect = read, model)]
    async fn preview_import(
        _this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
        kind: String,
        content: String,
    ) -> Result<Value> {
        operator(tx).await?;
        let d = parse(&kind, &content)?;
        let effect = validate(tx, &kind, &d).await?;
        let row = stored(tx, &kind, &d.key, false).await?;
        let version = next_version(row.as_ref(), &json!(d))?;
        Ok(value(details(&d, effect, version)))
    }

    #[method(sealed)]
    #[rpc(effect = write, model)]
    async fn save_draft(
        _this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
        kind: String,
        content: String,
    ) -> Result<Value> {
        let actor = operator(tx).await?;
        let d = parse(&kind, &content)?;
        let effect = validate(tx, &kind, &d).await?;
        // Serialize admission and revision allocation. Concurrent requests cannot bypass the upload cap.
        tx.query(
            "SELECT pg_advisory_xact_lock(hashtext('ai_base.capability.import')::bigint)",
            &[],
        )
        .await?;
        let old = stored(tx, &kind, &d.key, true).await?;
        let definition = json!(d);
        let version = next_version(old.as_ref(), &definition)?;
        if let Some(row) = &old
            && (row.draft.as_ref() == Some(&definition)
                || row.draft.is_none() && row.definition.as_ref() == Some(&definition))
        {
            return Ok(value(details(&d, effect, version)));
        }
        if old.is_none() {
            let rows = tx.query(
                "SELECT count(*) FROM ai_capability WHERE definition IS NOT NULL OR draft IS NOT NULL",
                &[],
            ).await?;
            let n: i64 = rows
                .first()
                .ok_or_else(|| Error::invariant("Missing catalog count."))?
                .try_get(0)
                .map_err(shape)?;
            if n >= MAX_ENTRIES as i64 {
                return Err(Error::validation("Assistant upload catalog is full."));
            }
        }
        let rows = tx.query(
            "INSERT INTO ai_capability(kind,key,version,default_enabled,draft_version,draft)
             VALUES($1,$2,0,false,$3,$4) ON CONFLICT(kind,key) DO UPDATE
                SET draft_version=EXCLUDED.draft_version,draft=EXCLUDED.draft RETURNING id,default_enabled",
            &[&kind,&d.key,&version,&definition],
        ).await?;
        let row = rows
            .first()
            .ok_or_else(|| Error::invariant("Missing saved draft."))?;
        let id = row.try_get(0).map_err(shape)?;
        let default_enabled = row.try_get(1).map_err(shape)?;
        catalog_records::refresh_upload(tx, id).await?;
        let mode = overrides(tx, id, actor.1).await?;
        record(
            tx,
            id,
            actor,
            Event {
                action: "draft",
                version,
                default_enabled,
                mode,
            },
        )
        .await?;
        Ok(value(details(&d, effect, version)))
    }

    #[method(sealed)]
    #[rpc(effect = write, model)]
    async fn publish(
        _this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
        kind: String,
        key: String,
        version: i64,
        default_enabled: bool,
    ) -> Result<bool> {
        let actor = operator(tx).await?;
        let version =
            i32::try_from(version).map_err(|_| Error::validation("Invalid draft version."))?;
        lock_policy(tx).await?;
        let row = stored(tx, &kind, &key, true)
            .await?
            .ok_or_else(|| Error::validation("Choose an imported draft."))?;
        if row.draft.is_none()
            && row.version == version
            && row.default_enabled == default_enabled
            && row.definition.is_some()
        {
            return Ok(true);
        }
        let raw = row
            .draft
            .ok_or_else(|| Error::validation("Save a draft before publishing."))?;
        if row.draft_version != version {
            return Err(Error::validation("The draft changed. Preview it again."));
        }
        let d: Definition = serde_json::from_value(raw).map_err(shape)?;
        let effect = validate(tx, &kind, &d).await?;
        let mode = overrides(tx, row.id, actor.1).await?;
        // Overrides already enabled for another company can take effect on republish.
        if effect == "write" {
            require_approval(tx, &d.target).await?;
        }
        tx.execute("UPDATE ai_capability SET version=draft_version,definition=draft,draft=NULL,draft_version=0,default_enabled=$2 WHERE id=$1",&[&row.id,&default_enabled]).await?;
        catalog_records::refresh_upload(tx, row.id).await?;
        record(
            tx,
            row.id,
            actor,
            Event {
                action: "publish",
                version,
                default_enabled,
                mode,
            },
        )
        .await?;
        Ok(true)
    }

    #[method(sealed)]
    #[rpc(effect = write, model)]
    async fn configure(
        _this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
        kind: String,
        key: String,
        default_enabled: bool,
        override_mode: String,
    ) -> Result<bool> {
        let actor = operator(tx).await?;
        validate_mode(&override_mode)?;
        lock_policy(tx).await?;
        let native = builtin_catalog(tx, &kind)?.contains_key(&key);
        if native {
            tx.execute("INSERT INTO ai_capability(kind,key,version,default_enabled,draft_version) VALUES($1,$2,1,true,0) ON CONFLICT(kind,key) DO NOTHING",&[&kind,&key]).await?;
        }
        let row = stored(tx, &kind, &key, true)
            .await?
            .ok_or_else(|| Error::validation("Choose an installed or published capability."))?;
        if !native && row.definition.is_none() {
            return Err(Error::validation("Publish this draft first."));
        }
        let prior = overrides(tx, row.id, actor.1).await?;
        if row.default_enabled == default_enabled && prior == override_mode {
            return Ok(true);
        }
        if activates(row.default_enabled, prior, default_enabled, &override_mode)
            && let Some(raw) = row.definition
        {
            let d: Definition = serde_json::from_value(raw).map_err(shape)?;
            if validate(tx, &kind, &d).await? == "write" {
                require_approval(tx, &d.target).await?;
            }
        }
        tx.execute(
            "UPDATE ai_capability SET default_enabled=$2 WHERE id=$1",
            &[&row.id, &default_enabled],
        )
        .await?;
        if override_mode == "inherit" {
            tx.execute(
                "DELETE FROM ai_capability_company WHERE capability_id=$1 AND company_id=$2",
                &[&row.id, &actor.1],
            )
            .await?;
        } else {
            tx.execute("INSERT INTO ai_capability_company(capability_id,company_id,enabled) VALUES($1,$2,$3) ON CONFLICT(capability_id,company_id) DO UPDATE SET enabled=EXCLUDED.enabled",&[&row.id,&actor.1,&(override_mode=="enabled")]).await?;
        }
        tx.invalidate_model("ai.capability.company", None).await?;
        tx.invalidate_model(
            "ai.capability",
            Some(&["default_enabled", "enabled", "override_mode"]),
        )
        .await?;
        record(
            tx,
            row.id,
            actor,
            Event {
                action: "configure",
                version: row.version,
                default_enabled,
                mode: &override_mode,
            },
        )
        .await?;
        Ok(true)
    }

    #[method(sealed)]
    #[rpc(effect = read, model)]
    async fn history(
        _this: &RecordSet<AiCapability>,
        tx: &mut Transaction,
        kind: String,
        key: String,
    ) -> Result<Value> {
        let (_, cid) = operator(tx).await?;
        let rows = tx.query(
            r#"SELECT jsonb_build_object(
                   'version',a.version,'action',a.action,'actor_id',a.actor_id,'company_id',a.company_id,
                   'at',to_char(a.occurred_at,'YYYY-MM-DD"T"HH24:MI:SS"Z"'),
                   'default_enabled',a.default_enabled,'override_mode',a.override_mode)
                 FROM ai_capability_audit a JOIN ai_capability c ON c.id=a.capability_id
                WHERE c.kind=$1 AND c.key=$2 AND a.company_id=$3 ORDER BY a.id DESC LIMIT 100"#,
            &[&kind,&key,&cid],
        ).await?;
        let events = rows
            .into_iter()
            .map(|r| r.try_get::<_, Json>(0).map_err(shape))
            .collect::<Result<Vec<_>>>()?;
        Ok(value(json!({"events":events})))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deactivation_remains_available_when_the_old_policy_has_disappeared() {
        assert!(!activates(true, "inherit", true, "disabled"));
        assert!(!activates(false, "enabled", false, "inherit"));
        assert!(activates(true, "disabled", true, "inherit"));
        assert!(activates(false, "inherit", false, "enabled"));
        assert!(activates(false, "disabled", true, "disabled"));
    }

    #[test]
    fn revision_allocation_is_idempotent_and_checked() -> Result<()> {
        let published = json!({"key":"version_a"});
        let draft = json!({"key":"version_b"});
        let mut state = Stored {
            id: 1,
            default_enabled: true,
            version: 1,
            draft_version: 2,
            definition: Some(published.clone()),
            draft: Some(draft.clone()),
        };
        assert_eq!(next_version(None, &published)?, 1);
        assert_eq!(next_version(Some(&state), &draft)?, 2);
        assert_eq!(next_version(Some(&state), &published)?, 3);
        state.draft = None;
        assert_eq!(next_version(Some(&state), &published)?, 1);
        state.draft_version = i32::MAX;
        assert!(next_version(Some(&state), &draft).is_err());
        Ok(())
    }
}
