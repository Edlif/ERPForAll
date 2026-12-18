// SPDX-License-Identifier: MIT OR Apache-2.0
//! Only audited aggregate results can supply figures in the final answer.
//! The provider plans the reads and interprets the result, never supplies operands.
mod months;
#[cfg(test)]
mod tests;

use super::category_revenue::{formatted as label, markdown_cell};
use erp_fields::{Decimal, Error, Result};
use erp_sdk::ai::{LabelledData, ToolResult};
use serde_json::Value as Json;

pub(super) const GUIDE: &str = "ERP performs all arithmetic. Never calculate, estimate or transcribe numbers. Use aggregate_records for every requested measure, not search_records. For a year-over-year comparison, read each year separately with the identical filters and a single additive measure grouped by the same date:month. Use date filters >= YYYY-MM-01 and < YYYY-MM-01 of the month after the range, never <=. Use limit 24. Once erp_calculation appears do not issue further reads for the same comparison. For confirmed sales orders use sale.order, state = sale, date_order:month, id:count. ERP compares both reads, computes growth, monthly changes and the contribution of the largest movement, then recalculates without it. Read erp_calculation in the tool result. The server displays the figures. For aggregate answers return only concise qualitative interpretation in the user's language, without numbers, calculations, percentages or tables. For interactive dashboards bind all figures to panels. Never write results in captions.";

fn amount(value: &Json) -> Option<Decimal> {
    match value {
        Json::Number(n) => n.to_string().parse().ok(),
        Json::String(n) => n.parse().ok(),
        _ => None,
    }
}

fn measure(key: &str, model: &str, id: bool) -> String {
    if key == "id:count" {
        if model == "sale.order" {
            return if id {
                "Pesanan penjualan"
            } else {
                "Sales orders"
            }
            .into();
        }
        return if id { "Jumlah data" } else { "Record count" }.into();
    }
    markdown_cell(&key.replace('_', " "))
}

fn cell(value: &Json, id: bool) -> String {
    let value = if value.is_array() { &value[1] } else { value };
    if let Some(n) = amount(value) {
        return label(n, id);
    }
    if value.is_null() {
        return "—".into();
    }
    markdown_cell(
        &value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned)
            .chars()
            .take(100)
            .collect::<String>(),
    )
}

fn rows(data: &Json, id: bool) -> Option<String> {
    let groups = data["groups"].as_array()?;
    let keys = data["groupby"].as_array()?;
    let measures = data["aggregates"].as_array()?;
    let tr = |en, indo| if id { indo } else { en };
    let mut lines = Vec::new();
    if groups.is_empty() {
        return Some(tr("No matching groups.", "Tidak ada grup yang cocok.").into());
    }
    for row in groups.iter().take(12) {
        let mut values = Vec::new();
        for key in keys {
            values.push(cell(&row[key.as_str()?], id));
        }
        for m in measures {
            let key = m.as_str()?;
            values.push(format!(
                "{} **{}**",
                measure(key, data["model"].as_str()?, id),
                cell(&row[key], id)
            ));
        }
        lines.push(values.join(" · "));
    }
    if data["truncated"] != false || groups.len() > lines.len() {
        lines.push(
            tr(
                "Partial view. No total calculated across these rows.",
                "Hanya sebagian grup ditampilkan. Tidak ada penjumlahan atas cuplikan ini.",
            )
            .into(),
        );
    }
    Some(lines.join("\n\n"))
}

// Unknown derived results must not silently fall back to an estimate by the provider.
fn requested(question: &str) -> bool {
    question.contains(['%', '×', '÷'])
        || question.split(|c: char| !c.is_alphabetic()).any(|w| {
            matches!(
                w.to_ascii_lowercase().as_str(),
                "hitung"
                    | "hitungkan"
                    | "persentase"
                    | "persen"
                    | "pertumbuhan"
                    | "kenaikan"
                    | "kontribusi"
                    | "selisih"
                    | "rasio"
                    | "total"
                    | "calculate"
                    | "calculation"
                    | "ratio"
                    | "growth"
                    | "percentage"
                    | "percent"
                    | "difference"
                    | "contribution"
                    | "average"
                    | "sum"
            )
        })
}

// Prose is supplemental. Never extract values from it or accept a number simply
// because the same digits occurred somewhere in a tool result.
fn qualitative(s: &str) -> bool {
    const NUMBERS: &str = "nol satu dua tiga empat lima enam tujuh delapan sembilan sepuluh sebelas belas puluh seratus ratus seribu ribu juta miliar triliun persen setengah separuh lipat zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty thirty forty fifty sixty seventy eighty ninety hundred thousand million billion trillion percent half double doubled twice triple";
    !s.contains(|c: char| c.is_numeric() || matches!(c, '%' | '‰' | '％' | '=' | '|' | '$'))
        && !s
            .to_lowercase()
            .split(|c: char| !c.is_alphabetic())
            .any(|w| NUMBERS.split_ascii_whitespace().any(|number| w == number))
}

#[derive(Default)]
pub(super) struct Figures {
    prior: Option<months::Series>,
    report: Option<String>,
    latest: Option<String>,
    rejected: bool,
    focus: Option<usize>,
    required: bool,
}

impl Figures {
    pub(super) fn new(question: &str, counts_only: bool) -> Self {
        Self {
            focus: months::focus(question),
            required: counts_only || requested(question),
            ..Self::default()
        }
    }

    pub(super) fn comparison(&self) -> Option<&str> {
        self.report.as_deref()
    }

    pub(super) fn rejected(&mut self) {
        self.rejected = true;
        self.latest = None;
        self.report = None;
        self.prior = None;
    }

    pub(super) fn observe(&mut self, result: ToolResult, id: bool, zone: &str) -> ToolResult {
        let data = result.data().value();
        self.rejected = false;
        self.latest = rows(data, id);
        let next = months::Series::read(data, zone);
        self.report = self
            .prior
            .as_ref()
            .zip(next.as_ref())
            .and_then(|(a, b)| a.compare(b, id, self.focus));
        self.prior = next;
        let Some(summary) = self.report.as_ref() else {
            return result;
        };
        // Attach only to the provider's labelled result. Saved queries, the panel data
        // and the source provenance stay unchanged.
        let mut value = data.clone();
        value["erp_calculation"] = Json::String(summary.clone());
        ToolResult::new(
            result.id().clone(),
            LabelledData::new(result.data().source().clone(), value),
            false,
        )
    }

    pub(super) fn finish(&self, answer: &mut String, id: bool) {
        let facts = self.report.as_ref().or(self.latest.as_ref());
        if let Some(facts) = facts {
            let comment = answer.trim();
            let mut rendered = facts.clone();
            if !comment.is_empty() && comment.len() <= 1500 && qualitative(comment) {
                rendered.push_str("\n\n");
                rendered.push_str(comment);
            }
            *answer = rendered;
        } else if (self.rejected || self.required) && !qualitative(answer) {
            *answer = if id {
                "Perhitungan belum dapat diverifikasi. Tentukan ukuran, periode, dan filter agar ERP dapat menghitungnya."
            } else {
                "This calculation could not be verified. Specify the measure, period and filters for ERP to calculate it."
            }.into();
        }
    }

    pub(super) fn check_presentation(&self, name: &str, args: &Json) -> Result<()> {
        if self.latest.is_none() && !self.rejected && !self.required {
            return Ok(());
        }
        // A year is a scope label. A result such as "up 15%" must be data-bound.
        let caption = |s: &str| {
            s.split([' ', '–', '-']).all(|word| {
                let raw = word.trim_matches(|c: char| !c.is_alphanumeric());
                qualitative(word)
                    || (!word.contains(['%', '％', '‰', '='])
                        && raw.parse::<u16>().is_ok_and(|y| (1900..=2200).contains(&y)))
            })
        };
        let invalid = || {
            Error::validation(
                "Bind figures to ERP panels only. Use qualitative text for the analysis.",
            )
        };
        if matches!(name, "compose_ui" | "render_canvas")
            && args["title"].as_str().is_some_and(|s| !caption(s))
        {
            return Err(invalid());
        }
        match name {
            "render_canvas"
                if !matches!(
                    args["canvas_type"].as_str(),
                    Some("chart" | "pivot" | "table" | "dashboard")
                ) =>
            {
                if !qualitative(args["data_json"].as_str().unwrap_or_default())
                    || !qualitative(args["description"].as_str().unwrap_or_default())
                {
                    return Err(invalid());
                }
            }
            "compose_ui" => {
                let nodes: Vec<Json> =
                    serde_json::from_str(args["components_json"].as_str().unwrap_or_default())
                        .map_err(|_| invalid())?;
                for n in nodes {
                    if ["title", "label"]
                        .iter()
                        .filter_map(|key| n[*key].as_str())
                        .chain(
                            n["labels"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Json::as_str),
                        )
                        .any(|s| !caption(s))
                        || ["text", "message", "description"]
                            .iter()
                            .filter_map(|key| n[*key].as_str())
                            .any(|s| !qualitative(s))
                    {
                        return Err(invalid());
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}
