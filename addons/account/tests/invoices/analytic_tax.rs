// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[tokio::test]
async fn tax_lines_follow_effective_dimensions_only_for_analytic_taxes() {
    let h = harness().await;
    let mut tx = h.begin().await.unwrap();
    posting_groups::seed(&mut tx, true).await;
    let b = books(&mut tx, "Analytic tax groups").await;
    let env = tx.env().with_company(b.company).unwrap();
    let plan = env
        .records("account.analytic.plan")
        .unwrap()
        .create(
            &mut tx,
            vec![RawVals::new().set_cell("name", text("Department"))],
        )
        .await
        .unwrap()
        .int()
        .unwrap();
    let centers = env
        .records("account.analytic.account")
        .unwrap()
        .create(
            &mut tx,
            ["West", "East"]
                .iter()
                .map(|name| {
                    RawVals::new()
                        .set_cell("name", text(name))
                        .set_cell("company_id", Cell::Id(b.company))
                        .set_cell("plan_id", Cell::Id(plan))
                })
                .collect(),
        )
        .await
        .unwrap()
        .ids();
    let vat = env
        .records("account.tax")
        .unwrap()
        .browse([b.sale_tax])
        .unwrap();
    vat.write(
        &mut tx,
        RawVals::new().set_cell("analytic", Cell::Bool(true)),
    )
    .await
    .unwrap();
    let ordinary = tax(
        &mut tx,
        b.company,
        "Standard charge",
        "3",
        "sale",
        b.sale_tax_account,
    )
    .await;
    let lines = || {
        [
            ("100", centers[0], true),
            ("200", centers[1], false),
            ("100", centers[0], false),
        ]
        .into_iter()
        .map(|(price, center, legacy)| {
            let Command::Create(v) = product_line("1", price, "0", &[b.sale_tax, ordinary]) else {
                unreachable!()
            };
            let vals = if legacy {
                v.set_cell("analytic_account_id", Cell::Id(center))
            } else {
                v.set_cell(
                    "analytic_distribution",
                    Cell::Json(Arc::new(
                        erp_sdk::serde_json::json!({center.to_string():100}),
                    )),
                )
            };
            Command::create(vals)
        })
        .collect::<Vec<_>>()
    };
    let move_model = moves(&tx, b.company);
    for (kind, sign) in [("out_invoice", -1), ("out_refund", 1)] {
        let doc = move_model
            .create(&mut tx, vec![invoice(kind, b.customer, lines())])
            .await
            .unwrap();
        let mid = doc.int().unwrap();
        let sql = "SELECT l.id::int8,r.tax_id::int8,l.balance,coalesce(l.analytic_account_id::text,(select key from jsonb_object_keys(l.analytic_distribution) as key limit 1)) AS center FROM account_move_line l JOIN account_tax_repartition_line r ON r.id=l.tax_repartition_line_id WHERE l.move_id=$1 ORDER BY l.id";
        let rows = tx.query(sql, &[&mid]).await.unwrap();
        assert_eq!(rows.len(), 3);
        let original = rows
            .iter()
            .map(|r| {
                (
                    r.get::<_, i64>(0),
                    r.get::<_, i64>(1),
                    r.get::<_, Decimal>(2),
                    r.get::<_, Option<String>>(3),
                )
            })
            .collect::<Vec<_>>();
        let mut expected = std::collections::BTreeMap::from([
            (Some(centers[0].to_string()), d("30") * Decimal::from(sign)),
            (Some(centers[1].to_string()), d("30") * Decimal::from(sign)),
        ]);
        for (_, tax, amount, center) in &original {
            if *tax == ordinary {
                assert!(center.is_none());
                assert_eq!(*amount, d("12") * Decimal::from(sign));
            } else {
                assert_eq!(Some(*amount), expected.remove(center));
            }
        }
        assert!(expected.is_empty());
        let goods = doc.related(&mut tx, "invoice_line_ids").await.unwrap();
        goods
            .browse([goods.ids()[0]])
            .unwrap()
            .write(
                &mut tx,
                RawVals::new().set_cell("analytic_account_id", Cell::Id(centers[1])),
            )
            .await
            .unwrap();
        let after = tx.query(sql, &[&mid]).await.unwrap();
        assert_eq!(after.len(), 3);
        for (r, (id, tax, _, center)) in after.iter().zip(&original) {
            assert_eq!(r.get::<_, i64>(0), *id);
            let value = if *tax == ordinary {
                "12"
            } else if *center == Some(centers[0].to_string()) {
                "15"
            } else {
                "45"
            };
            assert_eq!(r.get::<_, Decimal>(2), d(value) * Decimal::from(sign));
        }
        doc.call::<(), ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        assert_eq!(
            tx.query(sql, &[&mid])
                .await
                .unwrap()
                .iter()
                .map(|r| r.get::<_, i64>(0))
                .collect::<Vec<_>>(),
            original.iter().map(|r| r.0).collect::<Vec<_>>()
        );
    }
}
