// SPDX-License-Identifier: MIT OR Apache-2.0
//! Model discovery, verified actions and authenticated report resources.
use super::*;
use erp_fields::{Error, Result as ErpResult};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Search {
    query: String,
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    model: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    model: String,
    report: String,
    ids: Vec<i64>,
}

fn args<T: serde::de::DeserializeOwned>(value: &Value) -> ErpResult<T> {
    serde_json::from_value(value.clone()).map_err(|_| Error::validation("Invalid tool arguments."))
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str], read: bool) -> Value {
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,
           "required":required,"additionalProperties":false},
           "annotations":{"readOnlyHint":read,"destructiveHint":!read,"openWorldHint":false}})
}

pub(super) fn tools(reports: bool) -> Vec<Value> {
    let model = json!({"type":"string","maxLength":128,"description":"Exact technical name from erp_find_models."});
    let search = json!({"query":{"type":"string","maxLength":128},"after":{"type":"string","maxLength":128},
                         "limit":{"type":"integer","minimum":1,"maximum":64}});
    let mut tools = vec![
        tool(
            "erp_find_models",
            "Search installed business models available to this connection. Continue with nextCursor.",
            search.clone(),
            &[],
            true,
        ),
        tool(
            "erp_describe_model",
            "Inspect the authorized fields, relations, selections and operations before composing a query.",
            json!({"model":model}),
            &["model"],
            true,
        ),
        tool(
            "erp_find_actions",
            "Discover exact qualified business actions and their argument schemas.",
            search,
            &[],
            true,
        ),
        tool(
            "erp_run_action",
            "Run a discovered qualified action. Supply a stable UUID for writes and reuse it when retrying an approved request.",
            json!({"name":{"type":"string","maxLength":128},"arguments":{"type":"object"},"idempotency_key":{"type":"string","format":"uuid"}}),
            &["name", "arguments"],
            false,
        ),
    ];
    if reports {
        tools.push(tool(
            "erp_list_reports",
            "List reports available for this model.",
            json!({"model":model}),
            &["model"],
            true,
        ));
        tools.push(tool("erp_prepare_report","Check report and records. Returns an authenticated ERP link and MCP PDF resource.",
            json!({"model":model,"report":{"type":"string","maxLength":128},"ids":{"type":"array","minItems":1,"maxItems":100,"uniqueItems":true,"items":{"type":"integer","minimum":1}}}),
            &["model","report","ids"],true));
    }
    tools
}

pub(super) fn qualified(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 128
        && part.split('.').all(|name| {
            let mut bytes = name.bytes();
            bytes.next().is_some_and(|c| c.is_ascii_lowercase())
                && bytes.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        })
}

impl McpRequest<'_> {
    pub(super) async fn catalog(&self, name: &str, arguments: &Value) -> ErpResult<Value> {
        let mut tx = self.credential.open(CredentialOptions::new()).await?;
        let user = tx.env().principal().subject().get();
        let result = self.catalog_in(&mut tx, name, arguments).await;
        let rolled_back = tx.rollback().await;
        tracing::info!(target: "erp_server::mcp", subject_id = user, operation = name,
            success = result.is_ok() && rolled_back.is_ok(), "ERP MCP catalog access");
        rolled_back?;
        result
    }

    async fn catalog_in(
        &self,
        tx: &mut erp_orm::Transaction,
        name: &str,
        arguments: &Value,
    ) -> ErpResult<Value> {
        let orm = self.auth.orm();
        match name {
            "erp_find_models" | "erp_find_actions" => {
                let search: Search = args(arguments)?;
                let limit = search.limit.unwrap_or(24);
                if !(1..=64).contains(&limit)
                    || search.query.len() > 128
                    || search.after.as_ref().is_some_and(|s| s.len() > 128)
                {
                    return Err(Error::validation("Invalid catalog search bounds."));
                }
                if name == "erp_find_models" {
                    self.rpc
                        .mcp_models(orm, tx, &search.query, search.after.as_deref(), limit)
                        .await
                } else {
                    let (page, next) = self
                        .rpc
                        .search_assistant_tools(
                            orm,
                            tx,
                            search.after.as_deref(),
                            &search.query,
                            limit,
                        )
                        .await?;
                    Ok(json!({"tools": encode_tools(page)?,"nextCursor":next}))
                }
            }
            "erp_describe_model" => {
                let model: Model = args(arguments)?;
                self.rpc.mcp_model(orm, tx, &model.model).await
            }
            "erp_list_reports" => {
                let model: Model = args(arguments)?;
                self.report_scope(tx, &model.model, "erp_print_reports")
                    .await?;
                self.rpc.mcp_model(orm, tx, &model.model).await?;
                let printer = self
                    .printer
                    .ok_or_else(|| Error::missing("Report service unavailable."))?;
                let reports = printer
                    .catalog(tx, &model.model)
                    .await?
                    .into_iter()
                    .map(|(report, name)| json!({"report":report,"name":name}))
                    .collect::<Vec<_>>();
                Ok(
                    json!({"model":model.model,"reports":reports,"company_id":tx.env().company_id()?}),
                )
            }
            "erp_prepare_report" | "read_report_resource" => {
                let report: Report = args(arguments)?;
                self.report_scope(tx, &report.model, "erp_print").await?;
                if !qualified(&report.model)
                    || !qualified(&report.report)
                    || report.ids.is_empty()
                    || report.ids.len() > 100
                    || report.ids.iter().any(|id| *id <= 0)
                {
                    return Err(Error::validation("Invalid report reference."));
                }
                self.rpc.mcp_model(orm, tx, &report.model).await?;
                let printer = self
                    .printer
                    .ok_or_else(|| Error::missing("Report service unavailable."))?;
                let relative_url = printer
                    .checked_pdf_url(tx, &report.model, &report.report, &report.ids)
                    .await?;
                if !relative_url.starts_with("/erp/report/pdf/") {
                    return Err(Error::programming("Invalid ERP report URL."));
                }
                let ids = report
                    .ids
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                let uri = format!("erp://report/{}/{}/{ids}", report.model, report.report);
                if name == "read_report_resource" {
                    use base64::Engine;
                    let allowed_models = self.report_models(tx).await?;
                    let bytes = printer
                        .mcp_pdf(tx, &report.report, &report.ids, &allowed_models)
                        .await?;
                    if bytes.len() > 4 * 1024 * 1024 {
                        return Err(Error::new(
                            erp_fields::ErrorKind::ResourceExhausted,
                            "PDF exceeds the MCP response limit. Open its authenticated ERP link.",
                        ));
                    }
                    Ok(
                        json!({"contents":[{"uri":uri,"mimeType":"application/pdf","blob":base64::engine::general_purpose::STANDARD.encode(bytes)}]}),
                    )
                } else {
                    Ok(
                        json!({"model":report.model,"report":report.report,"ids":report.ids,"company_id":tx.env().company_id()?,"url":format!("{}{relative_url}",self.origin),"uri":uri}),
                    )
                }
            }
            _ => Err(Error::missing("Unknown catalog operation.")),
        }
    }

    /// The renderer checks its compiled plan against this transaction's permitted report models.
    async fn report_models(&self, tx: &mut erp_orm::Transaction) -> ErpResult<BTreeSet<String>> {
        use erp_orm::rpc::{MCP_MODELS, McpModel};
        let env = tx.env();
        let mut permitted = BTreeSet::new();
        for declaration in MCP_MODELS.iter() {
            let model = declaration.model;
            if McpModel::for_registry(env.registry(), model).is_some()
                && env
                    .principal()
                    .scope()
                    .is_none_or(|scope| scope.models().allows(model))
                && self
                    .rpc
                    .mcp_report_permitted(tx, model, "erp_print", true)
                    .await?
            {
                permitted.insert(model.to_owned());
            }
        }
        Ok(permitted)
    }

    /// Both tool discovery and resource-template discovery consult the caller's current policy.
    pub(super) async fn report_capabilities(
        &self,
        tx: &mut erp_orm::Transaction,
    ) -> ErpResult<(bool, bool)> {
        let Some(printer) = self.printer else {
            return Ok((false, false));
        };
        let env = tx.env();
        let scope = env.principal().scope();
        let may_list = scope.is_none_or(|s| s.methods().allows("erp_print_reports"));
        let may_print = scope.is_none_or(|s| {
            s.methods().allows("erp_print") && matches!(s.models(), erp_orm::ModelAllow::All)
        });
        if !may_list && !may_print {
            return Ok((false, false));
        }
        let (mut list, mut print) = (false, false);
        let mut after = None;
        loop {
            let page = self
                .rpc
                .mcp_models(self.auth.orm(), tx, "", after.as_deref(), 16)
                .await?;
            let rows = page["models"]
                .as_array()
                .ok_or_else(|| Error::programming("Invalid model catalog."))?;
            for row in rows {
                let model = row["name"]
                    .as_str()
                    .ok_or_else(|| Error::programming("Invalid model descriptor."))?;
                if may_list && !list {
                    list = self
                        .rpc
                        .mcp_report_permitted(tx, model, "erp_print_reports", false)
                        .await?;
                }
                if may_print
                    && !print
                    && self
                        .rpc
                        .mcp_report_permitted(tx, model, "erp_print", false)
                        .await?
                    && !printer.catalog(tx, model).await?.is_empty()
                {
                    print = true;
                }
                if (list || !may_list) && (print || !may_print) {
                    return Ok((list, print));
                }
            }
            after = page["nextCursor"].as_str().map(str::to_owned);
            if after.is_none() {
                return Ok((list, print));
            }
        }
    }

    pub(super) async fn templates(&self) -> ErpResult<Value> {
        let mut tx = self.credential.open(CredentialOptions::new()).await?;
        let (_, print) = self.report_capabilities(&mut tx).await?;
        tx.rollback().await?;
        Ok(resource_templates(print))
    }

    async fn report_scope(
        &self,
        tx: &mut erp_orm::Transaction,
        model: &str,
        method: &str,
    ) -> ErpResult<()> {
        let env = tx.env();
        if env.principal().scope().is_some_and(|s| {
            !s.models().allows(model) || !s.methods().allows(method)
                // A prepared PDF may traverse related models in its report template.
                || (method == "erp_print" && !matches!(s.models(), erp_orm::ModelAllow::All))
        }) {
            return Err(Error::access("Report unavailable."));
        }
        if !self
            .rpc
            .mcp_report_permitted(tx, model, method, true)
            .await?
        {
            return Err(Error::access("Report unavailable."));
        }
        Ok(())
    }
}

pub(super) fn resource_templates(reports: bool) -> Value {
    let mut templates = vec![
        json!({"name":"model_schema","uriTemplate":"erp://model/{model}","mimeType":"application/json","description":"Authorized fields and operations for an exact technical model name."}),
    ];
    if reports {
        templates.push(json!({"name":"report_pdf","uriTemplate":"erp://report/{model}/{report}/{ids}","mimeType":"application/pdf","description":"Checked PDF for the comma-separated record IDs from erp_prepare_report."}));
    }
    json!({"resourceTemplates":templates})
}

pub(super) async fn resource(req: &McpRequest<'_>, uri: &str) -> ErpResult<Value> {
    if uri.len() > 2400 {
        return Err(Error::validation("Invalid resource URI."));
    }
    let value = if uri == "erp://catalog/models" {
        req.catalog("erp_find_models", &json!({})).await?
    } else if let Some(model) = uri
        .strip_prefix("erp://model/")
        .filter(|model| qualified(model))
    {
        req.catalog("erp_describe_model", &json!({"model":model}))
            .await?
    } else if let Some(tail) = uri.strip_prefix("erp://report/") {
        let mut parts = tail.split('/');
        let (Some(model), Some(report), Some(ids), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(Error::validation("Invalid report resource URI."));
        };
        let ids = ids
            .split(',')
            .map(str::parse::<i64>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Error::validation("Invalid record IDs."))?;
        return req
            .catalog(
                "read_report_resource",
                &json!({"model":model,"report":report,"ids":ids}),
            )
            .await;
    } else {
        return Err(Error::missing("Resource unavailable."));
    };
    Ok(json!({"contents":[{"uri":uri,"mimeType":"application/json","text":value.to_string()}]}))
}

pub(super) fn encode_tools(page: Vec<erp_fields::json::Json>) -> ErpResult<Value> {
    let encoded = erp_fields::json::canonical(&erp_fields::json::Json::Array(page));
    serde_json::from_slice(&encoded)
        .map_err(|_| Error::programming("Invalid assistant tool schema."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn technical_names_cannot_escape_a_model_resource() {
        for good in ["account.move", "stock.lot", "sale.order.line"] {
            assert!(qualified(good));
        }
        for bad in [
            "",
            ".res.users",
            "a..b",
            "a/b",
            "res%2fusers",
            "sale.order?as=admin",
            "x#y",
        ] {
            assert!(!qualified(bad));
        }
    }

    #[test]
    fn catalog_schema_names_and_templates_follow_report_installation() {
        for installed in [true, false] {
            assert_eq!(
                tools(installed)
                    .iter()
                    .any(|t| t["name"] == "erp_list_reports"),
                installed
            );
            assert_eq!(
                resource_templates(installed)["resourceTemplates"]
                    .as_array()
                    .unwrap()
                    .len(),
                if installed { 2 } else { 1 }
            );
        }
    }
}
