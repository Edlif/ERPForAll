// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

async fn postings(tx: &mut Transaction, doc: i64) -> Vec<(i64, i64, Decimal, Decimal)> {
    tx.query(
        "SELECT id,account_id,balance,amount_currency FROM account_move_line
                  WHERE move_id=$1 AND account_id IS NOT NULL ORDER BY id",
        &[&doc],
    )
    .await
    .unwrap()
    .into_iter()
    .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
    .collect()
}

#[test]
fn matching_layout_origins_survive_credit_without_billing_a_section_or_note() {
    run(async {
        let f = setup().await;
        let mut tx = f.installed.begin(SUPERUSER_ID).await.unwrap();
        let env = env_of(&tx, f.company);
        let mut commands = vec![Command::create(
            RawVals::new()
                .set_cell("product_id", Cell::Id(f.desk))
                .set_cell("product_uom_qty", Cell::Decimal(Decimal::TWO))
                .set_cell("price_unit", Cell::Decimal(Decimal::from(100))),
        )];
        for (seq, kind) in [
            (5, "line_section"),
            (8, "line_subsection"),
            (15, "line_note"),
        ] {
            commands.push(Command::create(
                RawVals::new()
                    .set_cell("display_type", text(kind))
                    .set_cell("name", text(kind))
                    .set_cell("sequence", Cell::Int(seq)),
            ));
        }
        let so = create(
            &mut tx,
            f.company,
            "sale.order",
            RawVals::new()
                .set_cell("partner_id", Cell::Id(f.customer))
                .set_cell("company_id", Cell::Id(f.company))
                .set_cell("user_id", Cell::Id(f.seller))
                .set_commands("order_line", commands),
        )
        .await;
        let order = env.records("sale.order").unwrap().browse([so]).unwrap();
        order
            .call::<(), ()>(&mut tx, "action_confirm", ())
            .await
            .unwrap();
        let action: Value = order
            .call(&mut tx, "action_create_draft_invoice", ())
            .await
            .unwrap();
        let invoice = opened(&env, action, "account.move");
        let mid = invoice.int().unwrap();
        let product_total = invoice.cell(&mut tx, "amount_total").await.unwrap();
        assert_eq!(product_total, Cell::Decimal(Decimal::from(200)));
        let original_postings = postings(&mut tx, mid).await;
        assert_eq!(original_postings.len(), 2);
        let rows=tx.query("SELECT id::bigint,display_type,sequence FROM sale_order_line WHERE order_id=$1 AND display_type IS NOT NULL ORDER BY sequence",&[&so]).await.unwrap();
        assert_eq!(rows.len(), 3);
        let model = env.records("account.move.line").unwrap();
        let section = rows[0].get::<_, i64>(0);
        let mut created = Vec::new();
        for row in rows {
            let (sid, kind, seq) = (
                row.get::<_, i64>(0),
                row.get::<_, String>(1),
                row.get::<_, i32>(2),
            );
            let line = model
                .create(
                    &mut tx,
                    vec![
                        RawVals::new()
                            .set_cell("move_id", Cell::Id(mid))
                            .set_cell("display_type", text(&kind))
                            .set_cell("name", text(&kind))
                            .set_cell("sequence", Cell::Int(seq))
                            .set_cell("sale_line_id", Cell::Id(sid)),
                    ],
                )
                .await
                .unwrap();
            let reference = RawVals::new().set_cell("sale_line_id", Cell::Id(sid));
            line.write(&mut tx, reference).await.unwrap();
            assert_eq!(
                line.cell(&mut tx, "sale_line_id").await.unwrap(),
                Cell::Id(sid)
            );
            let balance = line.cell(&mut tx, "balance").await.unwrap();
            assert!(balance == Cell::Null || balance == Cell::Decimal(Decimal::ZERO));
            assert_eq!(line.cell(&mut tx, "account_id").await.unwrap(), Cell::Null);
            created.push((line, sid, kind, seq));
        }
        let wrong = tx
            .savepoint(async |tx| {
                created[2]
                    .0
                    .write(
                        tx,
                        RawVals::new().set_cell("sale_line_id", Cell::Id(section)),
                    )
                    .await
            })
            .await
            .unwrap_err();
        assert_eq!(wrong.kind(), ErrorKind::Validation, "{wrong}");
        let currency = invoice.cell(&mut tx, "currency_id").await.unwrap();
        let other = create(
            &mut tx,
            f.company,
            "res.company",
            RawVals::new()
                .set_cell("name", text("Other legal entity"))
                .set_cell("currency_id", currency),
        )
        .await;
        let cross = tx
            .savepoint(async |tx| {
                tx.execute(
                    "UPDATE sale_order SET company_id=$1 WHERE id=$2",
                    &[&other, &so],
                )
                .await?;
                created[0]
                    .0
                    .write(
                        tx,
                        RawVals::new().set_cell("sale_line_id", Cell::Id(section)),
                    )
                    .await
            })
            .await
            .unwrap_err();
        assert_eq!(cross.kind(), ErrorKind::Validation, "{cross}");
        assert_eq!(
            invoice.cell(&mut tx, "amount_total").await.unwrap(),
            product_total
        );
        assert_eq!(postings(&mut tx, mid).await, original_postings);
        invoice
            .call::<(), ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        assert_eq!(postings(&mut tx, mid).await, original_postings);
        let immutable = tx
            .savepoint(async |tx| {
                created[0]
                    .0
                    .write(tx, RawVals::new().set_cell("sale_line_id", Cell::Null))
                    .await
            })
            .await
            .unwrap_err();
        assert_eq!(immutable.kind(), ErrorKind::UserError, "{immutable}");
        let credit = opened(
            &env,
            invoice.call(&mut tx, "action_reverse", ()).await.unwrap(),
            "account.move",
        );
        let history=tx.query("SELECT s.id::bigint,l.display_type,l.sequence,coalesce(l.balance,0)::text,coalesce(s.qty_invoiced,0)::text
            FROM account_move_line l JOIN sale_invoice_item k ON k.invoice_item_id=l.id JOIN sale_order_line s ON s.id=k.sale_line_id
            WHERE l.move_id=$1 AND s.display_type IS NOT NULL ORDER BY l.sequence",&[&credit.int().unwrap()]).await.unwrap();
        assert_eq!(history.len(), 3);
        for (row, (_, sid, kind, seq)) in history.iter().zip(created) {
            assert_eq!(row.get::<_, i64>(0), sid);
            assert_eq!(row.get::<_, String>(1), kind);
            assert_eq!(row.get::<_, i32>(2), seq);
            for col in [3, 4] {
                assert_eq!(
                    row.get::<_, String>(col).parse::<Decimal>().unwrap(),
                    Decimal::ZERO
                );
            }
        }
        assert_eq!(
            credit.cell(&mut tx, "amount_total").await.unwrap(),
            product_total
        );
        tx.rollback().await.unwrap();
        drop(tx);
        f.db.cleanup().await.unwrap();
    });
}
