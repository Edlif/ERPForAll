// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use erp_sdk::ValueMap;

fn object<const N: usize>(values: [(&str, Value); N]) -> Value {
    Value::Map(std::sync::Arc::new(
        values.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
    ))
}

async fn sequence_cursors(tx: &mut Transaction) -> Vec<(String, Option<i64>)> {
    tx.query("SELECT sequencename::text,last_value FROM pg_sequences WHERE schemaname=current_schema() AND sequencename ~ '^ir_sequence_[0-9]' UNION ALL SELECT concat('gapless:',id),number_next::bigint FROM ir_sequence WHERE implementation='no_gap' ORDER BY 1",&[])
        .await.unwrap().iter().map(|r|(r.get(0),r.get(1))).collect()
}

#[test]
fn billed_stock_order_adopts_original_items_atomically_and_replays_after_posting() {
    run(async {
        let f = setup().await;
        let system = build_system(f.db.pool().clone(), true);
        let modules =
            ["sale_stock", "trade_history_migration"].map(|name| ModuleName::new(name).unwrap());
        let installation = system
            .button_immediate_install(&system.system_env(Context::new()), &modules)
            .await
            .unwrap();
        assert!(installation.post_commit.is_clean());
        let orm = installation.orm;
        let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
        let env = env_of(&tx, f.company);
        let currency = env
            .records("res.company")
            .unwrap()
            .browse([f.company])
            .unwrap()
            .cell(&mut tx, "currency_id")
            .await
            .unwrap();
        let Cell::Id(currency) = currency else {
            panic!("missing currency")
        };
        let date = "2020-04-06 12:20:30";
        let stamp = erp_fields::DateTime::parse_odoo(date).unwrap();
        let unit = xmlid(&mut tx, "uom", "product_uom_unit").await;
        let commercial_lines = |sale| {
            [f.desk, f.service].map(|product| {
                Command::create(
                    RawVals::new()
                        .set_cell("product_id", Cell::Id(product))
                        .set_cell("product_uom_id", Cell::Id(unit))
                        .set_cell("name", text("Original item"))
                        .set_cell(
                            if sale { "product_uom_qty" } else { "quantity" },
                            Cell::Decimal(Decimal::TWO),
                        )
                        .set_cell("price_unit", Cell::Decimal(Decimal::TEN)),
                )
            })
        };
        let order_id = create(
            &mut tx,
            f.company,
            "sale.order",
            RawVals::new()
                .set_cell("partner_id", Cell::Id(f.customer))
                .set_cell("name", text("Original Sale"))
                .set_cell("date_order", Cell::DateTime(stamp))
                .set_commands("order_line", commercial_lines(true)),
        )
        .await;
        let order = env
            .records("sale.order")
            .unwrap()
            .browse([order_id])
            .unwrap();
        let invoice_id = create(
            &mut tx,
            f.company,
            "account.move",
            RawVals::new()
                .set_cell("move_type", text("out_invoice"))
                .set_cell("ref", text("Original Invoice"))
                .set_cell("partner_id", Cell::Id(f.customer))
                .set_cell(
                    "invoice_date",
                    Cell::Date(erp_fields::Date::parse_odoo("2020-04-07").unwrap()),
                )
                .set_commands("invoice_line_ids", commercial_lines(false)),
        )
        .await;
        let invoice = env
            .records("account.move")
            .unwrap()
            .browse([invoice_id])
            .unwrap();
        let lines = order.related(&mut tx, "order_line").await.unwrap();
        let items = invoice.related(&mut tx, "invoice_line_ids").await.unwrap();
        let mut line_ids = lines.ids();
        line_ids.sort_unstable();
        let mut item_ids = items.ids();
        item_ids.sort_unstable();
        for (model, alias, id) in [
            ("sale.order", "order", order_id),
            ("account.move", "invoice", invoice_id),
            ("sale.order.line", "s1", line_ids[0]),
            ("sale.order.line", "s2", line_ids[1]),
            ("account.move.line", "i1", item_ids[0]),
            ("account.move.line", "i2", item_ids[1]),
        ] {
            tx.execute("INSERT INTO ir_model_data(module,name,model,res_id,noupdate) VALUES('__import__',$1,$2,$3,true)", &[&alias,&model,&id]).await.unwrap();
        }
        let pair = |item, qty| {
            object([
                ("invoice_item", Value::str(item)),
                ("quantity", Value::str(qty)),
            ])
        };
        let original = ValueMap::from([
            ("model".into(), Value::str("sale.order")),
            ("state".into(), Value::str("done")),
            ("external_id".into(), Value::str("__import__.order")),
            ("order_id".into(), Value::Int(order_id)),
            ("company_id".into(), Value::Int(f.company)),
            ("partner_id".into(), Value::Int(f.customer)),
            ("currency_id".into(), Value::Int(currency)),
            ("number".into(), Value::str("Original Sale")),
            ("order_date".into(), Value::str(date)),
            ("line_count".into(), Value::Int(2)),
            ("amount_total".into(), Value::str("40")),
            ("digest".into(), Value::str("f".repeat(64))),
            ("source_has_stock_moves".into(), Value::Bool(true)),
            (
                "invoice_external_id".into(),
                Value::str("__import__.invoice"),
            ),
            ("invoice_reference".into(), Value::str("Original Invoice")),
            ("invoice_date".into(), Value::str("2020-04-07")),
            ("original_invoice_state".into(), Value::str("posted")),
            ("delivered_method".into(), Value::str("stock_move")),
            ("delivered_quantity".into(), Value::str("0")),
            (
                "pairs".into(),
                object([
                    ("__import__.s1", pair("__import__.i1", "2")),
                    ("__import__.s2", pair("__import__.i2", "2")),
                ]),
            ),
        ]);
        let import = env.records("trade.history.receipt").unwrap();
        let mut invalid = original.clone();
        invalid.insert(
            "pairs".into(),
            object([
                ("__import__.s1", pair("__import__.i2", "2")),
                ("__import__.s2", pair("__import__.i1", "2")),
            ]),
        );
        let call = |v: ValueMap| (Value::Map(std::sync::Arc::new(v)),);
        assert!(
            import
                .call::<_, i64>(&mut tx, "restore_invoiced_sale", call(invalid))
                .await
                .is_err()
        );
        assert_eq!(order.cell(&mut tx, "state").await.unwrap(), text("draft"));
        assert_eq!(
            items.cells(&mut tx, "sale_line_id").await.unwrap(),
            [Cell::Null, Cell::Null]
        );
        let mut foreign = original.clone();
        foreign.insert("company_id".into(), Value::Int(f.company + 900));
        let denied = import
            .call::<_, i64>(&mut tx, "restore_invoiced_sale", call(foreign))
            .await
            .unwrap_err();
        assert_eq!(denied.kind(), ErrorKind::Access);
        let before = sequence_cursors(&mut tx).await;
        let bad_item = items.browse([item_ids[1]]).unwrap();
        bad_item
            .write(
                &mut tx,
                RawVals::new().set_cell("product_id", Cell::Id(f.desk)),
            )
            .await
            .unwrap();
        assert!(
            import
                .call::<_, i64>(&mut tx, "restore_invoiced_sale", call(original.clone()))
                .await
                .is_err()
        );
        assert_eq!(
            items.cells(&mut tx, "sale_line_id").await.unwrap(),
            [Cell::Null, Cell::Null]
        );
        assert_eq!(order.cell(&mut tx, "state").await.unwrap(), text("draft"));
        bad_item
            .write(
                &mut tx,
                RawVals::new().set_cell("product_id", Cell::Id(f.service)),
            )
            .await
            .unwrap();
        let receipt = import
            .call::<_, i64>(&mut tx, "restore_invoiced_sale", call(original.clone()))
            .await
            .unwrap();
        assert_eq!(order.cell(&mut tx, "state").await.unwrap(), text("sale"));
        assert_eq!(
            order.cell(&mut tx, "locked").await.unwrap(),
            Cell::Bool(true)
        );
        assert_eq!(invoice.cell(&mut tx, "state").await.unwrap(), text("draft"));
        assert_eq!(
            lines.cells(&mut tx, "qty_delivered_method").await.unwrap(),
            [text("stock_move"), text("stock_move")]
        );
        assert!(
            lines
                .cells(&mut tx, "qty_invoiced")
                .await
                .unwrap()
                .iter()
                .all(|v| *v == Cell::Decimal(Decimal::TWO))
        );
        assert!(
            order
                .call::<(), Value>(&mut tx, "action_create_draft_invoice", ())
                .await
                .is_err()
        );
        assert_eq!(before, sequence_cursors(&mut tx).await);
        invoice
            .call::<(), ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        assert_eq!(
            import
                .call::<_, i64>(&mut tx, "restore_invoiced_sale", call(original.clone()))
                .await
                .unwrap(),
            receipt
        );
        let mut changed = original.clone();
        changed.insert("digest".into(), Value::str("b".repeat(64)));
        assert!(
            import
                .call::<_, i64>(&mut tx, "restore_invoiced_sale", call(changed))
                .await
                .is_err()
        );
        let row=&tx.query("SELECT (SELECT COUNT(*) FROM account_move),(SELECT COUNT(*) FROM stock_picking),(SELECT COUNT(*) FROM sale_invoice_item),(SELECT COUNT(*) FROM trade_history_receipt)",&[]).await.unwrap()[0];
        assert_eq!(
            (
                row.get::<_, i64>(0),
                row.get::<_, i64>(1),
                row.get::<_, i64>(2),
                row.get::<_, i64>(3)
            ),
            (1, 0, 2, 1)
        );
        tx.commit().await.unwrap();
        let mut locked = orm.begin(SUPERUSER_ID).await.unwrap();
        env_of(&locked, f.company)
            .records("sale.order")
            .unwrap()
            .browse([order_id])
            .unwrap()
            .lock_for_update(&mut locked, false)
            .await
            .unwrap();
        let mut competitor = orm.begin(SUPERUSER_ID).await.unwrap();
        let method = env_of(&competitor, f.company)
            .records("trade.history.receipt")
            .unwrap();
        let err = method
            .call::<_, i64>(
                &mut competitor,
                "restore_invoiced_sale",
                call(original.clone()),
            )
            .await
            .expect_err("competing writer must retry");
        assert_eq!(err.kind(), ErrorKind::Lock);
        locked.rollback().await.unwrap();
        assert_eq!(
            method
                .call::<_, i64>(
                    &mut competitor,
                    "restore_invoiced_sale",
                    call(original.clone())
                )
                .await
                .unwrap(),
            receipt
        );
        competitor.commit().await.unwrap();
        let secured = policy_orm(&f.db, &orm).await;
        let mut clerk = secured.begin(UserId::new(f.clerk).unwrap()).await.unwrap();
        let error = env_of(&clerk, f.company)
            .records("trade.history.receipt")
            .unwrap()
            .call::<_, i64>(&mut clerk, "restore_invoiced_sale", call(original))
            .await
            .expect_err("account clerk admitted archival orders");
        assert_eq!(error.kind(), ErrorKind::Access);
    });
}
