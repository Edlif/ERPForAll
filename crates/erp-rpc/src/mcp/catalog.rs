// SPDX-License-Identifier: MIT OR Apache-2.0
use super::{OPERATIONS, Request, denied, invalid};
use crate::{IdempotencyKey, Route, RpcService};
use erp_fields::{Error, FieldType, Result, Value as Cell, ValueMap};
use erp_orm::{
    Operation, Orm, PrincipalKind, Transaction,
    rpc::{Effect, Exposure, MCP_MODELS, McpModel},
};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) fn available(orm: &Orm, route: &Route) -> bool {
    let Some(d) = McpModel::for_registry(orm.registry(), route.model()) else {
        return false;
    };
    let Some(model) = orm.registry().model_id(d.model) else {
        return false;
    };
    let Some(Exposure::Exposed(exposed)) = orm.exposure().get(model, route.method()) else {
        return false;
    };
    let method = route.method();
    let trusted = |addon: &str| matches!(addon, "base" | "web") || addon == d.addon;
    let Some(op) = OPERATIONS.iter().find(|op| op.method == method) else {
        return false;
    };
    if method == "name_search"
        || exposed.effect() != op.effect()
        || !trusted(exposed.effect_from().addon())
        || exposed.effect() != Effect::Read && !d.methods.contains(&method)
    {
        return false;
    }
    orm.dispatch().targets(model, method).iter().all(|target| {
        let erp_orm::dispatch::MethodDispatchTarget::Native(imp) = target else {
            return false;
        };
        (imp.model == "base" && matches!(imp.addon, "base" | "web"))
            || (imp.model == d.model && imp.addon == d.addon)
    })
}

fn ordinary(orm: &Orm, tx: &Transaction) -> Result<()> {
    let env = tx.env();
    if !Arc::ptr_eq(orm.registry(), tx.registry())
        || env.su()
        || !matches!(
            env.principal().actor(),
            Some(erp_orm::Actor::ApiKey {
                kind: erp_orm::KeyKind::Agent,
                ..
            })
        )
        || env.principal().kind() != PrincipalKind::Agent
        || env.principal().scope().is_none()
        || !matches!(env.principal().elevation(), erp_orm::Elevation::None)
        || env.company()?.is_none()
    {
        return Err(denied());
    }
    Ok(())
}

fn operation(method: &str) -> Operation {
    match method {
        "create" | "copy" => Operation::Create,
        "write" | "onchange" => Operation::Write,
        "unlink" => Operation::Unlink,
        _ => Operation::Read,
    }
}

/// Project readable field metadata for an authenticated tool catalog. Callers independently
/// restrict which models and relation targets their own credential is permitted to discover.
///
/// # Errors
/// Propagates the ORM's authorization and metadata failures.
pub async fn readable_field_descriptions(
    records: &erp_orm::Records,
    tx: &mut Transaction,
    fields: Option<&[&str]>,
    attributes: &[&str],
    assistant_types: bool,
) -> Result<BTreeMap<String, BTreeMap<String, Cell>>> {
    let mut descriptions = records.fields_get(tx, fields, Some(attributes)).await?;
    descriptions.retain(|name, _| {
        records.spec().field(name).is_some_and(|spec| {
            !spec.secret
                && !spec.encrypted
                && (spec.store || !spec.compute_sudo())
                && (matches!(
                    spec.ty,
                    FieldType::Id
                        | FieldType::Char { .. }
                        | FieldType::Text
                        | FieldType::Integer
                        | FieldType::BigInt
                        | FieldType::Boolean
                        | FieldType::Selection { .. }
                        | FieldType::Float { .. }
                        | FieldType::Monetary { .. }
                        | FieldType::Date
                        | FieldType::Datetime
                        | FieldType::Many2one { .. }
                ) || assistant_types
                    && (spec.ty.is_x2many()
                        || matches!(spec.ty, FieldType::Uuid | FieldType::TimestampTz)))
        })
    });
    Ok(descriptions)
}

async fn descriptions(
    service: &RpcService,
    orm: &Orm,
    tx: &mut Transaction,
    d: &McpModel,
    attributes: &[&str],
    selected: Option<&BTreeSet<String>>,
) -> Result<BTreeMap<String, BTreeMap<String, Cell>>> {
    let records = tx.env().records(d.model)?;
    let fields: Vec<_> = d
        .fields
        .iter()
        .copied()
        .filter(|f| selected.is_none_or(|s| s.contains(*f)))
        .collect();
    let fields =
        readable_field_descriptions(&records, tx, Some(&fields), attributes, false).await?;
    let mut result = BTreeMap::new();
    let mut relation_visibility = BTreeMap::new();
    for (name, mut desc) in fields {
        let Some(spec) = records.spec().field(&name) else {
            continue;
        };
        if let Some(target) = spec.ty.comodel() {
            let visible = if let Some(&visible) = relation_visibility.get(target) {
                visible
            } else {
                let visible = service
                    .mcp_any_method(
                        orm,
                        tx,
                        target,
                        Some(&["search", "read", "search_read", "formatted_read_group"]),
                    )
                    .await?;
                relation_visibility.insert(target, visible);
                visible
            };
            if !visible {
                continue;
            }
        }
        if !d.writable.contains(&name.as_str()) {
            desc.insert("readonly".into(), Cell::Bool(true));
        }
        result.insert(name, desc);
    }
    Ok(result)
}

impl RpcService {
    async fn mcp_visible(
        &self,
        orm: &Orm,
        tx: &mut Transaction,
        route: &Route,
        ids: &[i64],
        key: Option<&IdempotencyKey>,
    ) -> Result<bool> {
        ordinary(orm, tx)?;
        if !available(orm, route) {
            return Ok(false);
        }
        let env = tx.env();
        let principal = env.principal();
        if self.attempt_gate.is_none() && principal.kind() == PrincipalKind::Agent
            || principal.scope().is_some_and(|s| {
                !s.models().allows(route.model()) || !s.methods().allows(route.method())
            })
        {
            return Ok(false);
        }
        let model = env.records(route.model())?;
        let Some(Exposure::Exposed(e)) = orm.exposure().get(model.model_id(), route.method())
        else {
            return Ok(false);
        };
        match self.gates_check(route, principal, e.effect(), key) {
            Ok(()) => {}
            Err(err) if matches!(err.status(), 401 | 403 | 404) => return Ok(false),
            Err(err) => {
                return Err(Error::internal(format!(
                    "MCP gate failed with status {}.",
                    err.status()
                )));
            }
        }
        if let Some(gate) = &self.attempt_gate
            && !gate
                .assistant_visible(tx, route.model(), route.method(), e.effect())
                .await?
        {
            return Ok(false);
        }
        // Read access covers both the model and every selected record before a mutation
        // or replay. Empty recordsets perform the model-level check.
        let records = model.browse(ids.iter().copied())?;
        if !records.has_access(tx, Operation::Read).await? {
            return Ok(false);
        }
        match operation(route.method()) {
            Operation::Read => Ok(true),
            Operation::Create => model.has_access(tx, Operation::Create).await,
            op => records.has_access(tx, op).await,
        }
    }

    async fn mcp_methods(
        &self,
        orm: &Orm,
        tx: &mut Transaction,
        model: &str,
    ) -> Result<Vec<&'static str>> {
        let mut result = Vec::new();
        for op in OPERATIONS {
            let route = Route::parse_json2(&format!("/json/2/{model}/{}", op.method))
                .map_err(|_| invalid())?;
            if self.mcp_visible(orm, tx, &route, &[], None).await? {
                result.push(op.method);
            }
        }
        Ok(result)
    }

    async fn mcp_any_method(
        &self,
        orm: &Orm,
        tx: &mut Transaction,
        name: &str,
        methods: Option<&'static [&'static str]>,
    ) -> Result<bool> {
        for op in OPERATIONS {
            let method = op.method;
            if methods.is_some_and(|allowed| !allowed.contains(&method)) {
                continue;
            }
            let route =
                Route::parse_json2(&format!("/json/2/{name}/{method}")).map_err(|_| invalid())?;
            if self.mcp_visible(orm, tx, &route, &[], None).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Return the generic tools available on at least one installed business model for this
    /// connection. Declarations, credential scope and policy are checked on each discovery.
    ///
    /// # Errors
    /// Propagates failed authorization checks and invalid installed declarations.
    pub async fn mcp_tool_list(&self, orm: &Orm, tx: &mut Transaction) -> Result<Vec<Value>> {
        ordinary(orm, tx)?;
        let names = MCP_MODELS.iter().map(|d| d.model).collect::<BTreeSet<_>>();
        let mut tools = Vec::new();
        for (descriptor, op) in super::tools().into_iter().zip(OPERATIONS) {
            let lookup = op.method == "name_search";
            let method = if lookup { "search_read" } else { op.method };
            for &name in &names {
                let route = Route::parse_json2(&format!("/json/2/{name}/{method}"))
                    .map_err(|_| invalid())?;
                if !self.mcp_visible(orm, tx, &route, &[], None).await? {
                    continue;
                }
                if lookup {
                    let d = McpModel::for_registry(orm.registry(), name).ok_or_else(denied)?;
                    if !descriptions(
                        self,
                        orm,
                        tx,
                        d,
                        &["readonly"],
                        Some(&BTreeSet::from(["name".to_owned()])),
                    )
                    .await?
                    .contains_key("name")
                    {
                        continue;
                    }
                }
                tools.push(descriptor);
                break;
            }
        }
        Ok(tools)
    }

    /// Discover native business models within the current registry, credential and company.
    ///
    /// # Errors
    /// Returns an error for invalid bounds, stale registry, or failed access evaluation.
    pub async fn mcp_models(
        &self,
        orm: &Orm,
        tx: &mut Transaction,
        query: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Value> {
        ordinary(orm, tx)?;
        if query.len() > 128 || after.is_some_and(|s| s.len() > 128) || !(1..=64).contains(&limit) {
            return Err(invalid());
        }
        let query = query.to_lowercase();
        let mut models = Vec::new();
        let mut last = None;
        let names = MCP_MODELS.iter().map(|d| d.model).collect::<BTreeSet<_>>();
        for name in names {
            let Some(spec) = orm.registry().model(name) else {
                continue;
            };
            if after.is_some_and(|s| name <= s)
                || !name.contains(&query) && !spec.description.to_lowercase().contains(&query)
            {
                continue;
            }
            if !self.mcp_any_method(orm, tx, name, None).await? {
                continue;
            }
            if models.len() == limit {
                return Ok(json!({"models":models,"nextCursor":last}));
            }
            models.push(json!({"name":name,"description":spec.description}));
            last = Some(name);
        }
        Ok(json!({"models":models}))
    }

    /// Describe authorized native operations and the registry-backed field projection.
    ///
    /// # Errors
    /// Unavailable and unauthorized models receive the same refusal.
    pub async fn mcp_model(&self, orm: &Orm, tx: &mut Transaction, model: &str) -> Result<Value> {
        let d = McpModel::for_registry(orm.registry(), model).ok_or_else(denied)?;
        let methods = self.mcp_methods(orm, tx, model).await?;
        if methods.is_empty() {
            return Err(denied());
        }
        let fields = descriptions(
            self,
            orm,
            tx,
            d,
            &[
                "string",
                "type",
                "required",
                "readonly",
                "relation",
                "selection",
                "currency_field",
            ],
            None,
        )
        .await?;
        let may_input = methods
            .iter()
            .any(|m| matches!(*m, "create" | "write" | "copy" | "onchange"));
        let permitted_names = fields.keys().cloned().collect::<BTreeSet<_>>();
        let spec = orm.registry().model(d.model).ok_or_else(denied)?;
        let fields = fields
            .into_iter()
            .map(|(name, mut desc)| {
                if !may_input {
                    desc.insert("readonly".into(), Cell::Bool(true));
                }
                desc.remove("currency_field");
                if let Some(FieldType::Monetary {
                    currency_field: Some(field),
                }) = spec.field(&name).map(|f| &f.ty)
                    && permitted_names.contains(field)
                {
                    desc.insert("currency_field".into(), Cell::str(field));
                }
                if let Some((_, unit)) = d
                    .units
                    .iter()
                    .find(|(f, unit)| *f == name && permitted_names.contains(*unit))
                {
                    desc.insert("unit_field".into(), Cell::str(unit));
                }
                (
                    name,
                    Cell::Map(Arc::new(desc.into_iter().collect::<ValueMap>())),
                )
            })
            .collect::<ValueMap>();
        let fields = wire(&Cell::Map(Arc::new(fields)), 256 * 1024)?;
        Ok(
            json!({"model":model,"fields":fields,"methods":methods,"company_id":tx.env().company_id()?}),
        )
    }

    pub(crate) async fn mcp_validate(
        &self,
        orm: &Orm,
        tx: &mut Transaction,
        route: &Route,
        req: &Request,
        ids: &[i64],
        key: Option<&IdempotencyKey>,
    ) -> Result<()> {
        if !self.mcp_visible(orm, tx, route, ids, key).await? {
            return Err(denied());
        }
        // ORM has_access intentionally ignores deleted rows. A missing input record and
        // an inaccessible one must be indistinguishable to this connection. Unlink checks
        // existence after an idempotent replay has had a chance to return its boolean.
        if route.method() != "unlink" {
            require_existing(tx, route.model(), ids).await?;
        }
        if route.method() == "has_access" {
            let method = req.kwargs["operation"].as_str().ok_or_else(invalid)?;
            let target = Route::parse_json2(&format!("/json/2/{}/{method}", route.model()))
                .map_err(|_| invalid())?;
            if !self.mcp_visible(orm, tx, &target, ids, None).await? {
                return Err(denied());
            }
        }
        let d = McpModel::for_registry(orm.registry(), route.model()).ok_or_else(denied)?;
        let fields = descriptions(self, orm, tx, d, &["readonly"], Some(&req.fields)).await?;
        if req.fields.iter().any(|f| !fields.contains_key(f))
            || req.writes.iter().any(|f| {
                !d.writable.contains(&f.as_str())
                    || fields[f].get("readonly") == Some(&Cell::Bool(true))
            })
        {
            return Err(denied());
        }
        validate_relations(tx, d, req).await?;
        let model = tx.env().records(d.model)?;
        if let Some(order) = req.kwargs["order"].as_str() {
            for name in order
                .split(',')
                .filter_map(|term| term.split_whitespace().next())
            {
                if model
                    .spec()
                    .field(name)
                    .and_then(|f| f.ty.comodel())
                    .is_some()
                {
                    return Err(invalid());
                }
            }
        }
        if let Some(groupby) = req.kwargs["groupby"].as_array() {
            for term in groupby.iter().filter_map(Value::as_str) {
                let (f, bucket) = term
                    .split_once(':')
                    .map_or((term, None), |(name, unit)| (name, Some(unit)));
                let spec = model.spec().field(f).ok_or_else(denied)?;
                if bucket.is_some() != matches!(spec.ty, FieldType::Date | FieldType::Datetime) {
                    return Err(invalid());
                }
            }
        }
        if let Some(aggs) = req.kwargs["aggregates"].as_array() {
            for agg in aggs.iter().filter_map(Value::as_str) {
                let Some((field, op)) = agg.split_once(':') else {
                    continue;
                };
                let spec = model.spec().field(field).ok_or_else(denied)?;
                if spec.ty.comodel().is_some() {
                    // Counting distinct inaccessible targets would disclose relationship existence.
                    // Group output itself checks every target id under the caller before release.
                    if !matches!(op, "count" | "count_distinct") || !grouped(req, field) {
                        return Err(invalid());
                    }
                }
                if !matches!(op, "count" | "count_distinct") {
                    let unit = if let FieldType::Monetary { currency_field } = &spec.ty {
                        Some(currency_field.as_deref().ok_or_else(invalid)?)
                    } else {
                        d.units
                            .iter()
                            .find_map(|(measure, unit)| (*measure == field).then_some(*unit))
                    };
                    if let Some(unit) = unit {
                        require_measure_dimension(req, unit)?;
                    }
                }
            }
        }
        Ok(())
    }
}

fn require_measure_dimension(req: &Request, unit: &str) -> Result<()> {
    if !grouped(req, unit)
        && !terms(req)
            .any(|t| t[0] == unit && t[1] == "=" && t[2].as_i64().is_some_and(|id| id > 0))
    {
        return Err(Error::validation(
            "Group or filter by the measure's currency or unit before combining amounts.",
        ));
    }
    Ok(())
}

fn grouped(req: &Request, field: &str) -> bool {
    req.kwargs["groupby"]
        .as_array()
        .is_some_and(|g| g.iter().any(|v| v == field))
}
fn terms(req: &Request) -> impl Iterator<Item = &Vec<Value>> {
    req.kwargs["domain"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
}
pub(crate) async fn require_existing(tx: &mut Transaction, model: &str, ids: &[i64]) -> Result<()> {
    if !ids.is_empty()
        && tx
            .env()
            .records(model)?
            .browse(ids.iter().copied())?
            .exists(tx)
            .await?
            .len()
            != ids.len()
    {
        return Err(denied());
    }
    Ok(())
}

async fn check_ids(tx: &mut Transaction, target: &str, ids: &BTreeSet<i64>) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let records = tx.env().records(target)?.browse(ids.iter().copied())?;
    if !records.has_access(tx, Operation::Read).await? {
        return Err(denied());
    }
    // Even a principal with a broad read rule must not receive dangling IDs.
    if records.exists(tx).await?.len() != ids.len() {
        return Err(denied());
    }
    Ok(())
}
fn relation_ids(value: &Value, ids: &mut BTreeSet<i64>) -> Result<()> {
    if value.is_null() || value == &Value::Bool(false) {
        return Ok(());
    }
    ids.insert(value.as_i64().filter(|id| *id > 0).ok_or_else(invalid)?);
    Ok(())
}
async fn validate_relations(tx: &mut Transaction, d: &McpModel, req: &Request) -> Result<()> {
    let model = tx.env().records(d.model)?;
    let mut targets = BTreeMap::<String, BTreeSet<i64>>::new();
    for term in terms(req) {
        let name = term[0].as_str().ok_or_else(invalid)?;
        let Some(target) = model.spec().field(name).and_then(|f| f.ty.comodel()) else {
            continue;
        };
        if !matches!(term[1].as_str(), Some("=" | "in")) {
            return Err(invalid());
        }
        let ids = targets.entry(target.to_owned()).or_default();
        if term[2].is_null() || term[2].is_boolean() {
            return Err(invalid());
        }
        if let Some(list) = term[2].as_array() {
            for v in list {
                if v.is_null() || v.is_boolean() {
                    return Err(invalid());
                }
                relation_ids(v, ids)?;
            }
        } else {
            relation_ids(&term[2], ids)?;
        }
    }
    for key in ["values", "vals", "default", "vals_list"] {
        if let Some(value) = req.kwargs.get(key) {
            let vals = value
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(value));
            for map in vals.iter().filter_map(Value::as_object) {
                for (name, v) in map {
                    if let Some(target) = model.spec().field(name).and_then(|f| f.ty.comodel()) {
                        relation_ids(v, targets.entry(target.to_owned()).or_default())?;
                    }
                }
            }
        }
    }
    for (target, ids) in targets {
        check_ids(tx, &target, &ids).await?;
    }
    Ok(())
}

fn wire(v: &Cell, limit: usize) -> Result<Value> {
    let bytes = crate::output::serialize_mcp(v, limit)
        .map_err(|_| Error::validation("The MCP result exceeds its supported wire limits."))?;
    serde_json::from_slice(&bytes).map_err(|_| Error::programming("Invalid native MCP result."))
}

fn page(data: &mut Value, req: &Request) -> Result<Option<(u64, u64, bool)>> {
    let Some(limit) = req.requested["limit"].as_u64() else {
        return Ok(None);
    };
    let rows = data
        .as_array_mut()
        .ok_or_else(|| Error::programming("Invalid native MCP page."))?;
    let len = usize::try_from(limit).map_err(|_| invalid())?;
    let more = rows.len() > len;
    rows.truncate(len);
    Ok(Some((
        req.requested["offset"].as_u64().unwrap_or(0),
        limit,
        more,
    )))
}

pub(crate) async fn project(
    tx: &mut Transaction,
    route: &Route,
    req: &Request,
    v: &Cell,
    limit: usize,
) -> Result<Cell> {
    let mut data = wire(v, limit)?;
    let mut related = BTreeMap::<String, BTreeSet<i64>>::new();
    let model = tx.env().records(route.model())?;
    let method = route.method();
    let pagination = page(&mut data, req)?;
    if matches!(
        method,
        "search_read" | "read" | "formatted_read_group" | "onchange" | "default_get"
    ) {
        let keys = if method == "formatted_read_group" {
            ["groupby", "aggregates"]
                .iter()
                .flat_map(|k| req.requested[*k].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
        } else {
            req.requested["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect()
        };
        let mut clean = |row: &mut Value| -> Result<()> {
            let row = row
                .as_object_mut()
                .ok_or_else(|| Error::programming("Invalid MCP result shape."))?;
            row.retain(|k, _| {
                keys.contains(&k.as_str())
                    || (matches!(method, "search_read" | "read") && k == "id")
            });
            for (k, v) in row.iter_mut() {
                if let Some(target) = model.spec().field(k).and_then(|f| f.ty.comodel()) {
                    relation_ids(v, related.entry(target.to_owned()).or_default())?;
                } else if method == "formatted_read_group"
                    && k.contains(':')
                    && let Some(bucket) = v.as_array()
                {
                    // Date bucket labels are presentation; the canonical bucket start is data.
                    *v = bucket.first().cloned().ok_or_else(invalid)?;
                }
                if v.is_object() || v.is_array() {
                    return Err(Error::programming(
                        "Unexpected nested business field value.",
                    ));
                }
            }
            Ok(())
        };
        if let Some(rows) = data.as_array_mut() {
            for row in rows {
                clean(row)?;
            }
        } else if method == "onchange" {
            let response = data
                .as_object()
                .ok_or_else(|| Error::programming("Invalid native onchange result."))?;
            let mut changes = response.get("value").cloned().unwrap_or(json!({}));
            clean(&mut changes)?;
            data = json!({"value":changes});
        } else {
            clean(&mut data)?;
        }
    }
    // Only a restricted set of shapes can reach the MCP serializer even if an addon
    // evolves an opted-in native method. Destructive operations never return record data.
    if !matches!(
        method,
        "search_read" | "read" | "formatted_read_group" | "onchange" | "default_get"
    ) {
        let id_list = || {
            data.as_array()
                .is_some_and(|a| a.iter().all(|id| id.as_i64().is_some_and(|v| v > 0)))
        };
        let valid = match method {
            "search" | "copy" | "create" => id_list(),
            "search_count" => data.as_u64().is_some(),
            "write" | "unlink" | "has_access" => data.is_boolean(),
            _ => false,
        };
        if !valid {
            return Err(Error::programming("Unexpected native MCP result shape."));
        }
        if matches!(method, "create" | "copy" | "search") {
            let ids = data
                .as_array()
                .ok_or_else(invalid)?
                .iter()
                .filter_map(Value::as_i64)
                .collect::<BTreeSet<_>>();
            check_ids(tx, route.model(), &ids).await?;
        }
    }
    for (target, ids) in related {
        check_ids(tx, &target, &ids).await?;
    }
    let mut source = Map::new();
    source.insert("model".into(), json!(route.model()));
    source.insert("method".into(), json!(method));
    source.insert("company_id".into(), json!(tx.env().company_id()?));
    source.insert(
        "allowed_company_ids".into(),
        json!(
            tx.env()
                .companies()?
                .iter()
                .map(|id| id.get())
                .collect::<Vec<_>>()
        ),
    );
    for key in [
        "fields",
        "domain",
        "groupby",
        "aggregates",
        "order",
        "offset",
        "limit",
    ] {
        if let Some(value) = req.requested.get(key) {
            source.insert(key.into(), value.clone());
        }
    }
    if let Some((offset, limit, more)) = pagination {
        source.insert("offset".into(), json!(offset));
        source.insert("has_more".into(), json!(more));
        if more {
            source.insert("next_offset".into(), json!(offset + limit));
        }
    }
    if let Some(aggs) = req.requested["aggregates"].as_array() {
        let mut units = Map::new();
        for term in aggs.iter().filter_map(Value::as_str) {
            if let Some((field, op)) = term.split_once(':')
                && !matches!(op, "count" | "count_distinct")
                && let Some(spec) = model.spec().field(field)
            {
                let unit = match &spec.ty {
                    FieldType::Monetary {
                        currency_field: Some(field),
                    } => Some(("currency", field.as_str())),
                    _ => McpModel::for_registry(tx.registry(), route.model()).and_then(|d| {
                        d.units
                            .iter()
                            .find_map(|(qty, unit)| (*qty == field).then_some(("unit", *unit)))
                    }),
                };
                if let Some((kind, name)) = unit {
                    units.insert(term.into(), json!({"kind":kind,"field":name}));
                }
            }
        }
        source.insert("measure_units".into(), Value::Object(units));
    }
    Ok(Cell::Json(Arc::new(json!({"source":source,"data":data}))))
}

/// Re-check references in a stored result under the live transaction. Existing idempotency
/// binding checks cover credential and policy generations; a record rule can also change
/// truth when a business record changes owner or company without a policy change.
pub(crate) async fn recheck_cached(
    tx: &mut Transaction,
    route: &Route,
    req: &Request,
    body: &[u8],
    limit: usize,
) -> Result<()> {
    let cached: Value = serde_json::from_slice(body)
        .map_err(|_| Error::programming("Invalid stored MCP result."))?;
    let data = cached
        .get("data")
        .ok_or_else(|| Error::programming("Missing stored MCP data."))?;
    let Cell::Json(checked) =
        project(tx, route, req, &Cell::Json(Arc::new(data.clone())), limit).await?
    else {
        return Err(Error::programming("Invalid MCP projection."));
    };
    if *checked != cached {
        return Err(denied());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_only_advertise_proven_successors() {
        let req = Request::new("search", json!({"limit":2,"offset":4})).unwrap();
        assert_eq!(req.kwargs["limit"], 3);
        for (mut rows, more) in [(json!([4, 5]), false), (json!([4, 5, 6]), true)] {
            assert_eq!(page(&mut rows, &req).unwrap(), Some((4, 2, more)));
            assert_eq!(rows, json!([4, 5]));
        }
    }

    #[test]
    fn combining_amounts_requires_one_known_dimension_per_group() {
        let make = |groupby, domain| {
            Request::new(
                "formatted_read_group",
                json!({"domain":domain,"groupby":groupby,"aggregates":["amount_total:sum"]}),
            )
            .unwrap()
        };
        assert!(
            require_measure_dimension(&make(json!(["currency_id"]), json!([])), "currency_id")
                .is_ok()
        );
        assert!(
            require_measure_dimension(
                &make(json!([]), json!([["currency_id", "=", 1]])),
                "currency_id"
            )
            .is_ok()
        );
        for domain in [
            json!([]),
            json!([["currency_id", "in", [1, 2]]]),
            json!([["currency_id", "=", false]]),
        ] {
            assert!(require_measure_dimension(&make(json!([]), domain), "currency_id").is_err());
        }
    }

    #[test]
    fn fixed_point_json_preserves_precision_and_budget() {
        let amount = Cell::Decimal("9007199254740993.01".parse().unwrap());
        assert_eq!(wire(&amount, 100).unwrap(), json!("9007199254740993.01"));
        assert!(wire(&amount, 1).is_err());
    }
}
