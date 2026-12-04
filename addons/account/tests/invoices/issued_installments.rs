// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[tokio::test]
async fn issued_installments_preserve_equal_maturities_original_ids_and_currency_amounts() {
    Box::pin(exercise_issued_schedule()).await;
}

async fn exercise_issued_schedule() {
    let h = native_models()
        .policy(
            erp_testkit::FieldPolicy::new()
                .member(90211, ["base.group_user"])
                .member(1, ["account.group_account_manager", "base.group_user"]),
        )
        .schema_sync_options(erp_testkit::SchemaSyncOptions::inline().lifecycle(true))
        .build()
        .await
        .unwrap();
    let mut tx = h.begin().await.unwrap();
    posting_groups::seed(&mut tx, false).await;
    let b = books(&mut tx, "Issued Invoice").await;
    let env = tx.env().with_company(b.company).unwrap();
    let foreign = foreign_currency(&mut tx, b.company, &[("2025-01-01", "2")]).await;
    let split = |percentage, days| {
        Command::create(
            RawVals::new()
                .set_cell("value", text("percent"))
                .set_cell("value_amount", Cell::Decimal(d(percentage)))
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
                    .set_cell("name", text("Two contractual installments"))
                    .set_cell("company_id", Cell::Id(b.company))
                    .set_commands("line_ids", [split("40", 10), split("60", 30)]),
            ],
        )
        .await
        .unwrap()
        .int()
        .unwrap();
    let model = moves(&tx, b.company);
    let vals = || {
        invoice(
            "out_invoice",
            b.customer,
            vec![
                product_line("1", "60", "0", &[]),
                product_line("1", "40", "0", &[]),
            ],
        )
        .set_cell("currency_id", Cell::Id(foreign))
        .set_cell("journal_id", Cell::Id(b.sale))
        .set_cell("invoice_payment_term_id", Cell::Id(term))
        .set_cell(
            "invoice_date",
            Cell::Date(Date::parse_odoo("2026-02-10").unwrap()),
        )
    };
    let doc = model.create(&mut tx, vec![vals()]).await.unwrap();
    let mid = doc.int().unwrap();
    let contractual_due = doc.cell(&mut tx, "invoice_date_due").await.unwrap();
    doc.with_context([("lookup_issued_installments", Value::Int(mid))])
        .write(
            &mut tx,
            RawVals::new().set_cell(
                "invoice_date_due",
                Cell::Date(Date::parse_odoo("2025-01-01").unwrap()),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        doc.cell(&mut tx, "invoice_date_due").await.unwrap(),
        contractual_due
    );

    tx.execute("INSERT INTO ir_model_data(module,name,model,res_id) VALUES ('archive','issued','account.move',$1)",&[&mid]).await.unwrap();
    let rows=tx.query("SELECT id::int8,balance::text,amount_currency::text,date_maturity::text FROM account_move_line WHERE move_id=$1 AND display_type='payment_term' ORDER BY id",&[&mid]).await.unwrap();
    assert_eq!(rows.len(), 2);
    let mut ids = Vec::new();
    let mut base = Vec::new();
    let mut foreign_amount = Vec::new();
    let mut original_dates = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let id = r.get::<_, i64>(0);
        ids.push(id);
        base.push(r.get::<_, String>(1));
        foreign_amount.push(r.get::<_, String>(2));
        original_dates.push(r.get::<_, String>(3));
        let alias = format!("term{i}");
        tx.execute("INSERT INTO ir_model_data(module,name,model,res_id) VALUES ('archive',$1,'account.move.line',$2)",&[&alias,&id]).await.unwrap();
    }
    assert_ne!(d(&base[0]), d(&foreign_amount[0]));
    assert_ne!(original_dates[0], original_dates[1]);
    let aliases = vec!["archive.term0".to_owned(), "archive.term1".to_owned()];
    let dates = vec!["2026-01-15".to_string(); 2];
    let args = || {
        (
            "archive.issued".to_string(),
            "2026-01-30".to_string(),
            aliases.clone(),
            dates.clone(),
            base.clone(),
            foreign_amount.clone(),
        )
    };
    let action = "action_post_with_issued_installments";
    let outsider = env
        .with_user(90211)
        .sudo(false)
        .records("account.move")
        .unwrap()
        .browse([mid])
        .unwrap();
    let denial = outsider
        .call::<_, ()>(&mut tx, action, args())
        .await
        .unwrap_err();
    assert_eq!(denial.kind(), erp_sdk::ErrorKind::Access, "{denial}");
    let mut duplicate = args();
    duplicate.2[1] = "archive.term0".to_string();
    assert!(doc.call::<_, ()>(&mut tx, action, duplicate).await.is_err());
    let mut incorrect = args();
    incorrect.5[1] = "0.01".into();
    assert!(doc.call::<_, ()>(&mut tx, action, incorrect).await.is_err());
    // Stage a stale commercial amount. The native post recomputes the totals and must
    // roll back the entire adoption when they disagree with the original due lines.
    let products = doc.related(&mut tx, "invoice_line_ids").await.unwrap();
    products
        .browse([products.ids()[0]])
        .unwrap()
        .write_base(
            &mut tx,
            RawVals::new().set_cell("price_unit", Cell::Decimal(d("61"))),
        )
        .await
        .unwrap();
    assert!(doc.call::<_, ()>(&mut tx, action, args()).await.is_err());
    assert_eq!(doc.cell(&mut tx, "state").await.unwrap(), text("draft"));
    assert!(matches!(
        doc.cell(&mut tx, "issued_installments").await.unwrap(),
        Cell::Null
    ));
    products
        .browse([products.ids()[0]])
        .unwrap()
        .write_base(
            &mut tx,
            RawVals::new().set_cell("price_unit", Cell::Decimal(d("60"))),
        )
        .await
        .unwrap();
    // Two changed product balances can cancel out in both currencies; every original
    // journal item must still survive the post individually.
    let edit = |v| RawVals::new().set_cell("price_unit", Cell::Decimal(d(v)));
    let first = products.browse([products.ids()[0]]).unwrap();
    let second = products.browse([products.ids()[1]]).unwrap();
    first.write_base(&mut tx, edit("61")).await.unwrap();
    second.write_base(&mut tx, edit("39")).await.unwrap();
    let changed = doc
        .call::<_, ()>(&mut tx, action, args())
        .await
        .unwrap_err();
    assert!(
        changed.to_string().contains("original journal item"),
        "{changed}"
    );
    first.write_base(&mut tx, edit("60")).await.unwrap();
    second.write_base(&mut tx, edit("40")).await.unwrap();
    assert!(
        doc.write(
            &mut tx,
            RawVals::new().set_cell("issued_installments", Cell::Null)
        )
        .await
        .is_err()
    );
    let original_members = doc.related(&mut tx, "line_ids").await.unwrap().ids();
    doc.call::<_, ()>(&mut tx, action, args()).await.unwrap();
    let stored = doc.cell(&mut tx, "issued_installments").await.unwrap();
    doc.call::<_, ()>(&mut tx, action, args()).await.unwrap();
    assert_eq!(
        doc.cell(&mut tx, "issued_installments").await.unwrap(),
        stored
    );
    assert_eq!(
        doc.cell(&mut tx, "invoice_date_due").await.unwrap(),
        Cell::Date(Date::parse_odoo("2026-01-30").unwrap())
    );
    assert_eq!(doc.cell(&mut tx, "state").await.unwrap(), text("posted"));
    assert_eq!(
        doc.related(&mut tx, "line_ids").await.unwrap().ids(),
        original_members
    );
    let posted=tx.query("SELECT l.id::int8,l.balance::text,l.amount_currency::text,l.date_maturity::text,COALESCE(o.amount_residual,l.balance)::text,COALESCE(o.amount_residual_currency,l.amount_currency)::text FROM account_move_line l LEFT JOIN account_open_item o ON o.line_id=l.id WHERE l.move_id=$1 AND l.display_type='payment_term' ORDER BY l.id",&[&mid]).await.unwrap();
    assert_eq!(posted.len(), 2);
    for (i, r) in posted.iter().enumerate() {
        assert_eq!(r.get::<_, i64>(0), ids[i]);
        assert_eq!(d(&r.get::<_, String>(1)), d(&base[i]));
        assert_eq!(d(&r.get::<_, String>(2)), d(&foreign_amount[i]));
        assert_eq!(r.get::<_, String>(3), dates[i]);
        assert_eq!(d(&r.get::<_, String>(4)), d(&base[i]));
        assert_eq!(d(&r.get::<_, String>(5)), d(&foreign_amount[i]));
    }
    let mut changed = args();
    changed.1 = "2026-01-31".into();
    assert!(doc.call::<_, ()>(&mut tx, action, changed).await.is_err());
    let items = env
        .records("account.move.line")
        .unwrap()
        .browse(ids)
        .unwrap();
    assert!(
        items
            .write(
                &mut tx,
                RawVals::new().set_cell("date_maturity", Cell::Date(Date::today()))
            )
            .await
            .is_err()
    );
    assert!(
        doc.call::<_, ()>(&mut tx, "button_draft", ())
            .await
            .is_err()
    );
    env.records("res.company")
        .unwrap()
        .browse([b.company])
        .unwrap()
        .write(
            &mut tx,
            RawVals::new().set_cell("allow_posted_reset", Cell::Bool(true)),
        )
        .await
        .unwrap();
    let refusal = doc
        .call::<_, ()>(&mut tx, "button_draft", ())
        .await
        .unwrap_err();
    assert!(refusal.to_string().contains("original installment"));
    tx.rollback().await.unwrap();
    drop(tx);
    h.cleanup().await.unwrap();
}

#[tokio::test]
async fn issued_net_zero_keeps_its_single_identified_zero_term() {
    Box::pin(check_net_zero()).await;
}

async fn check_net_zero() {
    let h = harness().await;
    let mut tx = h.begin().await.unwrap();
    posting_groups::seed(&mut tx, false).await;
    let b = books(&mut tx, "Zero-net issued invoice").await;
    let model = moves(&tx, b.company);
    let doc = model
        .create(
            &mut tx,
            vec![invoice(
                "out_invoice",
                b.customer,
                vec![
                    product_line("3", "10", "0", &[]),
                    product_line("-1", "30", "0", &[]),
                ],
            )],
        )
        .await
        .unwrap();
    let mid = doc.int().unwrap();
    // Ordinary new invoices have no outstanding amount and no settlement item.
    let initial = doc.related(&mut tx, "line_ids").await.unwrap().ids();
    assert_eq!(initial.len(), 2);
    let make_term = "INSERT INTO account_move_line(move_id,account_id,partner_id,company_id,currency_id,date,date_maturity,display_type,balance,amount_currency) SELECT m.id,$2,m.partner_id,m.company_id,m.currency_id,m.date,m.date,'payment_term',0,0 FROM account_move m WHERE m.id=$1 RETURNING id::bigint";
    let first = tx.query(make_term, &[&mid, &b.receivable]).await.unwrap()[0].get::<_, i64>(0);
    let second = tx.query(make_term, &[&mid, &b.receivable]).await.unwrap()[0].get::<_, i64>(0);
    tx.execute("INSERT INTO ir_model_data(module,name,model,res_id) VALUES ('archive','zero','account.move',$1),('archive','zero_a','account.move.line',$2),('archive','zero_b','account.move.line',$3)",&[&mid,&first,&second]).await.unwrap();
    let method = "action_post_with_issued_installments";
    let args = |refs: &[&str]| {
        (
            "archive.zero".to_owned(),
            "2026-11-30".to_owned(),
            refs.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            vec!["2026-11-30".to_owned(); refs.len()],
            vec!["0".to_owned(); refs.len()],
            vec!["0".to_owned(); refs.len()],
        )
    };
    assert!(
        doc.call::<_, ()>(&mut tx, method, args(&["archive.zero_a", "archive.zero_b"]))
            .await
            .is_err()
    );
    tx.execute("DELETE FROM account_move_line WHERE id=$1", &[&second])
        .await
        .unwrap();
    doc.call::<_, ()>(&mut tx, method, args(&["archive.zero_a"]))
        .await
        .unwrap();
    doc.call::<_, ()>(&mut tx, method, args(&["archive.zero_a"]))
        .await
        .unwrap();
    let facts=tx.query("select id::bigint,price_subtotal,balance,display_type from account_move_line where move_id=$1 order by id",&[&mid]).await.unwrap();
    assert_eq!(facts.len(), 3);
    assert_eq!(
        facts.iter().map(|r| r.get::<_, i64>(0)).collect::<Vec<_>>(),
        [initial[0], initial[1], first]
    );
    assert_eq!(facts[0].get::<_, Decimal>(1), d("30"));
    assert_eq!(facts[1].get::<_, Decimal>(1), d("-30"));
    assert_eq!(facts[2].get::<_, Decimal>(2), Decimal::ZERO);
    assert_eq!(
        doc.cell(&mut tx, "amount_total").await.unwrap(),
        Cell::Decimal(Decimal::ZERO)
    );
    assert_eq!(doc.cell(&mut tx, "state").await.unwrap(), text("posted"));
}
