// SPDX-License-Identifier: MIT OR Apache-2.0
//! Restore the purchase origins of issued bills without generating another bill.
#![allow(
    clippy::too_many_arguments,
    reason = "The issued posting method accepts the typed columns of the original installment schedule."
)]

use erp_addon_account::moves::AccountMove;
use erp_sdk::serde_json::{Value as Json, json};
use erp_sdk::{Operation, prelude::*};
use std::collections::{BTreeMap, BTreeSet};

use crate::direct_bill::authorize_fields;

#[model(name="purchase.bill.origin.receipt", description="Issued Vendor Bill Origin Receipt",
    rec_name="bill_id", company_access=direct(field="company_id", branch="exact", empty="deny"),
    constraints=[("_bill","UNIQUE (bill_id)","An issued bill has one original purchase allocation.")])]
struct BillOriginReceipt {
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "restrict"
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.move",
        required = true,
        ondelete = "restrict"
    )]
    bill_id: Option<RecId>,
    #[field(json, required = true)]
    evidence: Option<Json>,
}

#[extend(AccountMove, addon = "purchase")]
struct BillOrigins {}

#[methods(AccountMove, addon = "purchase")]
impl BillOrigins {
    #[method(override)]
    async fn _check_subledger_change(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
        reverse: bool,
        sup: Super,
    ) -> Result<()> {
        if !reverse && !tx.query(
            "SELECT 1 FROM purchase_bill_origin_receipt WHERE bill_id=ANY($1::int8[]) LIMIT 1",
            &[&this.as_records().ids()],
        ).await?.is_empty() {
            return Err(Error::user("An issued vendor bill with archived purchase origins can only be corrected with a credit note."));
        }
        sup.call(tx, this.as_records(), (reverse,)).await
    }

    /// Adopt every original commercial item on one posted vendor bill. An empty purchase
    /// reference explicitly identifies an independent item such as freight.
    #[method]
    #[rpc(effect=write)]
    async fn action_adopt_issued_purchase_items(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
        document_ref: String,
        item_refs: Vec<String>,
        purchase_line_refs: Vec<String>,
        quantities: Vec<String>,
    ) -> Result<()> {
        Box::pin(adopt(
            tx,
            this.as_records(),
            document_ref,
            item_refs,
            purchase_line_refs,
            quantities,
            None,
        ))
        .await
    }

    /// Bind the original items and post the existing draft using Accounting's verified
    /// installment schedule in the same transaction.
    #[method]
    #[rpc(effect=write)]
    async fn action_post_issued_purchase_items(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
        document_ref: String,
        item_refs: Vec<String>,
        purchase_line_refs: Vec<String>,
        quantities: Vec<String>,
        issued_due: String,
        line_refs: Vec<String>,
        maturities: Vec<String>,
        balances: Vec<String>,
        amounts_currency: Vec<String>,
    ) -> Result<()> {
        Box::pin(adopt(
            tx,
            this.as_records(),
            document_ref,
            item_refs,
            purchase_line_refs,
            quantities,
            Some((
                issued_due,
                line_refs,
                maturities,
                balances,
                amounts_currency,
            )),
        ))
        .await
    }
}
type Terms = (String, Vec<String>, Vec<String>, Vec<String>, Vec<String>);

async fn resolve(
    tx: &mut Transaction,
    model: &str,
    refs: &[String],
) -> Result<BTreeMap<String, i64>> {
    let qualified = refs.iter().all(|v| {
        v.len() <= 512
            && v.split_once('.')
                .is_some_and(|(m, n)| !m.is_empty() && !n.is_empty())
    });
    if !qualified {
        return Err(Error::validation(
            "Each original record needs a qualified external ID.",
        ));
    }
    let rows=tx.query("SELECT e.alias,x.res_id FROM unnest($1::text[]) e(alias)
        JOIN ir_model_data x ON x.module=split_part(e.alias,'.',1) AND x.name=substr(e.alias,strpos(e.alias,'.')+1)
        AND x.model=$2 ORDER BY x.id FOR SHARE OF x",&[&refs,&model]).await?;
    let ids: BTreeMap<String, i64> = rows.into_iter().map(|r| (r.get(0), r.get(1))).collect();
    if ids.len() != refs.len() || ids.values().collect::<BTreeSet<_>>().len() != refs.len() {
        return Err(Error::validation(
            "The external IDs must resolve to distinct original records.",
        ));
    }
    Ok(ids)
}

async fn adopt(
    tx: &mut Transaction,
    bill: &Records,
    reference: String,
    items: Vec<String>,
    purchase: Vec<String>,
    quantities: Vec<String>,
    terms: Option<Terms>,
) -> Result<()> {
    let env = bill.env();
    if !env.su()
        && !(tx.has_group(env, crate::MANAGER_GROUP).await?
            && tx.has_group(env, "account.group_account_manager").await?)
    {
        return Err(Error::access(
            "Restoring issued purchase origins requires Purchase and Accounting Manager access.",
        ));
    }
    bill.ensure_one()?
        .check_access(tx, Operation::Write)
        .await?;
    let count = items.len();
    let limit =
        erp_sdk::params::get_int(tx, &crate::ADDON, crate::direct_bill::SOURCE_LIMIT).await?;
    if count == 0
        || count as i64 > limit
        || purchase.len() != count
        || quantities.len() != count
        || purchase.iter().all(String::is_empty)
    {
        return Err(Error::validation(
            "Supply one quantity and optional purchase origin for every commercial bill item.",
        ));
    }
    tx.savepoint(async |tx| {
        Box::pin(adopt_locked(
            tx, bill, reference, items, purchase, quantities, terms,
        ))
        .await
    })
    .await
}

async fn adopt_locked(
    tx: &mut Transaction,
    bill: &Records,
    reference: String,
    items: Vec<String>,
    purchase: Vec<String>,
    quantities: Vec<String>,
    terms: Option<Terms>,
) -> Result<()> {
    let env = bill.env();
    tx.flush().await?;
    let mid = bill.ids()[0];
    let refs = resolve(tx, "account.move", std::slice::from_ref(&reference)).await?;
    if refs[&reference] != mid {
        return Err(Error::validation(
            "The external bill ID differs from the selection.",
        ));
    }
    bill.lock_for_update(tx, true).await?;
    authorize_fields(
        tx,
        bill,
        &[
            "state",
            "move_type",
            "company_id",
            "partner_id",
            "currency_id",
        ],
    )
    .await?;
    let head = tx
        .query(
            "SELECT m.company_id,m.partner_id,m.currency_id,m.state,m.move_type,
              (SELECT evidence FROM purchase_bill_origin_receipt WHERE bill_id=m.id)
              FROM account_move m WHERE m.id=$1",
            &[&mid],
        )
        .await?;
    let h = head
        .first()
        .ok_or_else(|| Error::validation("The issued vendor bill is unavailable."))?;
    let company = h.get::<_, i64>(0);
    let vendor = h.get::<_, Option<i64>>(1);
    let currency = h.get::<_, i64>(2);
    let state = h.get::<_, String>(3);
    let prior = h.get::<_, Option<Json>>(5);
    let draft = state == "draft";
    if h.get::<_, String>(4) != "in_invoice"
        || vendor.is_none()
        || !(state == "posted" || draft && terms.is_some())
        || terms.is_some() && !draft && prior.is_none()
    {
        return Err(Error::validation(
            "Select the original posted vendor bill, or a draft to post with its issued installments.",
        ));
    }
    let item_ids = resolve(tx, "account.move.line", &items).await?;
    let selected = purchase
        .iter()
        .filter(|s| !s.is_empty())
        .cloned()
        .collect::<Vec<_>>();
    let sources = resolve(tx, "purchase.order.line", &selected).await?;
    let pol = bill
        .env()
        .records("purchase.order.line")?
        .browse(sources.values().copied())?;
    let finance = bill
        .env()
        .records("account.move.line")?
        .browse(item_ids.values().copied())?;
    authorize_fields(
        tx,
        &finance,
        &[
            "move_id",
            "company_id",
            "product_id",
            "product_uom_id",
            "display_type",
            "quantity",
            "discount",
            "price_unit",
            "balance",
            "amount_currency",
            "account_id",
            "tax_ids",
        ],
    )
    .await?;
    authorize_fields(
        tx,
        &pol,
        &[
            "order_id",
            "company_id",
            "product_id",
            "uom_id",
            "qty_to_invoice",
            "display_type",
        ],
    )
    .await?;
    let rows = tx
        .query(
            "SELECT id,order_id FROM purchase_order_line WHERE id=ANY($1::bigint[])",
            &[&pol.ids()],
        )
        .await?;
    let order_of: BTreeMap<i64, i64> = rows.into_iter().map(|r| (r.get(0), r.get(1))).collect();
    let orders = env
        .records("purchase.order")?
        .browse(order_of.values().copied().collect::<BTreeSet<_>>())?;
    authorize_fields(
        tx,
        &orders,
        &["state", "partner_id", "currency_id", "company_id"],
    )
    .await?;
    orders.check_access(tx, Operation::Write).await?;
    orders.lock_for_update(tx, true).await?;
    pol.lock_for_update(tx, true).await?;
    finance.lock_for_update(tx, true).await?;
    if !tx.query("SELECT 1 FROM purchase_order WHERE id=ANY($1::bigint[]) AND
          (state IS DISTINCT FROM 'purchase' OR company_id IS DISTINCT FROM $2 OR partner_id IS DISTINCT FROM $3
           OR currency_id IS DISTINCT FROM $4) LIMIT 1",&[&orders.ids(),&company,&vendor,&currency]).await?.is_empty(){
            return Err(Error::validation("The original purchase order must be confirmed with the same company, vendor and currency."));
        }
    // Only an explicitly paired section or note is provenance. Other document layout can
    // remain independent, as on bills adopted before purchase orders supported text lines.
    let (items_with_source, source_ids): (Vec<_>, Vec<_>) = items
        .iter()
        .zip(&purchase)
        .filter_map(|(item, origin)| sources.get(origin).map(|id| (item_ids[item], *id)))
        .unzip();
    let rows = tx.query(
        "SELECT b.id,b.product_id,b.product_uom_id,b.quantity,b.company_id,b.display_type <> 'product'
         FROM account_move_line b
         LEFT JOIN unnest($2::bigint[], $3::bigint[]) AS binding(item,origin) ON binding.item=b.id
         LEFT JOIN purchase_order_line p ON p.id=binding.origin
         WHERE b.move_id=$1 AND (b.display_type='product' OR (
           b.company_id=p.company_id AND b.display_type IN ('line_note','line_section')
           AND b.display_type=p.display_type AND b.product_id IS NULL
           AND b.product_uom_id IS NULL AND b.account_id IS NULL AND b.quantity=0
           AND COALESCE(b.price_unit,0)=0 AND COALESCE(b.discount,0)=0
           AND COALESCE(b.balance,0)=0 AND COALESCE(b.amount_currency,0)=0
           AND NOT EXISTS (SELECT 1 FROM account_move_line_account_tax_rel t WHERE t.account_move_line_id=b.id)))
         ORDER BY b.id",
        &[&mid,&items_with_source,&source_ids],
    ).await?;
    let layout_ids: BTreeSet<i64> = rows
        .iter()
        .filter(|r| r.get::<_, bool>(5))
        .map(|r| r.get(0))
        .collect();
    let observed: BTreeMap<i64, (Option<i64>, Option<i64>, Decimal, i64)> = rows
        .into_iter()
        .map(|r| (r.get(0), (r.get(1), r.get(2), r.get(3), r.get(4))))
        .collect();
    if observed.keys().copied().collect::<BTreeSet<_>>() != item_ids.values().copied().collect() {
        return Err(Error::validation(
            "The evidence must identify every commercial item on this exact vendor bill.",
        ));
    }
    let rows=tx.query("SELECT id,product_id,uom_id,company_id FROM purchase_order_line WHERE id=ANY($1::bigint[])",&[&pol.ids()]).await?;
    let dims: BTreeMap<i64, (Option<i64>, Option<i64>, i64)> = rows
        .into_iter()
        .map(|r| (r.get(0), (r.get(1), r.get(2), r.get(3))))
        .collect();
    let available: BTreeMap<_, _> = pol
        .ids()
        .into_iter()
        .zip(pol.cells(tx, "qty_to_invoice").await?)
        .collect();
    let mut evidence = BTreeMap::new();
    let mut expected = BTreeMap::new();
    let mut links = Vec::new();
    for ((item, origin), qty) in items.iter().zip(&purchase).zip(&quantities) {
        let q = qty.parse::<Decimal>().map_err(|_| {
            Error::validation("An original billed quantity must be an exact decimal.")
        })?;
        let iid = item_ids[item];
        let (product, uom, quantity, owner) = observed[&iid];
        let sid = sources.get(origin).copied();
        if q != quantity || owner != company {
            return Err(Error::validation(
                "The issued item quantity or company differs from the bill.",
            ));
        }
        if let Some(line) = sid {
            if !layout_ids.contains(&iid)
                && (product.is_none()
                    || uom.is_none()
                    || dims.get(&line) != Some(&(product, uom, company))
                    || q <= Decimal::ZERO)
            {
                return Err(Error::validation(
                    "The original purchase and bill items must share company, product, unit and a positive quantity.",
                ));
            }
            if !layout_ids.contains(&iid)
                && prior.is_none()
                && !matches!(available.get(&line),Some(Cell::Decimal(left)) if *left>=q)
            {
                return Err(Error::validation(
                    "The original billed quantity exceeds the remaining billable order quantity.",
                ));
            }
            expected.insert(iid, line);
            links.push(
                RawVals::new()
                    .set_cell("company_id", Cell::Id(company))
                    .set_cell("order_id", Cell::Id(order_of[&line]))
                    .set_cell("purchase_line_id", Cell::Id(line))
                    .set_cell("bill_id", Cell::Id(mid))
                    .set_cell("bill_line_id", Cell::Id(iid)),
            );
        }
        evidence.insert(item, json!([iid, origin, sid, q.normalize().to_string()]));
    }
    let evidence = json!({"bill":reference,"items":evidence});
    let existing = tx
        .query(
            "SELECT bill_line_id,purchase_line_id FROM purchase_direct_bill_line WHERE bill_id=$1",
            &[&mid],
        )
        .await?;
    if let Some(old) = prior {
        let current: BTreeMap<Option<i64>, i64> =
            existing.into_iter().map(|r| (r.get(0), r.get(1))).collect();
        if state != "posted"
            || old != evidence
            || current.len() != expected.len()
            || expected
                .iter()
                .any(|(item, source)| current.get(&Some(*item)) != Some(source))
        {
            return Err(Error::validation(
                "The posted bill already carries different original purchase evidence.",
            ));
        }
    } else {
        if !existing.is_empty() {
            return Err(Error::validation(
                "This bill already has a purchase association from another workflow.",
            ));
        }
        if !draft {
            check_retroactive(
                tx,
                mid,
                company,
                &expected.keys().copied().collect::<Vec<_>>(),
            )
            .await?;
        }
        // Publish a new tuple version as the normal purchase bill generator does. This also
        // catches concurrent distinct invoices operating under an earlier repeatable-read snapshot.
        tx.execute("UPDATE purchase_order SET write_date=write_date WHERE id=ANY($1::bigint[]) AND company_id=$2",
                       &[&orders.ids(),&company]).await?;
        tx.env()
            .sudo(true)
            .records("purchase.direct.bill.line")?
            .create(tx, links)
            .await?;
        tx.env()
            .sudo(true)
            .records("purchase.bill.origin.receipt")?
            .create(
                tx,
                vec![
                    RawVals::new()
                        .set_cell("company_id", Cell::Id(company))
                        .set_cell("bill_id", Cell::Id(mid))
                        .set_cell("evidence", Cell::Json(Arc::new(evidence))),
                ],
            )
            .await?;
        tx.flush().await?;
        tx.invalidate_records(bill, Some(&["purchase_order_count"]))
            .await?;
        tx.invalidate_records(&orders, Some(&["invoice_status", "invoice_count"]))
            .await?;
        crate::line::invalidate_bill_comparisons(tx).await?;
        if !draft {
            // The reset hook recomputes from all currently posted bills. Binding an
            // existing posted bill requires the same recomputation without a new posting.
            erp_addon_account::budget::avc::restore_commitments_and_refresh_for_reset_moves(
                tx,
                &[mid],
            )
            .await?;
        }
    }
    if let Some((due, refs, dates, balances, foreign)) = terms {
        Box::pin(bill.call::<_, ()>(
            tx,
            "action_post_with_issued_installments",
            (reference, due, refs, dates, balances, foreign),
        ))
        .await?;
    }
    Ok(())
}

async fn check_retroactive(
    tx: &mut Transaction,
    mid: i64,
    company: i64,
    items: &[i64],
) -> Result<()> {
    if !tx.query("SELECT 1 FROM account_move_line child JOIN account_move_line original ON original.id=child.analytic_reversal_line_id
         WHERE original.move_id=$1 LIMIT 1",&[&mid]).await?.is_empty(){
        return Err(Error::validation("A bill with an existing reversal also needs the original credit's purchase origins."));
    }
    if tx.registry().model("stock.posting.book").is_some() && !tx.query(
        "SELECT 1 FROM account_move_line l JOIN product_product v ON v.id=l.product_id JOIN product_template t ON t.id=v.product_tmpl_id
          JOIN account_move m ON m.id=l.move_id WHERE l.id=ANY($1::bigint[]) AND t.is_storable AND EXISTS
          (SELECT 1 FROM stock_posting_book b WHERE b.company_id=$2 AND b.purpose='primary' AND b.published
           AND m.date <@ daterange(b.effective_from,b.effective_to,'[]')) LIMIT 1",&[&items,&company]).await?.is_empty(){
        return Err(Error::validation("Adopt valued inventory items before posting the original bill so that valuation can check its receipt accounting."));
    }
    Ok(())
}
