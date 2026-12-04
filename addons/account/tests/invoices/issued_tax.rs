// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[tokio::test]
async fn original_tax_account_survives_sync_post_and_replay() {
    Box::pin(exercise()).await;
}

async fn exercise() {
    let h = native_models()
        .policy(
            erp_testkit::FieldPolicy::new()
                .member(70525, ["base.group_user"])
                .member(1, ["account.group_account_manager", "base.group_user"]),
        )
        .schema_sync_options(erp_testkit::SchemaSyncOptions::inline().lifecycle(true))
        .build()
        .await
        .unwrap();
    let mut tx = h.begin().await.unwrap();
    posting_groups::seed(&mut tx, false).await;
    let b = books(&mut tx, "Historic Input VAT").await;
    let replacement = account(&mut tx, b.company, "132000", "asset_current").await;
    let model = moves(&tx, b.company);
    let vals = || {
        invoice(
            "in_invoice",
            b.customer,
            vec![product_line("1", "100", "0", &[b.purchase_tax])],
        )
        .set_cell(
            "invoice_date",
            Cell::Date(Date::parse_odoo("2026-01-10").unwrap()),
        )
    };
    let bill = model.create(&mut tx, vec![vals()]).await.unwrap();
    let mid = bill.int().unwrap();
    let row=&tx.query("SELECT id::int8,tax_repartition_line_id::int8,account_id::int8,currency_id::int8 FROM account_move_line WHERE move_id=$1 AND display_type='tax'",&[&mid]).await.unwrap()[0];
    let (line, rep, original, currency) = (
        row.get::<_, i64>(0),
        row.get::<_, i64>(1),
        row.get::<_, i64>(2),
        row.get::<_, i64>(3),
    );
    for (name, model, id) in [
        ("bill", "account.move", mid),
        ("vat", "account.move.line", line),
    ] {
        tx.execute(
            "INSERT INTO ir_model_data(module,name,model,res_id) VALUES ('archive',$1,$2,$3)",
            &[&name, &model, &id],
        )
        .await
        .unwrap();
    }
    let env = model.env().clone();
    let reps = env
        .records("account.tax.repartition.line")
        .unwrap()
        .browse([rep])
        .unwrap();
    reps.write(
        &mut tx,
        RawVals::new().set_cell("account_id", Cell::Id(replacement)),
    )
    .await
    .unwrap();
    let action = "action_adopt_issued_tax_items";
    let fact = |cost, bal: &str, cur: &str| {
        Value::Map(std::sync::Arc::new(erp_sdk::ValueMap::from([
            ("line_ref".into(), Value::str("archive.vat")),
            ("tax_id".into(), Value::Int(b.purchase_tax)),
            ("repartition_id".into(), Value::Int(rep)),
            ("account_id".into(), Value::Int(cost)),
            ("currency_id".into(), Value::Int(currency)),
            ("balance".into(), Value::str(bal)),
            ("amount_currency".into(), Value::str(cur)),
        ])))
    };
    let args = |v| ("archive.bill".to_owned(), vec![v]);
    let outsider = env
        .with_user(70525)
        .sudo(false)
        .records("account.move")
        .unwrap()
        .browse([mid])
        .unwrap();
    assert_eq!(
        outsider
            .call::<_, ()>(&mut tx, action, args(fact(original, "15", "15")))
            .await
            .unwrap_err()
            .kind(),
        erp_sdk::ErrorKind::Access
    );
    for wrong in [
        fact(replacement, "15", "15"),
        fact(original, "15", "14"),
        fact(original, "-15", "15"),
    ] {
        assert!(
            bill.call::<_, ()>(&mut tx, action, args(wrong))
                .await
                .is_err()
        );
    }
    let product = env
        .records("account.move.line")
        .unwrap()
        .search(
            &mut tx,
            &Domain::and([
                Domain::condition("move_id", Operator::Eq, mid).unwrap(),
                Domain::condition("display_type", Operator::Eq, "product").unwrap(),
            ]),
        )
        .await
        .unwrap();
    product
        .write_base(
            &mut tx,
            RawVals::new().set_cell("price_unit", Cell::Decimal(d("200"))),
        )
        .await
        .unwrap();
    assert!(
        bill.call::<_, ()>(&mut tx, action, args(fact(original, "15", "15")))
            .await
            .is_err()
    );
    assert_eq!(
        bill.cell(&mut tx, "issued_tax_items").await.unwrap(),
        Cell::Null
    );
    product
        .write_base(
            &mut tx,
            RawVals::new().set_cell("price_unit", Cell::Decimal(d("100"))),
        )
        .await
        .unwrap();
    let lines = env.records("account.move.line").unwrap();
    let membership = |v: &Cell| match v {
        Cell::Ids(ids) => ids.iter().copied().collect::<Vec<_>>(),
        other => panic!("unexpected line membership {other:?}"),
    };
    let before = membership(&bill.cell(&mut tx, "line_ids").await.unwrap());
    bill.call::<_, ()>(&mut tx, action, args(fact(original, "15", "15")))
        .await
        .unwrap();
    let locked = lines
        .browse([line])
        .unwrap()
        .with_context([("check_move_validity", Value::Bool(false))]);
    // Separate failed requests roll back pending ORM recomputations as in JSON-2.
    assert!(
        tx.savepoint(async |tx| locked
            .write(
                tx,
                RawVals::new().set_cell("account_id", Cell::Id(replacement))
            )
            .await)
            .await
            .is_err()
    );
    assert!(
        tx.savepoint(async |tx| locked.unlink(tx).await)
            .await
            .is_err()
    );
    assert!(
        tx.savepoint(async |tx| bill.unlink(tx).await)
            .await
            .is_err()
    );
    assert!(
        tx.savepoint(async |tx| bill
            .write(tx, RawVals::new().set_cell("issued_tax_items", Cell::Null))
            .await)
            .await
            .is_err()
    );
    bill.write(
        &mut tx,
        RawVals::new().set_cell(
            "invoice_date_due",
            Cell::Date(Date::parse_odoo("2026-01-31").unwrap()),
        ),
    )
    .await
    .unwrap();
    for _ in 0..2 {
        bill.call::<_, ()>(&mut tx, action, args(fact(original, "15", "15")))
            .await
            .unwrap();
    }
    assert_eq!(
        membership(&bill.cell(&mut tx, "line_ids").await.unwrap()),
        before
    );
    bill.call::<_, ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    assert_eq!(bill.cell(&mut tx, "state").await.unwrap(), text("posted"));
    bill.call::<_, ()>(&mut tx, action, args(fact(original, "15", "15")))
        .await
        .unwrap();
    assert_eq!(
        membership(&bill.cell(&mut tx, "line_ids").await.unwrap()),
        before
    );
    assert_eq!(
        lines
            .browse([line])
            .unwrap()
            .cell(&mut tx, "account_id")
            .await
            .unwrap(),
        Cell::Id(original)
    );
    let fresh = model.create(&mut tx, vec![vals()]).await.unwrap();
    assert!(
        items(&fresh, &mut tx)
            .await
            .contains(&("tax".to_owned(), replacement, d("15")))
    );
    tx.rollback().await.unwrap();
}
