// SPDX-License-Identifier: MIT OR Apache-2.0
//! The models a configuration screen offers by name (`web.model_name`, the dashboard analysis).
//!
//! `ir.model` itself is readable by system administrators only. This read gives an internal user the name and the
//! description of the models they may read anyway, nothing else.

use erp_addon_base::IrModel;
use erp_sdk::prelude::*;
use erp_sdk::Operation;
use serde_json::{Value as Json, json};

#[extend(IrModel, addon = "web")]
struct WebIrModel {}

#[methods(IrModel, addon = "web")]
impl WebIrModel {
    /// The `[name, description]` of each installed model the caller may read, wizards and abstract models left out,
    /// in the order of their descriptions.
    ///
    /// # Errors
    ///
    /// `Access` for a portal or public user; access evaluation failures.
    #[method]
    #[rpc(effect = read, model)]
    async fn erp_model_choices(this: &RecordSet<IrModel>, tx: &mut Transaction) -> Result<Value> {
        let env = this.env().clone();
        if !tx.has_group(&env, "base.group_user").await? {
            return Err(Error::access("Only internal users can choose a model."));
        }
        let mut models: Vec<(String, String)> = env
            .registry()
            .models()
            .iter()
            .filter(|spec| !spec.is_abstract() && spec.transient_policy.is_none())
            .map(|spec| (spec.name.to_owned(), spec.description.clone()))
            .collect();
        models.sort_by_cached_key(|(name, label)| (label.to_lowercase(), name.clone()));
        let mut rows: Vec<Json> = Vec::new();
        for (name, label) in models {
            if env.records(&name)?.has_access(tx, Operation::Read).await? {
                rows.push(json!([name, label]));
            }
        }
        Ok(Value::Json(Arc::new(Json::Array(rows))))
    }
}
