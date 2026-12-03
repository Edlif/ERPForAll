// SPDX-License-Identifier: MIT OR Apache-2.0
//! The standard-cost bridge may reclassify unbooked stock, but may not leave an existing
//! valuation journal or FIFO/average state behind when quantities change.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

mod common;

use erp_sdk::prelude::*;

#[tokio::test]
async fn an_existing_valuation_source_requires_the_primary_two_sided_writer() {
    let h = common::harness().await;
    let mut tx = h.begin().await.unwrap();
    common::seed(&mut tx).await;
    tx.batch(
        "UPDATE product_category SET property_cost_method = jsonb_build_object('101','standard'::text) WHERE id = 101;
         UPDATE product_template SET categ_id = 101 WHERE id IN (101,102);
         UPDATE product_product SET standard_price = jsonb_build_object('101', (CASE id WHEN 101 THEN 8 ELSE 16 END)::text)
         WHERE id IN (101,102);",
    ).await.unwrap();
    let env = tx.env().with_company(101).unwrap();
    let model = env.records("stock.bundle.order").unwrap();
    let draft = tx
        .new_record(
            &model,
            RawVals::new().set_cell("company_id", Cell::Id(101)),
            None,
            None,
        )
        .await
        .unwrap();
    let signed = (vec![101_i64, 102], vec![Decimal::from(-2), Decimal::ONE]);
    draft
        .call::<_, ()>(&mut tx, "_check_bundle_value", signed.clone())
        .await
        .unwrap();
    common::source(&mut tx, "published").await;
    let error = draft
        .call::<_, ()>(&mut tx, "_check_bundle_value", signed)
        .await
        .expect_err("a protected product cannot post a stock-only transfer");
    assert!(error.to_string().contains("published valuation"), "{error}");
}
