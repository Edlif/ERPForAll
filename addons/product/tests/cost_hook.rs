//! Hook N6: the overridable `_get_standard_price` method and the paths that read cost through it.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

mod support;

use erp_addon_product::{ProductPricelist, ProductProduct, ProductProductMethods};
use erp_sdk::prelude::*;

async fn variant_with_cost(tx: &mut Transaction, cost: Decimal) -> (i64, i64) {
    let env = support::company_env(tx).await;
    let tmpl = env
        .records("product.template")
        .unwrap()
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("name", Cell::Str("Hooked".into()))
                    .set_cell("standard_price", Cell::Decimal(cost)),
            ],
        )
        .await
        .unwrap();
    let tmpl_id = tmpl.rec_ids()[0].get();
    let domain = Domain::condition("product_tmpl_id", Operator::Eq, tmpl_id).unwrap();
    let variant = env
        .records("product.product")
        .unwrap()
        .search(tx, &domain)
        .await
        .unwrap();
    (tmpl_id, variant.rec_ids()[0].get())
}

/// stock receipt itself belongs to M7)
#[tokio::test]
async fn a_later_addon_supplies_the_cost_without_writing_the_row() {
    let h = support::base_harness().await;
    support::seed_company(&h, "Hook Company").await;
    let mut tx = h.begin().await.unwrap();
    let stored = Decimal::new(1000, 2);
    let (tmpl_id, variant_id) = variant_with_cost(&mut tx, stored).await;
    let env = support::company_env(&mut tx).await;
    let plain = env
        .records("product.product")
        .unwrap()
        .browse(vec![variant_id])
        .unwrap();
    let plain_set = RecordSet::<ProductProduct>::try_from(plain.clone()).unwrap();

    // without a provider the stored company-dependent cost is returned
    assert_eq!(
        plain_set._get_standard_price(&mut tx).await.unwrap(),
        vec![stored]
    );

    // with the provider the override answers, through `sup` for everything else
    let probed = plain.with_context([("test_cost_probe", Value::Int(4250))]);
    let probed_set = RecordSet::<ProductProduct>::try_from(probed).unwrap();
    assert_eq!(
        probed_set._get_standard_price(&mut tx).await.unwrap(),
        vec![Decimal::new(4250, 2)]
    );

    // the product row was never written by the provider
    assert_eq!(
        plain.cell(&mut tx, "standard_price").await.unwrap(),
        Cell::Decimal(stored)
    );

    // the template cost reads through the same method
    let tmpl = env
        .records("product.template")
        .unwrap()
        .with_context([("test_cost_probe", Value::Int(4250))])
        .browse(vec![tmpl_id])
        .unwrap();
    assert_eq!(
        tmpl.cell(&mut tx, "standard_price").await.unwrap(),
        Cell::Decimal(Decimal::new(4250, 2))
    );
}

/// The pricelist cost base reads through the hook and never falls back to the template cost
#[tokio::test]
async fn the_pricelist_cost_base_uses_the_hook() {
    let h = support::base_harness().await;
    support::seed_company(&h, "Hook Company").await;
    let mut tx = h.begin().await.unwrap();
    let (_tmpl_id, variant_id) = variant_with_cost(&mut tx, Decimal::ZERO).await;
    let env = support::company_env(&mut tx).await;
    let pl = env
        .records("product.pricelist")
        .unwrap()
        .create(
            &mut tx,
            vec![RawVals::new().set_cell("name", Cell::Str("Cost PL".into()))],
        )
        .await
        .unwrap();
    env.records("product.pricelist.item")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("pricelist_id", Cell::Id(pl.rec_ids()[0].get()))
                    .set_cell("base", Cell::Str("standard_price".into()))
                    .set_cell("compute_price", Cell::Str("discount".into()))
                    .set_cell("price_discount", Cell::Decimal(Decimal::ZERO)),
            ],
        )
        .await
        .unwrap();

    // a stored cost of 0 stays 0: it is not replaced by another value
    let plain = RecordSet::<ProductPricelist>::try_from(pl.clone()).unwrap();
    let price =
        ProductPricelist::get_product_price(&plain, &mut tx, variant_id, Decimal::ONE, None)
            .await
            .unwrap();
    assert_eq!(price, Decimal::ZERO);

    // with the provider the rule is priced from the supplied cost
    let probed = RecordSet::<ProductPricelist>::try_from(
        pl.with_context([("test_cost_probe", Value::Int(4250))]),
    )
    .unwrap();
    let price =
        ProductPricelist::get_product_price(&probed, &mut tx, variant_id, Decimal::ONE, None)
            .await
            .unwrap();
    assert_eq!(price, Decimal::new(4250, 2));
}

#[tokio::test]
async fn a_shared_variants_exact_cost_and_template_inverse_follow_the_active_company() {
    let h = support::base_harness().await;
    let a = support::seed_company(&h, "First").await;
    let b = support::seed_company(&h, "Second").await;
    let mut tx = h.begin().await.unwrap();
    tx.env()
        .records("decimal.precision")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("name", Cell::Str("Product Price".into()))
                    .set_cell("digits", Cell::Int(5)),
            ],
        )
        .await
        .unwrap();
    let (template, variant) = variant_with_cost(&mut tx, Decimal::new(1_234_567, 5)).await;
    let first = tx.env().with_company(a).unwrap();
    let second = tx.env().with_company(b).unwrap();
    let in_a = first
        .records("product.template")
        .unwrap()
        .browse([template])
        .unwrap();
    let in_b = second
        .records("product.template")
        .unwrap()
        .browse([template])
        .unwrap();
    let product_a = first
        .records("product.product")
        .unwrap()
        .browse([variant])
        .unwrap();
    let product_b = second
        .records("product.product")
        .unwrap()
        .browse([variant])
        .unwrap();
    let amount = Decimal::new(1_234_567, 5);
    assert_eq!(
        in_a.cell(&mut tx, "standard_price").await.unwrap(),
        Cell::Decimal(amount)
    );
    assert_eq!(
        in_b.cell(&mut tx, "standard_price").await.unwrap(),
        Cell::Decimal(Decimal::ZERO)
    );
    in_b.write(
        &mut tx,
        RawVals::new().set_cell("standard_price", Cell::Decimal(Decimal::new(23, 0))),
    )
    .await
    .unwrap();
    let costs: Vec<Decimal> = product_b
        .call(&mut tx, "_get_standard_price", ())
        .await
        .unwrap();
    assert_eq!(costs, [Decimal::new(23, 0)]);
    assert_eq!(
        product_a.cell(&mut tx, "standard_price").await.unwrap(),
        Cell::Decimal(amount)
    );
    assert_eq!(
        in_a.cell(&mut tx, "standard_price").await.unwrap(),
        Cell::Decimal(amount)
    );
    product_b
        .write(
            &mut tx,
            RawVals::new().set_cell("standard_price", Cell::Decimal(Decimal::ZERO)),
        )
        .await
        .unwrap();
    assert_eq!(
        in_b.cell(&mut tx, "standard_price").await.unwrap(),
        Cell::Decimal(Decimal::ZERO)
    );
    assert_eq!(
        in_a.cell(&mut tx, "standard_price").await.unwrap(),
        Cell::Decimal(amount)
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn cost_based_prices_use_the_company_of_the_pricelist_and_vendor_agreement() {
    let h = support::base_harness().await;
    let a = support::seed_company(&h, "First").await;
    let b = support::seed_company(&h, "Second").await;
    let mut tx = h.begin().await.unwrap();
    let (_, variant) = variant_with_cost(&mut tx, Decimal::new(10, 0)).await;
    let first = tx.env().with_company(a).unwrap();
    let second = first.with_company(b).unwrap();
    second
        .records("product.product")
        .unwrap()
        .browse([variant])
        .unwrap()
        .write(
            &mut tx,
            RawVals::new().set_cell("standard_price", Cell::Decimal(Decimal::new(23, 0))),
        )
        .await
        .unwrap();
    let partner = first
        .records("res.partner")
        .unwrap()
        .create(
            &mut tx,
            vec![RawVals::new().set_cell("name", Cell::Str("Supplier".into()))],
        )
        .await
        .unwrap();
    let agreement = second
        .records("product.supplierinfo")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("partner_id", Cell::Id(partner.ids()[0]))
                    .set_cell("company_id", Cell::Id(b))
                    .set_cell("product_id", Cell::Id(variant)),
            ],
        )
        .await
        .unwrap();
    let caller = second.with_company(a).unwrap();
    let agreement = agreement.with_env(caller.clone());
    let _: () = agreement.call(&mut tx, "_compute_price", ()).await.unwrap();
    assert_eq!(
        agreement.cell(&mut tx, "price").await.unwrap(),
        Cell::Decimal(Decimal::new(23, 0))
    );

    let pricelist = second
        .records("product.pricelist")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("name", Cell::Str("Cost".into()))
                    .set_cell("company_id", Cell::Id(b)),
            ],
        )
        .await
        .unwrap();
    second
        .records("product.pricelist.item")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("pricelist_id", Cell::Id(pricelist.ids()[0]))
                    .set_cell("base", Cell::Str("standard_price".into()))
                    .set_cell("compute_price", Cell::Str("discount".into())),
            ],
        )
        .await
        .unwrap();
    let priced = RecordSet::<ProductPricelist>::try_from(pricelist.with_env(caller)).unwrap();
    let cost = ProductPricelist::get_product_price(&priced, &mut tx, variant, Decimal::ONE, None)
        .await
        .unwrap();
    assert_eq!(cost, Decimal::new(23, 0));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn scalar_cost_upgrade_keeps_exact_amounts_for_owned_and_shared_templates() {
    let h = support::base_harness().await;
    let owner = support::seed_company(&h, "Owner").await;
    let other = support::seed_company(&h, "Other").await;
    let mut tx = h.begin().await.unwrap();
    let (_, shared) = variant_with_cost(&mut tx, Decimal::ZERO).await;
    let (owned_template, owned) = variant_with_cost(&mut tx, Decimal::ZERO).await;
    let (_, zero) = variant_with_cost(&mut tx, Decimal::ZERO).await;
    let (_, unset) = variant_with_cost(&mut tx, Decimal::ZERO).await;
    tx.execute(
        "UPDATE product_template SET company_id=$1 WHERE id=$2",
        &[&owner, &owned_template],
    )
    .await
    .unwrap();
    tx.batch(
        "ALTER TABLE product_product ALTER COLUMN standard_price TYPE numeric USING NULL::numeric",
    )
    .await
    .unwrap();
    tx.execute(
        "UPDATE product_product SET standard_price = CASE id
         WHEN $1 THEN 23.456789 WHEN $2 THEN -1.34 ELSE 0 END WHERE id = ANY($3)",
        &[&shared, &owned, &vec![shared, owned, zero]],
    )
    .await
    .unwrap();
    let migrate = include_str!("../migrations/1.11/pre-company-standard-cost.sql");
    let err = tx
        .savepoint(async |tx| {
            tx.execute(
                "UPDATE product_product SET standard_price = 1e-29 WHERE id = $1",
                &[&shared],
            )
            .await?;
            tx.batch(migrate).await
        })
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("outside the exact decimal range"),
        "{err}"
    );
    for _ in 0..2 {
        tx.batch(migrate).await.unwrap();
        let values = tx
            .query(
                "SELECT standard_price FROM product_product WHERE id = ANY($1) ORDER BY id",
                &[&vec![shared, owned, zero, unset]],
            )
            .await
            .unwrap();
        let shared_cells: erp_sdk::serde_json::Value = values[0].get(0);
        assert_eq!(shared_cells[owner.to_string()], "23.456789");
        assert_eq!(shared_cells[other.to_string()], "23.456789");
        let owned_cells: erp_sdk::serde_json::Value = values[1].get(0);
        assert_eq!(
            owned_cells,
            erp_sdk::serde_json::json!({owner.to_string(): "-1.34"})
        );
        let empty: Option<erp_sdk::serde_json::Value> = values[3].get(0);
        assert!(empty.is_none());
        let row = &tx
            .query(
                "SELECT standard_price->>$2::text FROM product_product WHERE id=$1",
                &[&zero, &other.to_string()],
            )
            .await
            .unwrap()[0];
        assert_eq!(row.get::<_, String>(0), "0");
    }
    tx.rollback().await.unwrap();
}
