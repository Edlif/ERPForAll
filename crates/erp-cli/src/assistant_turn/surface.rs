// SPDX-License-Identifier: MIT OR Apache-2.0
//! Assemble a surface exclusively from the current turn's bounded, authorized results.
#[path = "surface_arrangement.rs"]
mod arrangement;
use super::{analysis, configured_tools::Aliases};
use crate::assistant_business::Catalog;
use arrangement::Arrangement;
use erp_addon_ai_base::{canvas, operation, ui};
use erp_fields::{Error, Result, Uuid};
use erp_orm::Transaction;
use erp_sdk::ai::{LabelledData, ToolCall};
use serde::Deserialize;
use serde_json::{Value as Json, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Compose {
    title: String,
    components_json: String,
    revise: bool,
}

pub(super) struct Composer {
    lang: &'static str,
    arrangement: Option<Arrangement>,
    reads: Vec<(LabelledData, Vec<Json>)>,
    layout: Option<Layout>,
}

struct Layout {
    title: String,
    revise: bool,
    components: Json,
    actions: Vec<String>,
    prefill: Json,
    panels: Vec<Json>,
    data: Vec<Json>,
}

/// A client asking for a confirmation form must never silently fall back to executing a write.
pub(super) fn needs_form(
    read_only: bool,
    catalog: Option<&str>,
    interactive: bool,
) -> Result<bool> {
    if read_only || catalog.is_none() {
        return Ok(false);
    }
    if catalog != Some(ui::CATALOG_ID) || !interactive {
        return Err(Error::access(
            "erp.ai.ui_unavailable: This action needs a supported confirmation form. Open the source document to continue.",
        ));
    }
    Ok(true)
}

impl Composer {
    pub(super) fn new(indonesian: bool, message: &str) -> Self {
        Self {
            lang: if indonesian { "id_ID" } else { "en_US" },
            arrangement: Arrangement::requested(message),
            reads: Vec::new(),
            layout: None,
        }
    }

    pub(super) fn read(&mut self, data: &LabelledData, domains: Vec<Json>) {
        if self.reads.len() < 8 && data.source().tool().as_str() == "aggregate_records" {
            self.reads.push((data.clone(), domains));
        }
    }

    pub(super) fn has_reads(&self) -> bool {
        !self.reads.is_empty()
    }

    // Hints describe only the indices and grouping keys already returned to the provider.
    // Never repeat record values, domains or action arguments in a correction.
    pub(super) fn correction(
        &self,
        request: analysis::SurfaceRequest,
        actions: &Catalog,
    ) -> Option<String> {
        match request {
            analysis::SurfaceRequest::Form if actions.has_offers() => Some(
                "The requested form is missing. Call compose_ui now with ActionForm for the matching offered action. If the target is ambiguous or unavailable, ask for clarification instead.".into()
            ),
            analysis::SurfaceRequest::Dashboard if self.has_reads() => {
                let panels: Vec<_> = self.reads.iter().enumerate().map(|(panel, (read, _))| {
                    json!({"panel":panel,"groupby":read.value()["groupby"]})
                }).collect();
                Some(format!("The interactive view is missing. Call compose_ui now. Reuse the same panel for the chart and table. A choice Filter can only target panels grouped by its field. Available panels: {}", Json::Array(panels)))
            }
            _ => None,
        }
    }

    pub(super) fn staged(&self) -> bool {
        self.layout.is_some()
    }

    // A provider attempting a write on a negotiated UI turn can only propose a form.
    pub(super) fn propose(&mut self, name: &str, arguments: &[u8]) -> Result<()> {
        let values: Json = serde_json::from_slice(arguments)
            .map_err(|_| Error::validation("Invalid proposed fields."))?;
        if !values.is_object() {
            return Err(Error::validation("Invalid proposed fields."));
        }
        self.layout = Some(Layout {
            title: name.to_owned(),
            revise: false,
            components: json!([{"component":"ActionForm","id":"root","name":name}]),
            actions: vec![name.to_owned()],
            prefill: json!({"root":values}),
            panels: vec![],
            data: vec![],
        });
        Ok(())
    }

    pub(super) async fn compose(
        &mut self,
        tx: &mut Transaction,
        call: &ToolCall,
        catalog: &Catalog,
        aliases: &Aliases,
        keys: &[String],
        artifacts: &[Json],
    ) -> Result<()> {
        let invalid =
            || Error::validation("Use a short title and a valid compose_ui components_json array.");
        let spec: Compose =
            serde_json::from_value(call.arguments().clone()).map_err(|_| invalid())?;
        if spec.title.trim().is_empty()
            || spec.title.len() > 160
            || spec.components_json.len() > 32768
        {
            return Err(invalid());
        }
        let mut nodes: Vec<Json> =
            serde_json::from_str(&spec.components_json).map_err(|_| invalid())?;
        // Preserve the query order. Exploratory reads that no control uses do not reach the browser.
        let mut selected = [false; 8];
        let mut actions = Vec::new();
        let mut embedded = false;
        for node in &nodes {
            match node["component"].as_str() {
                Some("ActionForm") => {
                    let name = node["name"].as_str().ok_or_else(invalid)?;
                    if !catalog.offered(name)
                        && !aliases
                            .get(name)
                            .is_some_and(|a| a.model.is_none() && catalog.offered(&a.target))
                    {
                        return Err(Error::validation(
                            "Use only an action discovered before reading records.",
                        ));
                    }
                    if actions.iter().any(|item| item == name) {
                        return Err(Error::validation("Use each action once per workflow."));
                    }
                    actions.push(name.to_owned());
                }
                Some("Artifact") => {
                    let index = node["index"].as_u64().ok_or_else(invalid)?;
                    if index >= artifacts.len() as u64 {
                        return Err(Error::validation(
                            "Render the referenced Canvas output first.",
                        ));
                    }
                    embedded = true;
                }
                Some("Addon") if !keys.iter().any(|k| node["key"] == *k) => {
                    return Err(Error::validation("This addon component is unavailable."));
                }
                _ => {}
            }
            if let Some(slot) = node.get("panel") {
                let index = slot
                    .as_u64()
                    .filter(|v| *v < self.reads.len() as u64)
                    .ok_or_else(|| {
                        Error::validation(
                            "Reference an existing aggregate_records result, numbered from zero.",
                        )
                    })? as usize;
                if node["component"] == "Metric"
                    && self.reads[index].0.value()["groupby"] != json!([])
                {
                    return Err(Error::validation("Use an ungrouped total for a metric."));
                }
                selected[index] = true;
            }
        }
        let (mut panels, mut data) = (Vec::new(), Vec::new());
        let mut indices = [None; 8];
        for (i, (source, domains)) in self.reads.iter().enumerate().filter(|(i, _)| selected[*i]) {
            let mut title = analysis::chart_title(source.value());
            title.truncate(title.floor_char_boundary(160));
            let mut payload = canvas::analytical_output("table", &title, source)?;
            let mut values = payload["data"].take();
            let rows = values["records"].as_array_mut().ok_or_else(invalid)?;
            if rows.len() != domains.len() {
                return Err(Error::internal(
                    "Missing source domains on an assistant panel.",
                ));
            }
            for (row, domain) in rows.iter_mut().zip(domains) {
                row["__extra_domain"] = domain.clone();
            }
            let mut definition = values
                .as_object_mut()
                .and_then(|v| v.remove("analysis_definition"))
                .ok_or_else(invalid)?;
            indices[i] = Some(panels.len());
            panels.push(definition["panels"][0].take());
            data.push(values);
        }
        for node in &mut nodes {
            let remap = |slot: &mut Json| -> Result<()> {
                let i = slot
                    .as_u64()
                    .and_then(|v| indices.get(v as usize))
                    .copied()
                    .flatten()
                    .ok_or_else(invalid)?;
                *slot = json!(i);
                Ok(())
            };
            if let Some(slot) = node.get_mut("panel") {
                remap(slot)?;
            }
            if let Some(slots) = node.get_mut("panels").and_then(Json::as_array_mut) {
                for slot in slots {
                    remap(slot)?;
                }
            }
        }
        let mut components = Json::Array(nodes);
        if let Some(preference) = self.arrangement {
            ui::validate_layout(&components, panels.len())?;
            preference.apply(&mut components, self.lang)?;
        }
        let definition = json!({"surface":{"version":ui::VERSION,"catalogId":ui::CATALOG_ID,"panels":panels,"components":components}});
        ui::check(tx, &definition.to_string()).await?;
        self.layout = Some(Layout {
            title: spec.title,
            revise: spec.revise && !embedded && actions.is_empty(),
            components,
            actions,
            prefill: json!({}),
            panels,
            data,
        });
        Ok(())
    }

    pub(super) async fn finish(
        self,
        tx: &mut Transaction,
        session: i64,
        request: Uuid,
        aliases: &Aliases,
        artifacts: Vec<Json>,
        reply: &mut Json,
    ) -> Result<()> {
        let Some(layout) = self.layout else {
            return Ok(());
        };
        operation::bind_actions(tx, session, request, &layout.actions, aliases).await?;
        ui::remember(
            tx,
            session,
            request,
            &layout.components,
            &layout.panels,
            self.lang,
        )
        .await?;
        let artifacts = if layout
            .components
            .as_array()
            .is_some_and(|nodes| nodes.iter().any(|node| node["component"] == "Artifact"))
        {
            artifacts
        } else {
            Vec::new()
        };
        let message = json!({"version":ui::VERSION,"createSurface":{"catalogId":ui::CATALOG_ID,"surfaceId":request.to_string(),
            "components":layout.components,"sendDataModel":false,
            "dataModel":{"title":layout.title,"lang":self.lang,"panels":layout.panels,"data":layout.data,"artifacts":artifacts,"prefill":layout.prefill}}});
        if message.to_string().len() > 524_288 {
            return Err(Error::validation(
                "The interactive result exceeds 512 KiB. Narrow the data.",
            ));
        }
        reply["ui"] = message;
        reply["ui_revise"] = json!(layout.revise);
        Ok(())
    }
}

#[test]
fn a_disabled_or_unknown_form_catalog_keeps_reads_but_refuses_writes() -> Result<()> {
    assert!(!needs_form(false, None, false)?);
    assert!(needs_form(false, Some(ui::CATALOG_ID), true)?);
    for catalog in [ui::CATALOG_ID, "urn:erpforall:assistant:unknown"] {
        assert!(!needs_form(true, Some(catalog), false)?);
        assert!(needs_form(false, Some(catalog), false).is_err());
    }
    assert!(needs_form(false, Some("unknown"), true).is_err());
    Ok(())
}
