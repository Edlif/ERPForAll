// SPDX-License-Identifier: MIT OR Apache-2.0
//! Access-scoped material traversal and costing for the manufacturing overview.
use erp_sdk::{prelude::*, serde_json::json};
use std::collections::BTreeSet;

/// Maximum number of material occurrences in a request.
pub const MAX_COMPONENTS: usize = 2048;
/// Maximum supported depth, including the report root.
pub const MAX_DEPTH: usize = 32;

fn invalid(s: &str) -> Error {
    Error::validation(s.to_owned())
}

fn required_quantity(
    qty: Decimal,
    basis: &str,
    output: Decimal,
    batch: Decimal,
) -> Result<Decimal> {
    if batch <= Decimal::ZERO || output <= Decimal::ZERO {
        return Err(invalid(
            "The production definition needs a positive batch quantity.",
        ));
    }
    match basis {
        "fixed" => Ok(qty),
        "variable" => qty
            .checked_mul(output)
            .and_then(|n| n.checked_div(batch))
            .ok_or_else(|| invalid("Required quantity exceeds decimal precision.")),
        _ => Err(invalid("Unsupported manufacturing quantity basis.")),
    }
}
async fn number(r: &Records, tx: &mut Transaction, field: &str) -> Result<Decimal> {
    match r.cell(tx, field).await? {
        Cell::Decimal(n) => Ok(n),
        _ => Err(invalid("A manufacturing quantity is missing.")),
    }
}
async fn text_field(r: &Records, tx: &mut Transaction, field: &str) -> Result<String> {
    match r.cell(tx, field).await? {
        Cell::Str(s) => Ok(s.to_string()),
        _ => Err(invalid("A manufacturing description is missing.")),
    }
}
/// Company and effective date of one bill of materials overview.
pub struct Scope {
    env: Env,
    company: i64,
    day: String,
    root: Option<i64>,
}
impl Scope {
    /// Use the caller's active companies and security context throughout the traversal.
    pub fn new(env: &Env, company: i64, day: Date, root: Option<i64>) -> Result<Self> {
        Ok(Self {
            env: env.with_company(company)?,
            company,
            day: day.to_string(),
            root,
        })
    }

    /// A selected definition, or all effective definitions.
    pub fn root_id(&self) -> Option<i64> {
        self.root
    }

    /// Validate every parent-child edge before expanding or opening a row.
    pub async fn locate(&self, tx: &mut Transaction, root: i64, lines: &[i64]) -> Result<Node> {
        if self.root.is_some_and(|id| id != root) {
            return Err(invalid(
                "This path is outside the selected production definition.",
            ));
        }
        if lines.len() + 3 > MAX_DEPTH {
            return Err(invalid("Invalid bill of materials report path."));
        }
        let mut node = Node::root(self, tx, root).await?;
        for &id in lines {
            let child = self.env.records("mrp.bom.line")?.browse([id])?;
            node = node.child(self, tx, child).await?;
        }
        Ok(node)
    }

    /// Page through authorized effective roots or the material lines of one validated node.
    pub async fn page(
        &self,
        tx: &mut Transaction,
        parent: Option<&Node>,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<Node>, Option<u64>)> {
        let (model, domain) = if let Some(n) = parent {
            let id = n
                .bom
                .as_ref()
                .ok_or_else(|| invalid("This line has no subassembly."))?
                .int()?;
            (
                "mrp.bom.line",
                Domain::from_json(&json!([["bom_id", "=", id]]))?,
            )
        } else {
            ("mrp.bom", self.effective(self.root.map(|id| ("id", id)))?)
        };
        let records = self.env.records(model)?;
        let found = records
            .search_with(
                tx,
                &domain,
                &SearchOptions::new()
                    .order("id")
                    .offset(offset)
                    .limit(limit.saturating_add(1)),
            )
            .await?;
        let mut nodes = Vec::new();
        for record in found.iter().take(limit as usize) {
            nodes.push(if let Some(p) = parent {
                p.child(self, tx, record).await?
            } else {
                Node::root(self, tx, record.int()?).await?
            });
        }
        let remaining = if found.len() as u64 > limit {
            Some(
                records
                    .search_count(tx, &domain, None)
                    .await?
                    .saturating_sub(offset.saturating_add(limit)),
            )
        } else {
            None
        };
        Ok((nodes, remaining))
    }

    fn effective(&self, selector: Option<(&str, i64)>) -> Result<Domain> {
        let mut terms = vec![
            json!(["company_id", "=", self.company]),
            json!(["state", "=", "published"]),
            json!(["effective_from", "<=", self.day]),
            json!("|"),
            json!(["effective_to", "=", false]),
            json!(["effective_to", ">=", self.day]),
        ];
        if let Some((field, id)) = selector {
            terms.push(json!([field, "=", id]));
        }
        Ok(Domain::from_json(&json!(terms))?)
    }
    async fn bom(&self, tx: &mut Transaction, field: &str, id: i64) -> Result<Option<Records>> {
        let records = self
            .env
            .records("mrp.bom")?
            .search_with(
                tx,
                &self.effective(Some((field, id)))?,
                &SearchOptions::new().limit(2),
            )
            .await?;
        if records.len() > 1 {
            return Err(invalid(
                "Multiple effective revisions match the same product.",
            ));
        }
        Ok((!records.is_empty()).then_some(records))
    }
    async fn child_bom(
        &self,
        tx: &mut Transaction,
        line: &Records,
        product: i64,
    ) -> Result<Option<Records>> {
        if text_field(line, tx, "role").await? != "component" {
            return Ok(None);
        }
        if let Cell::Id(explicit) = line.cell(tx, "phantom_bom_id").await? {
            let bom = self.bom(tx, "id", explicit).await?.ok_or_else(|| {
                invalid("A referenced phantom revision is unavailable on the report date.")
            })?;
            return Ok(Some(bom));
        }
        self.bom(tx, "product_id", product).await
    }
    async fn cost(&self, tx: &mut Transaction, product: &Records) -> Result<Decimal> {
        let prices: Vec<Decimal> = product.call(tx, "_get_standard_price", ()).await?;
        match prices.as_slice() {
            [cost] => Ok(*cost),
            _ => Err(invalid("The product cost could not be read.")),
        }
    }

    /// Walk occurrences, including repeated subassemblies. Only leaves add value to the batch.
    async fn materials(
        &self,
        tx: &mut Transaction,
        bom: &Records,
        qty: Decimal,
        budget: &mut usize,
    ) -> Result<Decimal> {
        let mut total = Decimal::ZERO;
        let mut todo = vec![(bom.clone(), qty, BTreeSet::new())];
        while let Some((current, needed, mut ancestry)) = todo.pop() {
            if ancestry.len() >= MAX_DEPTH || !ancestry.insert(current.int()?) {
                return Err(invalid(
                    "Circular or excessively deep production definition.",
                ));
            }
            let batch = number(&current, tx, "quantity").await?;
            let domain = Domain::from_json(&json!([
                ["bom_id", "=", current.int()?],
                ["role", "=", "component"]
            ]))?;
            let rows = self
                .env
                .records("mrp.bom.line")?
                .search_with(tx, &domain, &SearchOptions::new().limit(*budget as u64 + 1))
                .await?;
            *budget=budget.checked_sub(rows.len()).ok_or_else(||invalid("Material roll-up exceeds the supported number of components. Open a lower-level definition."))?;
            for line in rows.iter() {
                let part = line.related(tx, "product_id").await?;
                let quantity = required_quantity(
                    number(&line, tx, "quantity").await?,
                    &text_field(&line, tx, "basis").await?,
                    needed,
                    batch,
                )?;
                if let Some(child) = self.child_bom(tx, &line, part.int()?).await? {
                    todo.push((child, quantity, ancestry.clone()));
                } else {
                    let price = self.cost(tx, &part).await?;
                    total = price
                        .checked_mul(quantity)
                        .and_then(|v| total.checked_add(v))
                        .ok_or_else(|| invalid("Material cost exceeds decimal precision."))?;
                }
            }
        }
        Ok(total)
    }
}

/// A validated occurrence of a material or production definition.
pub struct Node {
    source: Records,
    product: Records,
    bom: Option<Records>,
    qty: Decimal,
    kind: String,
}
impl Node {
    async fn root(scope: &Scope, tx: &mut Transaction, id: i64) -> Result<Self> {
        let bom = scope
            .bom(tx, "id", id)
            .await?
            .ok_or_else(|| invalid("The production definition is unavailable on this date."))?;
        Ok(Self {
            product: bom.related(tx, "product_id").await?,
            qty: number(&bom, tx, "quantity").await?,
            source: bom.clone(),
            bom: Some(bom),
            kind: "Production definition".into(),
        })
    }
    async fn child(&self, scope: &Scope, tx: &mut Transaction, line: Records) -> Result<Self> {
        let parent = self
            .bom
            .as_ref()
            .ok_or_else(|| invalid("This component has no subassembly."))?;
        if line.related(tx, "bom_id").await?.int()? != parent.int()? {
            return Err(invalid(
                "This line does not belong to its parent definition.",
            ));
        }
        let product = line.related(tx, "product_id").await?;
        let bom = scope.child_bom(tx, &line, product.int()?).await?;
        let qty = required_quantity(
            number(&line, tx, "quantity").await?,
            &text_field(&line, tx, "basis").await?,
            self.qty,
            number(parent, tx, "quantity").await?,
        )?;
        Ok(Self {
            kind: text_field(&line, tx, "role").await?,
            source: line,
            product,
            bom,
            qty,
        })
    }
    /// Definition or material-line identity, used by hierarchical report rows.
    pub fn id(&self) -> Result<i64> {
        self.source.int()
    }

    /// Destination of the overview row in the ordinary record form.
    pub fn target(self) -> (&'static str, Records) {
        if let Some(bom) = self.bom {
            ("Production definition", bom)
        } else {
            ("Product", self.product)
        }
    }

    /// Calculate quantities and company-currency costs for this occurrence.
    pub async fn values(
        &self,
        scope: &Scope,
        tx: &mut Transaction,
        root: bool,
        budget: &mut usize,
    ) -> Result<MaterialValues> {
        let value = if let Some(bom) = &self.bom {
            Some(scope.materials(tx, bom, self.qty, budget).await?)
        } else if self.kind == "component" {
            Some(
                scope
                    .cost(tx, &self.product)
                    .await?
                    .checked_mul(self.qty)
                    .ok_or_else(|| invalid("Material cost exceeds decimal precision."))?,
            )
        } else {
            None
        };
        let unit = value.and_then(|v| v.checked_div(self.qty));
        let name = if root {
            text_field(&self.source, tx, "name").await?
        } else {
            text_field(&self.product, tx, "display_name").await?
        };
        let uom = self
            .product
            .related(tx, "product_tmpl_id")
            .await?
            .related(tx, "uom_id")
            .await?;
        let currency = scope
            .env
            .records("res.company")?
            .browse([scope.company])?
            .related(tx, "currency_id")
            .await?;
        let scale = match currency.cell(tx, "decimal_places").await? {
            Cell::Int(n) => u32::try_from(n).map_err(|_| invalid("Invalid currency precision."))?,
            _ => return Err(invalid("Missing currency precision.")),
        };
        Ok(MaterialValues {
            name,
            role: self.kind.replace('_', " "),
            quantity: self.qty,
            unit_name: text_field(&uom, tx, "name").await?,
            unit_cost: unit,
            material_cost: value,
            currency: currency.int()?,
            currency_scale: scale,
            has_definition: self.bom.is_some(),
        })
    }
}

/// Facts of one bill of materials occurrence in the selected company.
pub struct MaterialValues {
    pub name: String,
    pub role: String,
    pub quantity: Decimal,
    pub unit_name: String,
    pub unit_cost: Option<Decimal>,
    pub material_cost: Option<Decimal>,
    pub currency: i64,
    pub currency_scale: u32,
    pub has_definition: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_and_proportional_inputs_scale_independently() {
        assert_eq!(
            required_quantity(6.into(), "variable", 3.into(), 2.into()).unwrap(),
            9.into()
        );
        assert_eq!(
            required_quantity(6.into(), "fixed", 3.into(), 2.into()).unwrap(),
            6.into()
        );
        assert!(required_quantity(6.into(), "variable", 1.into(), 0.into()).is_err());
    }
}

erp_sdk::model_ref!(pub Definition = "mrp.bom");
#[extend(Definition, addon = "mrp_reporting")]
pub struct DefinitionReport;
#[methods(Definition, addon = "mrp_reporting")]
impl DefinitionReport {
    #[method]
    #[rpc(effect=read)]
    async fn action_bom_overview(
        this: &RecordSet<Definition>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let id = this.int()?;
        let company = this.as_records().related(tx, "company_id").await?.int()?;
        let day = match this.cell(tx, "effective_from").await? {
            Cell::Date(d) => d.to_string(),
            _ => return Err(invalid("Select an effective date.")),
        };
        let key = erp_sdk::script::XmlId::parse("mrp_reporting.report_bom")
            .map_err(|_| Error::programming("Invalid report identifier."))?;
        let report = erp_sdk::script::env_ref(tx, this.env(), &key, true)
            .await?
            .ok_or_else(|| Error::missing("Manufacturing overview is unavailable."))?
            .int()?;
        Ok(Value::Json(Arc::new(
            json!({"type":"ir.actions.client","tag":"reporting.report","name":"Bill of Materials Overview","params":{
                "report":report,"options":{"companies":[company],"date":{"mode":"single","preset":"custom","to":day},"provider":{"bom_id":id}}
            }}),
        )))
    }
}
