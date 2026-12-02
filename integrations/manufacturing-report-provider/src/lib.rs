// SPDX-License-Identifier: MIT OR Apache-2.0
//! Native reporting adapter for the manufacturing domain addon.
pub use erp_addon_mrp_reporting::ADDON;
use erp_addon_mrp_reporting::bom::{MAX_COMPONENTS, MAX_DEPTH, MaterialValues, Node, Scope};
use erp_addon_reporting::{
    definition::ReportDef,
    line::{
        Cell as ReportCell, CellKind, DrillTarget, ExpandPage, Expansion, Line, LineId, LineKind,
        Segment,
    },
    options::Options,
    provider::{ProviderSpec, ReportCx, ReportProvider},
};
use erp_sdk::{
    BoxFuture,
    prelude::*,
    serde_json::{Value as Json, json},
};
struct BomOverview;
erp_addon_reporting::provider_declarations!(BomOverview);
const SPEC: ProviderSpec = ProviderSpec::new("mrp_reporting.bom", 1);

/// Check the actual link-time contribution by address during host composition. Referencing
/// the registration itself keeps it live under release LTO, independently of the domain
/// descriptor that the host uses to calculate the addon's source identity.
pub fn verify_registration() -> Result<()> {
    if erp_addon_reporting::provider::PROVIDERS
        .iter()
        .any(|entry| std::ptr::eq(entry, &REPORT_PROVIDER))
    {
        Ok(())
    } else {
        Err(Error::programming(
            "Manufacturing overview provider is missing from the native reporting registry.",
        ))
    }
}

fn invalid(s: &str) -> Error {
    Error::validation(s.to_owned())
}

fn segment(model: &str, id: i64) -> Segment {
    Segment::group(
        if model == "mrp.bom" {
            "bom_id"
        } else {
            "line_id"
        },
        model,
        &id.to_string(),
    )
}
fn decode(seg: &Segment, model: &str) -> Result<i64> {
    let id = seg
        .value()
        .parse::<i64>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| invalid("Invalid production definition path."))?;
    if seg != &segment(model, id) {
        return Err(invalid("Invalid production definition path."));
    }
    Ok(id)
}
fn scope(cx: &ReportCx<'_>, options: &Options) -> Result<Scope> {
    let [company] = options.companies.as_slice() else {
        return Err(invalid(
            "Select one company for the manufacturing overview.",
        ));
    };
    let root = options
        .provider
        .get("bom_id")
        .map(|v| {
            v.as_i64()
                .filter(|id| *id > 0)
                .ok_or_else(|| invalid("Invalid production definition."))
        })
        .transpose()?;
    Scope::new(cx.env(), *company, options.period.to, root)
}

fn render(id: LineId, row: MaterialValues) -> Line {
    let mut line = Line::new(
        id,
        row.name,
        if row.has_definition {
            LineKind::Group
        } else {
            LineKind::Detail
        },
        vec![
            ReportCell::text(row.role),
            ReportCell::number(
                CellKind::Decimal,
                Some(row.quantity),
                row.quantity.scale().min(12),
            ),
            ReportCell::text(row.unit_name),
            ReportCell::monetary(row.unit_cost, row.currency_scale, Some(row.currency)),
            ReportCell::monetary(row.material_cost, row.currency_scale, Some(row.currency)),
        ],
    );
    line.unfoldable = row.has_definition;
    line.caret = vec!["open"];
    line
}

fn section(report: &ReportDef) -> LineId {
    LineId::root(report.id).child(Segment::line("DEFINITIONS"))
}
async fn locate(
    scope: &Scope,
    tx: &mut Transaction,
    report: &ReportDef,
    line: &LineId,
) -> Result<Node> {
    let parts = line.segments();
    if line.report() != report.id
        || parts.len() < 3
        || parts.len() > MAX_DEPTH
        || parts[1] != Segment::line("DEFINITIONS")
    {
        return Err(invalid("Invalid bill of materials report path."));
    }
    let id = decode(&parts[2], "mrp.bom")?;
    let lines = parts[3..]
        .iter()
        .map(|seg| decode(seg, "mrp.bom.line"))
        .collect::<Result<Vec<_>>>()?;
    scope.locate(tx, id, &lines).await
}

impl ReportProvider for BomOverview {
    fn spec(&self) -> &ProviderSpec {
        &SPEC
    }
    fn init_options<'a>(
        &'a self,
        cx: &'a mut ReportCx<'_>,
        report: &'a ReportDef,
        o: &'a mut Options,
        _strict: bool,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let env = cx.env().clone();
            if !cx.tx().has_group(&env, "mrp.group_mrp_planner").await? {
                return Err(invalid(
                    "A manufacturing planner role is required to read the costed overview.",
                ));
            }
            if o.companies.len() != 1
                || o.column_groups.len() != 1
                || o.order.is_some()
                || o.provider.keys().any(|k| k != "bom_id")
                || !report
                    .columns
                    .iter()
                    .map(|c| c.label.as_str())
                    .eq(["role", "qty", "uom", "unit", "material"])
            {
                return Err(invalid(
                    "Invalid columns or options for the bill of materials overview.",
                ));
            }
            Ok(())
        })
    }
    fn lines<'a>(
        &'a self,
        cx: &'a mut ReportCx<'_>,
        report: &'a ReportDef,
        o: &'a Options,
    ) -> BoxFuture<'a, Result<Expansion>> {
        Box::pin(async move {
            let scope = scope(cx, o)?;
            if let Some(id) = scope.root_id() {
                let node = scope.locate(cx.tx(), id, &[]).await?;
                let mut budget = MAX_COMPONENTS;
                return Ok(Expansion::new(vec![render(
                    section(report).child(segment("mrp.bom", id)),
                    node.values(&scope, cx.tx(), true, &mut budget).await?,
                )]));
            }
            let mut line = Line::new(
                section(report),
                "Effective production definitions",
                LineKind::Section,
                vec![ReportCell::empty(); report.columns.len()],
            );
            line.unfoldable = true;
            Ok(Expansion::new(vec![line]))
        })
    }
    fn expand<'a>(
        &'a self,
        cx: &'a mut ReportCx<'_>,
        report: &'a ReportDef,
        o: &'a Options,
        line: &'a LineId,
        page: ExpandPage,
    ) -> BoxFuture<'a, Result<Expansion>> {
        Box::pin(async move {
            if page.limit == 0 || page.limit > cx.bounds().max_screen_lines as u64 {
                return Err(invalid("Invalid bill of materials page size."));
            }
            let s = scope(cx, o)?;
            let tx = cx.tx();
            let parent = if line == &section(report) {
                None
            } else {
                Some(locate(&s, tx, report, line).await?)
            };
            let (nodes, remaining) = s.page(tx, parent.as_ref(), page.offset, page.limit).await?;
            let model = if parent.is_some() {
                "mrp.bom.line"
            } else {
                "mrp.bom"
            };
            let mut lines = Vec::new();
            let mut budget = MAX_COMPONENTS;
            for node in nodes {
                let id = line.child(segment(model, node.id()?));
                lines.push(render(
                    id,
                    node.values(&s, tx, parent.is_none(), &mut budget).await?,
                ));
            }
            if let Some(remaining) = remaining {
                let mut more = Line::new(
                    line.child(Segment::more()),
                    "",
                    LineKind::More,
                    vec![ReportCell::empty(); report.columns.len()],
                );
                more.next_offset = Some(page.offset + page.limit);
                more.remaining = Some(remaining);
                lines.push(more);
            }
            Ok(Expansion::new(lines))
        })
    }
    fn drill<'a>(
        &'a self,
        cx: &'a mut ReportCx<'_>,
        report: &'a ReportDef,
        o: &'a Options,
        line: &'a LineId,
        target: &'a DrillTarget,
    ) -> BoxFuture<'a, Result<Json>> {
        Box::pin(async move {
            if !matches!(target,DrillTarget::Item(name) if name=="open") {
                return Err(invalid("Unknown manufacturing drill-down."));
            }
            let s = scope(cx, o)?;
            let n = locate(&s, cx.tx(), report, line).await?;
            let (name, r) = n.target();
            Ok(
                json!({"type":"ir.actions.act_window","target":"current","name":name,"res_model":r.model_name(),"res_id":r.int()?,"views":[[false,"form"]]}),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_is_owned_by_the_domain_addon() {
        assert!(verify_registration().is_ok());
        assert!(std::ptr::eq(
            REPORT_PROVIDER.addon,
            &erp_addon_mrp_reporting::ADDON
        ));
        assert_eq!(REPORT_PROVIDER.provider.spec().name, "mrp_reporting.bom");
    }

    #[test]
    fn line_ids_cannot_impersonate_other_models() {
        assert!(decode(&segment("mrp.bom.line", 4), "mrp.bom").is_err());
        assert!(decode(&Segment::group("bom_id", "mrp.bom", "-1"), "mrp.bom").is_err());
    }
}
