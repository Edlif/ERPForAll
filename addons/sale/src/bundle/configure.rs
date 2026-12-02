// SPDX-License-Identifier: MIT OR Apache-2.0
//! Select one substitution in a quoted package and preview the resulting price.

use super::{amounts, choices, definition, invalid, overflow, quote, relation};
use erp_sdk::{prelude::*, serde_json};

/// One deliberate substitution in the quotation configurator. The selected slot and replacement
/// are validated against the server's current definition again when Apply is pressed.
#[model(name="sale.bundle.configure",description="Configure Package",kind="transient",
    transient_max_age_seconds=3600,company_access=parent(edge="line_id"))]
struct BundleConfigure {
    #[field(
        many2one,
        comodel = "sale.order",
        required = true,
        ondelete = "cascade"
    )]
    order_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "sale.order.line",
        required = true,
        ondelete = "cascade",
        string = "Quotation line"
    )]
    line_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "product.template",
        related = "line_id.product_id.product_tmpl_id"
    )]
    template_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "product.bundle.slot",
        required = true,
        string = "Change component"
    )]
    slot_id: Option<RecId>,
    #[field(many2many, comodel = "product.product", compute = "_compute_options")]
    option_ids: Vec<RecId>,
    #[field(
        many2one,
        comodel = "product.product",
        required = true,
        string = "Replacement"
    )]
    product_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.currency",
        related = "line_id.order_id.currency_id"
    )]
    currency_id: Option<RecId>,
    #[field(
        monetary,
        currency_field = "currency_id",
        compute = "_compute_preview",
        string = "New unit price"
    )]
    new_price: Decimal,
    #[field(
        monetary,
        currency_field = "currency_id",
        compute = "_compute_preview",
        string = "Change per package"
    )]
    price_delta: Decimal,
}

#[methods(BundleConfigure, addon = "sale")]
impl BundleConfigure {
    #[onchange("line_id")]
    async fn _onchange_package(
        this: &RecordSet<BundleConfigure>,
        tx: &mut Transaction,
    ) -> Result<OnchangeResult> {
        let w = this.as_records();
        let parent = w
            .related(tx, "line_id")
            .await?
            .related(tx, "product_id")
            .await?;
        let def = if parent.is_empty() {
            None
        } else {
            definition(tx, &parent).await?
        };
        let first = def.and_then(|d| d.slots.into_iter().find(|s| s.options.len() > 1));
        w.write_base(
            tx,
            RawVals::new().set_cell("slot_id", first.map_or(Cell::Null, |s| Cell::Id(s.id))),
        )
        .await?;
        Self::_onchange_slot(this, tx).await
    }
    #[onchange("slot_id")]
    async fn _onchange_slot(
        this: &RecordSet<BundleConfigure>,
        tx: &mut Transaction,
    ) -> Result<OnchangeResult> {
        let w = this.as_records();
        let line = w.related(tx, "line_id").await?;
        let parent = line.related(tx, "product_id").await?;
        let mut selected = Cell::Null;
        if let Cell::Id(slot) = w.cell(tx, "slot_id").await?
            && !parent.is_empty()
            && let Some(def) = definition(tx, &parent).await?
            && let Some(s) = def.slots.iter().find(|s| s.id == slot)
        {
            let picks = choices(&line.cell(tx, "bundle_choices").await?)?;
            selected = Cell::Id(*picks.get(&slot).unwrap_or(&s.default_product_id));
        }
        w.write_base(tx, RawVals::new().set_cell("product_id", selected))
            .await?;
        Ok(OnchangeResult::none())
    }
    #[compute(depends=["line_id","slot_id"])]
    async fn _compute_options(
        this: &RecordSet<BundleConfigure>,
        tx: &mut Transaction,
        out: &mut Assign<'_, BundleConfigure>,
    ) -> Result<()> {
        for (i, row) in this.as_records().iter().enumerate() {
            let product = row
                .related(tx, "line_id")
                .await?
                .related(tx, "product_id")
                .await?;
            let mut options = vec![];
            if !product.is_empty()
                && let Cell::Id(slot) = row.cell(tx, "slot_id").await?
                && let Some(def) = definition(tx, &product).await?
                && let Some(found) = def.slots.iter().find(|s| s.id == slot)
            {
                for option in &found.options {
                    options.push(
                        RecId::from_real(option.product_id)
                            .ok_or_else(|| invalid("invalid option"))?,
                    );
                }
            }
            out.set(i, BundleConfigure::OPTION_IDS, options)?;
        }
        Ok(())
    }

    #[compute(depends=["line_id","slot_id","product_id"])]
    async fn _compute_preview(
        this: &RecordSet<BundleConfigure>,
        tx: &mut Transaction,
        out: &mut Assign<'_, BundleConfigure>,
    ) -> Result<()> {
        for (i, row) in this.as_records().iter().enumerate() {
            let line = row.related(tx, "line_id").await?;
            let current = if line.is_empty() {
                Decimal::ZERO
            } else {
                amounts::number(&line.cell(tx, "price_unit").await?, "unit price")?
            };
            let mut preview = current;
            if !line.is_empty()
                && let (Cell::Id(slot), Cell::Id(pid)) = (
                    row.cell(tx, "slot_id").await?,
                    row.cell(tx, "product_id").await?,
                )
            {
                let mut picks = choices(&line.cell(tx, "bundle_choices").await?)?;
                picks.insert(slot, pid);
                let order = line.related(tx, "order_id").await?;
                let parent = line.related(tx, "product_id").await?;
                if let Some(head) = amounts::head_for_onchange(tx, line.env(), &order).await?
                    && let Some(def) = definition(tx, &parent).await?
                    && def
                        .slots
                        .iter()
                        .any(|s| s.id == slot && s.options.iter().any(|p| p.product_id == pid))
                {
                    preview = quote(tx, &line, &head, def, &picks).await?.1;
                }
            }
            out.set(i, BundleConfigure::NEW_PRICE, preview)?;
            out.set(
                i,
                BundleConfigure::PRICE_DELTA,
                preview.checked_sub(current).ok_or_else(overflow)?,
            )?;
        }
        Ok(())
    }

    #[method]
    #[rpc(effect=write)]
    async fn action_apply(
        this: &RecordSet<BundleConfigure>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let wizard = this.ensure_one()?.as_records();
        wizard.check_access(tx, erp_sdk::Operation::Write).await?;
        let line = wizard.related(tx, "line_id").await?;
        line.check_access(tx, erp_sdk::Operation::Write).await?;
        let order = line.related(tx, "order_id").await?;
        if wizard.cell(tx, "order_id").await? != Cell::Id(order.int()?) {
            return Err(invalid("choose a line on this quotation"));
        }
        order.lock_for_update(tx, true).await?;
        line.lock_for_update(tx, true).await?;
        let mut current = choices(&line.cell(tx, "bundle_choices").await?)?;
        current.insert(
            relation(&wizard.cell(tx, "slot_id").await?, "slot")?,
            relation(&wizard.cell(tx, "product_id").await?, "replacement")?,
        );
        line.write(
            tx,
            RawVals::new().set_cell(
                "bundle_choices",
                Cell::Json(Arc::new(serde_json::to_value(current).map_err(invalid)?)),
            ),
        )
        .await?;
        Ok(Value::Json(Arc::new(
            serde_json::json!({"type":"ir.actions.act_window_close"}),
        )))
    }
}
