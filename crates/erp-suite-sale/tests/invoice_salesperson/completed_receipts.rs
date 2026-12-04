// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use erp_sdk::ValueMap;

fn map(values: impl IntoIterator<Item = (String, Value)>) -> Value {
    Value::Map(std::sync::Arc::new(values.into_iter().collect()))
}

async fn stage(
    tx: &mut Transaction,
    env: &Env,
    f: &Fixture,
    product: i64,
    name: &str,
    when: &str,
) -> (i64, ValueMap) {
    stage_for_order(tx, env, f, product, name, when, None).await
}

pub(super) async fn stage_for_order(
    tx: &mut Transaction,
    env: &Env,
    f: &Fixture,
    product: i64,
    name: &str,
    when: &str,
    purchase_number: Option<&str>,
) -> (i64, ValueMap) {
    let mut picking = RawVals::new();
    if let Some(number) = purchase_number {
        picking.insert("origin".into(), text(number));
        picking.insert("partner_id".into(), Cell::Id(f.vendor));
    }
    let route=&tx.query("SELECT in_type_id,lot_stock_id FROM stock_warehouse WHERE company_id=$1 ORDER BY id LIMIT 1",&[&f.company]).await.unwrap()[0];
    let operation: i64 = route.get(0);
    let dest: i64 = route.get(1);
    let source = xmlid(tx, "stock", "stock_location_suppliers").await;
    let unit = xmlid(tx, "uom", "product_uom_unit").await;
    let stamp = erp_fields::DateTime::parse_odoo(when).unwrap();
    let line = |amount: Decimal| {
        Command::Create(
            RawVals::new()
                .set_cell("company_id", Cell::Id(f.company))
                .set_cell("product_id", Cell::Id(product))
                .set_cell("uom_id", Cell::Id(unit))
                .set_cell("product_uom_qty", Cell::Decimal(amount))
                .set_cell("location_id", Cell::Id(source))
                .set_cell("location_dest_id", Cell::Id(dest))
                .set_cell("date", Cell::DateTime(stamp)),
        )
    };
    let head = create(
        tx,
        f.company,
        "stock.picking",
        picking
            .set_cell("name", text(name))
            .set_cell("priority", text("1"))
            .set_cell("company_id", Cell::Id(f.company))
            .set_cell("picking_type_id", Cell::Id(operation))
            .set_cell("location_id", Cell::Id(source))
            .set_cell("location_dest_id", Cell::Id(dest))
            .set_cell("scheduled_date", Cell::DateTime(stamp))
            .set_commands(
                "move_ids",
                vec![line(Decimal::new(2, 1)), line(Decimal::new(3, 1))],
            ),
    )
    .await;
    let picking = env
        .records("stock.picking")
        .unwrap()
        .browse([head])
        .unwrap();
    picking
        .call::<_, ()>(tx, "action_assign", ())
        .await
        .unwrap();
    let rows = tx
        .query(
            "SELECT m.id,d.id,m.product_uom_qty::text FROM stock_move m
         JOIN stock_move_line d ON d.move_id=m.id WHERE m.picking_id=$1 ORDER BY m.id",
            &[&head],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    let mut aliases = vec![(name.to_string(), "stock.picking", head)];
    let mut pairs = Vec::new();
    for (i, row) in rows.into_iter().enumerate() {
        let m = format!("{name}_m{i}");
        let d = format!("{name}_d{i}");
        let qty: String = row.get(2);
        aliases.extend([
            (m.clone(), "stock.move", row.get(0)),
            (d.clone(), "stock.move.line", row.get(1)),
        ]);
        pairs.push((
            format!("__import__.{m}"),
            map([
                (
                    "detail_external_id".into(),
                    Value::str(format!("__import__.{d}")),
                ),
                ("product_id".into(), Value::Int(product)),
                ("uom_id".into(), Value::Int(unit)),
                ("quantity".into(), Value::str(qty)),
            ]),
        ));
    }
    for (alias, model, id) in aliases {
        tx.execute("INSERT INTO ir_model_data(module,name,model,res_id,noupdate) VALUES('__import__',$1,$2,$3,true)",&[&alias,&model,&id]).await.unwrap();
    }
    let proof = ValueMap::from([
        ("company_id".into(), Value::Int(f.company)),
        ("number".into(), Value::str(name)),
        ("location_id".into(), Value::Int(source)),
        ("location_dest_id".into(), Value::Int(dest)),
        ("picking_type_id".into(), Value::Int(operation)),
        (
            "external_id".into(),
            Value::str(format!("__import__.{name}")),
        ),
        ("scheduled_date".into(), Value::str(when)),
        ("completed_at".into(), Value::str(when)),
        ("source_digest".into(), Value::str("a".repeat(64))),
        ("lines".into(), map(pairs)),
    ]);
    (head, proof)
}

fn call(data: ValueMap) -> (Value,) {
    (Value::Map(std::sync::Arc::new(data)),)
}

#[test]
fn original_consumable_receipts_keep_two_periods_and_reject_unproven_completion() {
    run(async {
        let f = setup().await;
        let system = build_system(f.db.pool().clone(), true);
        let modules =
            ["stock_account", "trade_history_migration"].map(|n| ModuleName::new(n).unwrap());
        let installed = system
            .button_immediate_install(&system.system_env(Context::new()), &modules)
            .await
            .unwrap();
        assert!(installed.post_commit.is_clean());
        let orm = installed.orm;
        let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
        let env = env_of(&tx, f.company);
        let import = env.records("trade.history.receipt").unwrap();
        let method = "restore_completed_receipt";
        let mut saved = Vec::new();
        for (number, when) in [
            ("original_january", "2020-01-31 23:59:41"),
            ("original_february", "2020-02-01 00:00:03"),
        ] {
            let (id, proof) = stage(&mut tx, &env, &f, f.desk, number, when).await;
            let cursor = super::invoiced_history::sequence_cursors(&mut tx).await;
            let baseline = super::invoiced_history::stock_outputs(&mut tx).await;
            let mut mismatch = proof.clone();
            let Some(Value::Map(lines)) = mismatch.get_mut("lines") else {
                panic!("missing fixture lines")
            };
            let Value::Map(detail) = std::sync::Arc::make_mut(lines).values_mut().last().unwrap()
            else {
                panic!("missing detail")
            };
            std::sync::Arc::make_mut(detail).insert("quantity".into(), Value::str("3.00001"));
            assert!(
                import
                    .call::<_, i64>(&mut tx, method, call(mismatch))
                    .await
                    .is_err()
            );
            let open = env.records("stock.picking").unwrap().browse([id]).unwrap();
            assert_eq!(open.cell(&mut tx, "state").await.unwrap(), text("assigned"));
            assert_eq!(open.cell(&mut tx, "date_done").await.unwrap(), Cell::Null);
            let receipt = import
                .call::<_, i64>(&mut tx, method, call(proof.clone()))
                .await
                .unwrap();
            assert_eq!(
                receipt,
                import
                    .call::<_, i64>(&mut tx, method, call(proof.clone()))
                    .await
                    .unwrap()
            );
            assert_eq!(open.cell(&mut tx, "priority").await.unwrap(), text("1"));
            let stamp = erp_fields::DateTime::parse_odoo(when).unwrap();
            let checked = &tx.query(
                "SELECT count(*)::int8 FROM stock_picking p JOIN stock_move m ON m.picking_id=p.id
                 JOIN stock_move_line d ON d.move_id=m.id WHERE p.id=$1 AND p.state='done'
                 AND p.date_done=$2 AND m.state='done' AND m.date=$2 AND m.done_at=$2
                 AND d.membership='done' AND d.done_at=$2 AND d.picked
                 AND p.write_date>$2 AND d.write_date>$2", &[&id,&stamp],
            ).await.unwrap()[0];
            assert_eq!(checked.get::<_, i64>(0), 2);
            assert_eq!(
                baseline,
                super::invoiced_history::stock_outputs(&mut tx).await
            );
            assert_eq!(
                cursor,
                super::invoiced_history::sequence_cursors(&mut tx).await
            );
            let mut conflicting = proof.clone();
            conflicting.insert("completed_at".into(), Value::str("2020-02-03 12:00:00"));
            assert!(
                import
                    .call::<_, i64>(&mut tx, method, call(conflicting))
                    .await
                    .is_err()
            );
            saved.push((receipt, proof));
        }
        let storable = create(
            &mut tx,
            f.company,
            "product.product",
            RawVals::new()
                .set_cell("name", text("Tracked on hand"))
                .set_cell("type", text("consu"))
                .set_cell("is_storable", Cell::Bool(true)),
        )
        .await;
        let (physical_id, physical) = stage(
            &mut tx,
            &env,
            &f,
            storable,
            "storable_receipt",
            "2020-03-12 13:14:15",
        )
        .await;
        let before = super::invoiced_history::stock_outputs(&mut tx).await;
        assert!(
            import
                .call::<_, i64>(&mut tx, method, call(physical))
                .await
                .is_err()
        );
        assert_eq!(
            before,
            super::invoiced_history::stock_outputs(&mut tx).await
        );
        let regular = env
            .records("stock.picking")
            .unwrap()
            .browse([physical_id])
            .unwrap();
        regular
            .call::<_, ()>(&mut tx, "button_validate", ())
            .await
            .unwrap();
        let live=&tx.query("SELECT date_done=(transaction_timestamp() AT TIME ZONE 'UTC') FROM stock_picking WHERE id=$1",&[&physical_id]).await.unwrap()[0];
        assert!(live.get::<_, bool>(0));
        let (pending, candidate) = stage(
            &mut tx,
            &env,
            &f,
            f.desk,
            "original_march",
            "2020-03-12 13:14:15",
        )
        .await;
        tx.commit().await.unwrap();
        drop(tx);
        let mut first = orm.begin(SUPERUSER_ID).await.unwrap();
        let winner = env_of(&first, f.company)
            .records("trade.history.receipt")
            .unwrap();
        let first_id = winner
            .call::<_, i64>(&mut first, method, call(candidate.clone()))
            .await
            .unwrap();
        let mut concurrent = orm.begin(SUPERUSER_ID).await.unwrap();
        concurrent
            .execute("SET LOCAL lock_timeout='80ms'", &[])
            .await
            .unwrap();
        let other = env_of(&concurrent, f.company)
            .records("trade.history.receipt")
            .unwrap();
        let blocked = other
            .call::<_, i64>(&mut concurrent, method, call(candidate.clone()))
            .await
            .unwrap_err();
        assert_eq!(blocked.kind(), ErrorKind::Lock);
        concurrent.rollback().await.unwrap();
        drop(concurrent);
        first.commit().await.unwrap();
        drop(first);
        saved.push((first_id, candidate));
        let mut replay = orm.begin(SUPERUSER_ID).await.unwrap();
        for (id, proof) in &saved {
            let receipts = env_of(&replay, f.company)
                .records("trade.history.receipt")
                .unwrap();
            assert_eq!(
                receipts
                    .call::<_, i64>(&mut replay, method, call(proof.clone()))
                    .await
                    .unwrap(),
                *id
            );
        }
        let count=&replay.query("SELECT count(*) FROM trade_history_receipt WHERE order_model='stock.picking' AND order_record_id=$1",&[&pending]).await.unwrap()[0];
        assert_eq!(count.get::<_, i64>(0), 1);
        replay.commit().await.unwrap();
        drop(replay);
        let secured = policy_orm(&f.db, &orm).await;
        let mut clerk = secured.begin(UserId::new(f.clerk).unwrap()).await.unwrap();
        let records = env_of(&clerk, f.company)
            .records("trade.history.receipt")
            .unwrap();
        assert_eq!(
            records
                .call::<_, i64>(&mut clerk, method, call(saved[0].1.clone()))
                .await
                .unwrap_err()
                .kind(),
            ErrorKind::Access
        );
        clerk.rollback().await.unwrap();
        drop(clerk);
        f.db.cleanup().await.unwrap();
    });
}
