// SPDX-License-Identifier: MIT OR Apache-2.0
//! Date-effective stock/GL and receipt/bill reconciliation. Read aggregates with the
//! caller's record rules. A manual entry on an inventory account is visible as a difference.
use erp_addon_reporting::{
    definition::ReportDef,
    line::{
        Cell as ReportCell, DrillTarget, ExpandPage, Expansion, Line, LineId, LineKind, Segment,
    },
    options::{ComparisonMode, Options},
    provider::{ProviderSpec, ReportCx, ReportProvider},
};
use erp_sdk::{
    BoxFuture,
    prelude::*,
    serde_json::{Value as Json, json},
};
use std::collections::BTreeMap;
mod aging;

#[derive(Clone, Copy, PartialEq)]
enum Comparison {
    Inventory,
    Clearing,
}
mod inventory {
    erp_addon_reporting::provider_declarations!(super::Comparison::Inventory);
}
mod clearing {
    erp_addon_reporting::provider_declarations!(super::Comparison::Clearing);
}
const INVENTORY: ProviderSpec = ProviderSpec::new("valuation.inventory_gl", 1);
const CLEARING: ProviderSpec = ProviderSpec::new("valuation.receipts_bills", 1);

impl Comparison {
    fn key(self) -> &'static str {
        match self {
            Self::Inventory => "asset_account_id",
            Self::Clearing => "purchase_line_id",
        }
    }
    fn target(self) -> &'static str {
        match self {
            Self::Inventory => "account.account",
            Self::Clearing => "purchase.order.line",
        }
    }
    fn sources(self, company: i64, date: Date) -> [Source; 2] {
        let until = date.to_string();
        let stock = json!([
            ["company_id", "=", company],
            ["recognition_date", "<=", until]
        ]);
        match self {
            Self::Inventory => [
                Source::new(
                    "stock.cost.distribution",
                    "asset_account_id",
                    "value",
                    json!([
                        ["company_id", "=", company],
                        ["recognition_date", "<=", until],
                        ["book_id.purpose", "=", "primary"]
                    ]),
                ),
                Source::new(
                    "account.move.line",
                    "account_id",
                    "balance",
                    json!([
                        ["company_id", "=", company],
                        ["date", "<=", until],
                        ["parent_state", "=", "posted"]
                    ]),
                ),
            ],
            Self::Clearing => [
                Source::new(
                    "stock.cost.distribution",
                    "purchase_line_id",
                    "source_value",
                    json!([
                        ["company_id", "=", company],
                        ["recognition_date", "<=", until],
                        ["book_id.purpose", "=", "primary"],
                        ["event", "in", ["receipt", "vendor_return"]],
                        ["purchase_line_id", ">", 0]
                    ]),
                ),
                Source::new(
                    "stock.cost.bill.clearing",
                    "purchase_line_id",
                    "value",
                    stock,
                ),
            ],
        }
    }

    fn evidence_items(self) -> [&'static str; 3] {
        [
            "source",
            "ledger",
            match self {
                Self::Inventory => "allowances",
                Self::Clearing => "corrections",
            },
        ]
    }

    fn evidence_item(self, target: &DrillTarget) -> Option<&'static str> {
        let [source, ledger, adjustment] = self.evidence_items();
        match target {
            DrillTarget::Cell(0) => Some(source),
            DrillTarget::Cell(1) => Some(ledger),
            DrillTarget::Cell(3) => Some(adjustment),
            DrillTarget::Item(name) => self
                .evidence_items()
                .into_iter()
                .find(|item| name.as_str() == *item),
            _ => None,
        }
    }

    fn drill_action(
        self,
        company: i64,
        date: Date,
        key: i64,
        target: &DrillTarget,
    ) -> Result<Json> {
        let [first, second] = self.sources(company, date);
        let mut source = match self.evidence_item(target) {
            Some("source") => first,
            Some("ledger") => second,
            Some("corrections") => aging::corrections(company, date),
            Some("allowances") => allowances(company, date),
            _ => {
                return Err(Error::validation(
                    "Choose a reconciliation column with source records.",
                ));
            }
        };
        let typed_key = match self {
            Self::Inventory => json!(key),
            Self::Clearing => json!(key.to_string()),
        };
        source.push(json!([source.key, "=", typed_key]))?;
        Ok(json!({
            "type": "ir.actions.act_window",
            "name": "Reconciliation source records",
            "target": "current",
            "res_model": source.model,
            "views": [[false, "list"], [false, "form"]],
            "domain": source.domain,
        }))
    }
}

struct Source {
    model: &'static str,
    key: &'static str,
    amount: &'static str,
    domain: Json,
}
impl Source {
    fn new(model: &'static str, key: &'static str, amount: &'static str, domain: Json) -> Self {
        Self {
            model,
            key,
            amount,
            domain,
        }
    }
    async fn sums(&self, cx: &mut ReportCx<'_>) -> Result<BTreeMap<i64, Decimal>> {
        let limit = cx.bounds().export_max_rows;
        let records = cx.env().records(self.model)?;
        let groups = records
            ._read_group(
                cx.tx(),
                ReadGroup::new(Domain::from_json(&self.domain)?)
                    .groupby([self.key])
                    .aggregates([format!("{}:sum", self.amount)])
                    .limit(limit as u64 + 1),
            )
            .await?;
        if groups.len() > limit {
            return Err(Error::validation(
                "Too many inventory reconciliation groups for this report. Review the reporting limit.",
            ));
        }
        let mut result = BTreeMap::new();
        for row in groups.rows() {
            let key = match row.first() {
                Some(GroupValue::Int(n)) => *n,
                Some(v) => v.record_id().map(|v| v.get()).ok_or_else(|| {
                    Error::validation("Inventory reconciliation group has no record.")
                })?,
                _ => return Err(Error::invariant("Missing reconciliation group.")),
            };
            let amount = match row.get(1) {
                Some(GroupValue::Decimal(d)) => *d,
                Some(GroupValue::Int(n)) => Decimal::from(*n),
                _ => {
                    return Err(Error::invariant(
                        "Inventory reconciliation needs an exact amount.",
                    ));
                }
            };
            result.insert(key, amount);
        }
        Ok(result)
    }
    fn push(&mut self, term: Json) -> Result<()> {
        self.domain
            .as_array_mut()
            .ok_or_else(|| Error::invariant("Invalid reconciliation domain."))?
            .push(term);
        Ok(())
    }
}

async fn authorized_company(cx: &mut ReportCx<'_>, opts: &Options) -> Result<i64> {
    let [company] = opts.companies.as_slice() else {
        return Err(Error::validation(
            "Choose one company to reconcile inventory in its currency.",
        ));
    };
    let env = cx.env().clone();
    if !tx_company(&env, *company)?
        || !cx
            .tx()
            .has_group(&env, "account.group_account_readonly")
            .await?
    {
        return Err(Error::access(
            "Inventory reconciliation requires accounting access in the selected company.",
        ));
    }
    Ok(*company)
}
fn allowances(company: i64, date: Date) -> Source {
    Source::new(
        "stock.cost.allowance",
        "allowance_account_id",
        "amount",
        json!([
            ["company_id", "=", company],
            ["book_id.purpose", "=", "primary"],
            ["date", "<=", date.to_string()]
        ]),
    )
}
fn tx_company(env: &Env, id: i64) -> Result<bool> {
    Ok(env.companies()?.iter().any(|co| co.get() == id))
}

impl ReportProvider for Comparison {
    fn spec(&self) -> &ProviderSpec {
        match self {
            Self::Inventory => &INVENTORY,
            Self::Clearing => &CLEARING,
        }
    }
    fn init_options<'a>(
        &'a self,
        cx: &'a mut ReportCx<'_>,
        report: &'a ReportDef,
        opts: &'a mut Options,
        _strict: bool,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            authorized_company(cx, opts).await?;
            let expected: &[&str] = match self {
                Self::Inventory => &["source", "ledger", "difference", "allowance"],
                Self::Clearing => &[
                    "source",
                    "ledger",
                    "difference",
                    "corrections",
                    "open_qty",
                    "age",
                ],
            };
            if !opts.provider.is_empty()
                || opts.order.is_some()
                || opts.period.from.is_some()
                || opts.comparison != ComparisonMode::None
                || report
                    .columns
                    .iter()
                    .map(|col| col.label.as_str())
                    .ne(expected.iter().copied())
            {
                return Err(Error::validation(
                    "Inventory reconciliation requires the configured columns and one closing date.",
                ));
            }
            Ok(())
        })
    }
    fn lines<'a>(
        &'a self,
        cx: &'a mut ReportCx<'_>,
        report: &'a ReportDef,
        opts: &'a Options,
    ) -> BoxFuture<'a, Result<Expansion>> {
        Box::pin(async move {
            let co = authorized_company(cx, opts).await?;
            let [src, mut dst] = self.sources(co, opts.period.to);
            let mut ageing = if *self == Comparison::Clearing {
                Some(aging::OpenReceipts::read(cx, co, opts.period.to).await?)
            } else {
                None
            };
            let mut left = if let Some(open) = ageing.as_mut() {
                std::mem::take(&mut open.received_values)
            } else {
                src.sums(cx).await?
            };
            let mut allowance = BTreeMap::new();
            if *self == Comparison::Inventory {
                allowance = allowances(co, opts.period.to).sums(cx).await?;
                for key in allowance.keys() {
                    left.entry(*key).or_default();
                }
                // Include configured accounts with no valued moves, to find stray manual GL.
                for model in ["stock.posting.book", "stock.posting.rule"] {
                    let records = cx.env().records(model)?;
                    let purpose = if model == "stock.posting.book" {
                        "purpose"
                    } else {
                        "book_id.purpose"
                    };
                    for field in ["asset_id", "nrv_allowance_id"] {
                        let dom = Domain::from_json(&json!([
                            [purpose, "=", "primary"],
                            ["company_id", "=", co],
                            ["published", "=", true],
                            ["effective_from", "<=", opts.period.to.to_string()],
                            [field, "!=", false]
                        ]))?;
                        let grouped = records
                            ._read_group(
                                cx.tx(),
                                ReadGroup::new(dom)
                                    .groupby([field])
                                    .aggregates(["id:count"]),
                            )
                            .await?;
                        for row in grouped.rows() {
                            if let Some(id) = row.first().and_then(GroupValue::record_id) {
                                left.entry(id.get()).or_default();
                            }
                        }
                    }
                }
                dst.push(json!(["account_id", "in", left.keys().collect::<Vec<_>>()]))?;
            }
            let right = if let Some(open) = ageing.as_mut() {
                std::mem::take(&mut open.billed_values)
            } else {
                dst.sums(cx).await?
            };
            for key in right.keys() {
                left.entry(*key).or_default();
            }
            let env = cx.env().clone();
            let currency = match env
                .records("res.company")?
                .browse([co])?
                .cell(cx.tx(), "currency_id")
                .await?
            {
                Cell::Id(id) => id,
                _ => return Err(Error::validation("Set a company currency.")),
            };
            let scale = match env
                .records("res.currency")?
                .browse([currency])?
                .cell(cx.tx(), "decimal_places")
                .await?
            {
                Cell::Int(n) => {
                    u32::try_from(n).map_err(|_| Error::validation("Invalid currency decimals."))?
                }
                _ => return Err(Error::validation("Missing currency decimals.")),
            };
            let names = if *self == Comparison::Inventory {
                env.records("account.account")?
                    .browse(left.keys().copied())?
                    .read_with(cx.tx(), &["id", "name", "code"], erp_sdk::Load::Raw)
                    .await?
            } else {
                vec![]
            };
            let mut labels = BTreeMap::new();
            for row in names {
                if let (Some(Value::Int(id)), Some(Value::Str(n))) =
                    (row.get("id"), row.get("name"))
                {
                    let code = match row.get("code") {
                        Some(Value::Str(s)) => s.as_ref(),
                        _ => "",
                    };
                    labels.insert(*id, format!("{code} {n}"));
                }
            }
            let root = LineId::root(report.id);
            let mut out = Vec::new();
            for (key, a) in left {
                let b = right.get(&key).copied().unwrap_or_default();
                let corrected = ageing
                    .as_ref()
                    .map(|r| r.corrected(key))
                    .unwrap_or_default();
                let reserve = allowance.get(&key).copied().unwrap_or_default();
                let difference = a
                    .checked_sub(reserve)
                    .and_then(|d| d.checked_sub(b))
                    .and_then(|d| d.checked_add(corrected))
                    .ok_or_else(|| Error::validation("Reconciliation amount overflow."))?;
                if opts.hide_zero
                    && difference.is_zero()
                    && ageing.as_ref().is_none_or(|r| r.open_qty(key).is_zero())
                {
                    continue;
                }
                let label = labels
                    .remove(&key)
                    .unwrap_or_else(|| format!("Purchase line {key}"));
                let mut cells = [a, b, difference]
                    .map(|x| ReportCell::monetary(Some(x), scale, Some(currency)))
                    .to_vec();
                if let Some(ref open) = ageing {
                    cells.extend(open.cells(key, opts.period.to, scale, currency)?);
                } else {
                    cells.push(ReportCell::monetary(Some(reserve), scale, Some(currency)));
                }
                let mut line = Line::new(
                    root.child(Segment::group(self.key(), self.target(), &key.to_string())),
                    label,
                    LineKind::Group,
                    cells
                        .into_iter()
                        .enumerate()
                        .map(|(index, cell)| {
                            cell.with_drillable(
                                self.evidence_item(&DrillTarget::Cell(index)).is_some(),
                            )
                        })
                        .collect(),
                );
                line.caret = self.evidence_items().to_vec();
                out.push(line);
            }
            Ok(Expansion::new(out))
        })
    }
    fn expand<'a>(
        &'a self,
        _cx: &'a mut ReportCx<'_>,
        _report: &'a ReportDef,
        _opts: &'a Options,
        _line: &'a LineId,
        _page: ExpandPage,
    ) -> BoxFuture<'a, Result<Expansion>> {
        Box::pin(async {
            Err(Error::validation(
                "Use the reconciliation line's source or ledger records.",
            ))
        })
    }
    fn drill<'a>(
        &'a self,
        cx: &'a mut ReportCx<'_>,
        report: &'a ReportDef,
        opts: &'a Options,
        line: &'a LineId,
        target: &'a DrillTarget,
    ) -> BoxFuture<'a, Result<Json>> {
        Box::pin(async move {
            let co = authorized_company(cx, opts).await?;
            let [_, seg] = line.segments() else {
                return Err(Error::validation("Choose a reconciliation line."));
            };
            let key = seg
                .value()
                .parse::<i64>()
                .ok()
                .filter(|v| *v > 0)
                .ok_or_else(|| Error::validation("Invalid reconciliation ID."))?;
            if line
                != &LineId::root(report.id).child(Segment::group(
                    self.key(),
                    self.target(),
                    &key.to_string(),
                ))
            {
                return Err(Error::validation("This line belongs to another report."));
            }
            self.drill_action(co, opts.period.to, key, target)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_cell_and_caret_drills_open_scoped_list_and_form_windows() {
        let date = Date::from_days(20);
        let purchase_line = i64::MAX - 1;
        for (report, target, model, group) in [
            (
                Comparison::Inventory,
                0,
                "stock.cost.distribution",
                json!(["asset_account_id", "=", 101]),
            ),
            (
                Comparison::Inventory,
                1,
                "account.move.line",
                json!(["account_id", "=", 101]),
            ),
            (
                Comparison::Inventory,
                3,
                "stock.cost.allowance",
                json!(["allowance_account_id", "=", 101]),
            ),
            (
                Comparison::Clearing,
                0,
                "stock.cost.distribution",
                json!(["purchase_line_id", "=", purchase_line.to_string()]),
            ),
            (
                Comparison::Clearing,
                1,
                "stock.cost.bill.clearing",
                json!(["purchase_line_id", "=", purchase_line.to_string()]),
            ),
            (
                Comparison::Clearing,
                3,
                "stock.cost.bill.variance",
                json!(["purchase_line_id", "=", purchase_line.to_string()]),
            ),
        ] {
            let key = if report == Comparison::Inventory {
                101
            } else {
                purchase_line
            };
            let target = DrillTarget::Cell(target);
            let action = report.drill_action(4, date, key, &target).unwrap();
            assert_eq!(action["type"], "ir.actions.act_window");
            assert_eq!(action["target"], "current");
            assert_eq!(action["res_model"], model);
            assert_eq!(action["views"], json!([[false, "list"], [false, "form"]]));
            let domain = action["domain"].as_array().unwrap();
            assert!(domain.contains(&json!(["company_id", "=", 4])));
            assert_eq!(domain.last(), Some(&group));
            let item = DrillTarget::Item(report.evidence_item(&target).unwrap().to_owned());
            assert_eq!(report.drill_action(4, date, key, &item).unwrap(), action);
        }
    }

    #[test]
    fn derived_reconciliation_cells_have_no_evidence_target() {
        for (report, derived) in [
            (Comparison::Inventory, &[2][..]),
            (Comparison::Clearing, &[2, 4, 5][..]),
        ] {
            for &index in derived {
                let target = DrillTarget::Cell(index);
                assert_eq!(report.evidence_item(&target), None);
                assert!(
                    report
                        .drill_action(4, Date::from_days(20), 101, &target)
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn allowance_and_price_difference_evidence_has_read_only_list_and_form() {
        let xml = include_str!("../views/reconciliation.xml");
        for (id, model) in [
            ("view_cost_allowance", "stock.cost.allowance"),
            ("view_cost_bill_variance", "stock.cost.bill.variance"),
        ] {
            for kind in ["list", "form"] {
                let marker = format!(r#"<record id="{id}_{kind}" model="ir.ui.view">"#);
                let (_, entry) = xml.split_once(&marker).expect("evidence view");
                let (entry, _) = entry.split_once("</record>").unwrap();
                assert!(entry.contains(&format!(r#"<field name="model">{model}</field>"#)));
                assert!(entry.contains(&format!("<{kind} ")));
                assert!(entry.contains(r#"create="false" edit="false" delete="false""#));
                assert!(entry.contains(r#"<field name="amount"/>"#));
            }
        }
    }
}
