// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[test]
fn issued_schedules_keep_the_sales_and_purchasing_posting_vetoes() {
    run(async {
        let f = setup().await;
        let mut tx = f.installed.begin(SUPERUSER_ID).await.unwrap();
        let env = env_of(&tx, f.company);
        let sale = confirmed_sale(&mut tx, f.company, f.customer, f.seller, f.desk).await;
        let action: Value = sale
            .call(&mut tx, "action_create_draft_invoice", ())
            .await
            .unwrap();
        let invoice = opened(&env, action, "account.move");
        let (purchase, bill) = vendor_bill(&f, &mut tx, RawVals::new()).await;

        // A reopened source order must veto both ordinary and archival posting.
        tx.execute(
            "UPDATE sale_order SET state='draft' WHERE id=$1",
            &[&sale.int().unwrap()],
        )
        .await
        .unwrap();
        tx.execute(
            "UPDATE purchase_order SET state='draft' WHERE id=$1",
            &[&purchase.int().unwrap()],
        )
        .await
        .unwrap();
        for (doc, source) in [(invoice, "sales order"), (bill, "purchase order")] {
            let mid = doc.int().unwrap();
            let rows = tx.query("SELECT id, balance::text, amount_currency::text FROM account_move_line WHERE move_id=$1 AND display_type='payment_term'", &[&mid]).await.unwrap();
            assert_eq!(rows.len(), 1);
            let item: i64 = rows[0].get(0);
            let balance: String = rows[0].get(1);
            let foreign: String = rows[0].get(2);
            let head_key = format!("doc{mid}");
            let line_key = format!("line{item}");
            tx.execute(
                "INSERT INTO ir_model_data(module,name,model,res_id) VALUES
                ('schedule_test',$1,'account.move',$2),('schedule_test',$3,'account.move.line',$4)",
                &[&head_key, &mid, &line_key, &item],
            )
            .await
            .unwrap();
            let before = doc.cell(&mut tx, "invoice_date_due").await.unwrap();
            let err = doc
                .call::<_, ()>(
                    &mut tx,
                    "action_post_with_issued_installments",
                    (
                        format!("schedule_test.{head_key}"),
                        "2026-02-18".to_string(),
                        vec![format!("schedule_test.{line_key}")],
                        vec!["2026-02-17".to_string()],
                        vec![balance],
                        vec![foreign],
                    ),
                )
                .await
                .expect_err("A source order in draft vetoes the archival posting");
            assert!(
                err.message().contains(source) && err.message().contains("cannot be posted"),
                "{err}"
            );
            assert_eq!(doc.cell(&mut tx, "state").await.unwrap(), text("draft"));
            assert_eq!(doc.cell(&mut tx, "invoice_date_due").await.unwrap(), before);
            assert_eq!(
                doc.cell(&mut tx, "issued_installments").await.unwrap(),
                Cell::Null
            );
        }
        tx.rollback().await.unwrap();
        drop(tx);
        f.db.cleanup().await.unwrap();
    });
}

#[path = "issued_purchase_origins.rs"]
mod purchase_origins;
