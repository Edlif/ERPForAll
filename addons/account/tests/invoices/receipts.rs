// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[tokio::test]
async fn sales_and_purchase_receipts_keep_their_original_ledger_and_reverse_to_credit_notes() {
    let h = harness().await;
    let mut tx = h.begin().await.unwrap();
    posting_groups::seed(&mut tx, false).await;
    let b = books(&mut tx, "Receipt Trading").await;
    let env = tx.env().with_company(b.company).unwrap();
    let baseline: i64 = tx
        .query("SELECT count(*) FROM account_payment", &[])
        .await
        .unwrap()[0]
        .get(0);
    let term_line = |kind: &str, value: &str, days| {
        Command::create(
            RawVals::new()
                .set_cell("value", text(kind))
                .set_cell("value_amount", Cell::Decimal(d(value)))
                .set_cell("nb_days", Cell::Int(days)),
        )
    };
    let term = env
        .records("account.payment.term")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("name", text("Split due dates"))
                    .set_cell("company_id", Cell::Id(b.company))
                    .set_commands(
                        "line_ids",
                        [
                            term_line("percent", "40", 0),
                            term_line("percent", "60", 30),
                        ],
                    ),
            ],
        )
        .await
        .unwrap()
        .int()
        .unwrap();
    for (kind, refund, journal, opposite, product, control, tax, factor) in [
        (
            "out_receipt",
            "out_refund",
            b.sale,
            b.purchase,
            b.income,
            b.receivable,
            b.sale_tax,
            "-1",
        ),
        (
            "in_receipt",
            "in_refund",
            b.purchase,
            b.sale,
            b.expense,
            b.payable,
            b.purchase_tax,
            "1",
        ),
    ] {
        let model = moves(&tx, b.company);
        let vals = || {
            invoice(
                kind,
                b.customer,
                vec![
                    product_line("1", "70", "0", &[tax]),
                    product_line("2", "15", "0", &[tax]),
                ],
            )
            .set_cell("invoice_payment_term_id", Cell::Id(term))
        };
        let wrong = try_create(
            &model,
            &mut tx,
            vals().set_cell("journal_id", Cell::Id(opposite)),
        )
        .await;
        if let Ok(doc) = wrong {
            assert!(
                doc.call::<(), ()>(&mut tx, "action_post", ())
                    .await
                    .is_err(),
                "foreign journal kind cannot post"
            );
        }
        let doc = model.create(&mut tx, vec![vals()]).await.unwrap();
        let id = doc.int().unwrap();
        tx.execute("INSERT INTO ir_model_data(module,name,model,res_id) VALUES ('historic',$1,'account.move',$2)",&[&kind,&id]).await.unwrap();
        assert_eq!(
            doc.cell(&mut tx, "journal_id").await.unwrap(),
            Cell::Id(journal)
        );
        let line_ids = doc.related(&mut tx, "line_ids").await.unwrap().ids();
        let products = doc
            .related(&mut tx, "invoice_line_ids")
            .await
            .unwrap()
            .ids();
        assert_eq!(products.len(), 2);
        let actual = items(&doc, &mut tx).await;
        let sign = d(factor);
        assert_eq!(
            actual
                .iter()
                .filter(|r| r.0 == "product" && r.1 == product)
                .map(|r| r.2)
                .sum::<Decimal>(),
            d("100") * sign
        );
        assert_eq!(
            actual
                .iter()
                .filter(|r| r.0 == "tax")
                .map(|r| r.2)
                .sum::<Decimal>(),
            d("15") * sign
        );
        let dues: Vec<_> = actual
            .iter()
            .filter(|r| r.0 == "payment_term" && r.1 == control)
            .map(|r| r.2)
            .collect();
        assert_eq!(dues.len(), 2);
        assert!(dues.contains(&(-sign * d("46"))) && dues.contains(&(-sign * d("69"))));
        assert_eq!(actual.iter().map(|r| r.2).sum::<Decimal>(), Decimal::ZERO);
        doc.call::<(), ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        assert_eq!(doc.cell(&mut tx, "move_type").await.unwrap(), text(kind));
        assert_eq!(decimal(&doc, &mut tx, "amount_residual").await, d("115"));
        assert_eq!(doc.cell(&mut tx, "state").await.unwrap(), text("posted"));
        assert_eq!(
            doc.related(&mut tx, "line_ids").await.unwrap().ids(),
            line_ids
        );
        assert_eq!(
            doc.related(&mut tx, "invoice_line_ids")
                .await
                .unwrap()
                .ids(),
            products
        );
        let original: i64 = tx
            .query(
                "SELECT res_id::int8 FROM ir_model_data WHERE module='historic' AND name=$1",
                &[&kind],
            )
            .await
            .unwrap()[0]
            .get(0);
        assert_eq!(original, id);
        assert!(
            matches!(doc.cell(&mut tx,"name").await.unwrap(),Cell::Str(number) if !number.is_empty() && number.as_ref()!="/")
        );
        let Value::Map(action) = doc
            .call::<(), Value>(&mut tx, "action_reverse", ())
            .await
            .unwrap()
        else {
            panic!("Expected credit-note action")
        };
        let Some(Value::Int(reversed)) = action.get("res_id") else {
            panic!("Expected reversal id")
        };
        let credit = model.browse([*reversed]).unwrap();
        assert_eq!(
            credit.cell(&mut tx, "move_type").await.unwrap(),
            text(refund)
        );
        credit
            .call::<(), ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        assert_eq!(decimal(&credit, &mut tx, "amount_total").await, d("115"));
    }
    let after: i64 = tx
        .query("SELECT count(*) FROM account_payment", &[])
        .await
        .unwrap()[0]
        .get(0);
    assert_eq!(baseline, after);
    tx.rollback().await.unwrap();
    drop(tx);
    h.cleanup().await.unwrap();
}
