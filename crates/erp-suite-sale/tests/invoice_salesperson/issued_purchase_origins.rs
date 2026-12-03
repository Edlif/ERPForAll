// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

async fn external(tx: &mut Transaction, model: &str, id: i64) -> String {
    let name = format!("{}_{}", model.replace('.', "_"), id);
    tx.execute(
        "INSERT INTO ir_model_data(module,name,model,res_id) VALUES('issued_po_test',$1,$2,$3)",
        &[&name, &model, &id],
    )
    .await
    .unwrap();
    format!("issued_po_test.{name}")
}

async fn origin(tx: &mut Transaction, f: &Fixture) -> (i64, String) {
    vendor_origin(tx, f, f.vendor).await
}

async fn vendor_origin(tx: &mut Transaction, f: &Fixture, vendor: i64) -> (i64, String) {
    let oid = create(
        tx,
        f.company,
        "purchase.order",
        RawVals::new()
            .set_cell("partner_id", Cell::Id(vendor))
            .set_commands(
                "order_line",
                [Command::create(
                    RawVals::new()
                        .set_cell("name", text("Original service"))
                        .set_cell("product_id", Cell::Id(f.service))
                        .set_cell("product_qty", Cell::Decimal(Decimal::from(5)))
                        .set_cell("price_unit", Cell::Decimal(Decimal::from(100))),
                )],
            ),
    )
    .await;
    let order = env_of(tx, f.company)
        .records("purchase.order")
        .unwrap()
        .browse([oid])
        .unwrap();
    order.call::<_, ()>(tx, "button_confirm", ()).await.unwrap();
    let pol = tx
        .query(
            "SELECT id FROM purchase_order_line WHERE order_id=$1",
            &[&oid],
        )
        .await
        .unwrap()[0]
        .get(0);
    (pol, external(tx, "purchase.order.line", pol).await)
}

struct Evidence {
    doc: Records,
    bill: String,
    items: Vec<String>,
    qty: Vec<String>,
}

async fn bill(tx: &mut Transaction, f: &Fixture) -> Evidence {
    let unit = xmlid(tx, "uom", "product_uom_unit").await;
    let mut positions = Vec::new();
    for (i, q) in [2, 3, 1].into_iter().enumerate() {
        let vals = RawVals::new()
            .set_cell("sequence", Cell::Int(i as i32 + 1))
            .set_cell(
                "name",
                text(if i == 2 { "Freight" } else { "Issued service" }),
            )
            .set_cell("product_id", Cell::Id(f.service))
            .set_cell("product_uom_id", Cell::Id(unit))
            .set_cell("quantity", Cell::Decimal(Decimal::from(q)))
            .set_cell("price_unit", Cell::Decimal(Decimal::from(75)))
            .set_cell("discount", Cell::Decimal(Decimal::from(10)));
        positions.push(Command::create(vals));
    }
    let doc = env_of(tx, f.company)
        .records("account.move")
        .unwrap()
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("move_type", text("in_invoice"))
                    .set_cell("partner_id", Cell::Id(f.vendor))
                    .set_cell(
                        "invoice_date",
                        Cell::Date(erp_fields::Date::parse_odoo("2026-03-14").unwrap()),
                    )
                    .set_commands("invoice_line_ids", positions),
            ],
        )
        .await
        .unwrap();
    let mid = doc.ids()[0];
    let mut items = Vec::new();
    for row in tx.query("SELECT id FROM account_move_line WHERE move_id=$1 AND display_type='product' ORDER BY sequence",&[&mid]).await.unwrap(){
        items.push(external(tx,"account.move.line",row.get(0)).await);
    }
    Evidence {
        doc,
        bill: external(tx, "account.move", mid).await,
        items,
        qty: ["2", "3", "1"].map(str::to_owned).to_vec(),
    }
}

async fn ledger(tx: &mut Transaction, mid: i64) -> String {
    tx.query(
        "SELECT jsonb_agg(to_jsonb(l) ORDER BY id)::text FROM account_move_line l WHERE move_id=$1",
        &[&mid],
    )
    .await
    .unwrap()[0]
        .get(0)
}

/// A posted unlinked bill and an open procurement commitment can coexist in
/// a restored ledger. Its liquidation must use the invoice amount, including discount.
async fn open_commitment(tx: &mut Transaction, bill: i64, line: i64) -> i64 {
    let budget: i64 = tx.query(
        "INSERT INTO account_budget(name,budget_type,company_id,currency_id,date_from,date_to,state)
         SELECT 'Issued purchase','opex',company_id,currency_id,date,date,'validate' FROM account_move WHERE id=$1 RETURNING id",
        &[&bill]
    ).await.unwrap()[0].get(0);
    let limit: i64 = tx.query(
        "INSERT INTO account_budget_line(name,budget_id,company_id,currency_id,date_from,date_to,account_id,original_amount,released_amount,avc_status)
         SELECT 'Service',$1,l.company_id,l.currency_id,l.date,l.date,l.account_id,1000,1000,'ok' FROM account_move_line l
         WHERE l.move_id=$2 AND display_type='product' ORDER BY l.id LIMIT 1 RETURNING id",
        &[&budget,&bill]
    ).await.unwrap()[0].get(0);
    tx.query(
        "INSERT INTO account_budget_commitment(name,company_id,currency_id,budget_line_id,source_model,source_id,date,state,
             ordered_amount,liquidated_amount,open_amount) SELECT 'Service order',company_id,currency_id,$1,'purchase.order.line',$2,
             date,'open',500,0,500 FROM account_move WHERE id=$3 RETURNING id",
        &[&limit,&line,&bill]
    ).await.unwrap()[0].get(0)
}

#[test]
fn adopts_two_original_pos_and_unrelated_freight_without_editing_the_posted_bill() {
    run(async {
        let f = setup().await;
        let mut tx = f.installed.begin(SUPERUSER_ID).await.unwrap();
        let (line_a, a) = origin(&mut tx, &f).await;
        let (line_b, b) = origin(&mut tx, &f).await;
        let e = bill(&mut tx, &f).await;
        e.doc
            .call::<_, ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        let mid = e.doc.ids()[0];
        let ledger_before = ledger(&mut tx, mid).await;
        let commitment = open_commitment(&mut tx, mid, line_a).await;
        let sources = vec![a.clone(), b.clone(), String::new()];
        let call = "action_adopt_issued_purchase_items";
        let args = (
            e.bill.clone(),
            e.items.clone(),
            sources.clone(),
            e.qty.clone(),
        );
        let limited = e.doc.with_user(f.clerk);
        assert!(
            limited
                .call::<_, ()>(&mut tx, call, args.clone())
                .await
                .is_err()
        );
        let (_, other_vendor) = vendor_origin(&mut tx, &f, f.customer).await;
        let mut other = args.clone();
        other.2[0] = other_vendor;
        assert!(
            e.doc
                .call::<_, ()>(&mut tx, call, other)
                .await
                .unwrap_err()
                .message()
                .contains("vendor")
        );
        let mut missing = args.clone();
        missing.1.pop();
        missing.2.pop();
        missing.3.pop();
        assert!(e.doc.call::<_, ()>(&mut tx, call, missing).await.is_err());
        let mut wrong = args.clone();
        wrong.3[0] = "7".into();
        assert!(e.doc.call::<_, ()>(&mut tx, call, wrong).await.is_err());
        e.doc
            .call::<_, ()>(&mut tx, call, args.clone())
            .await
            .unwrap();
        e.doc
            .call::<_, ()>(&mut tx, call, args.clone())
            .await
            .unwrap();
        let mut changed = args;
        changed.2.swap(0, 1);
        assert!(e.doc.call::<_, ()>(&mut tx, call, changed).await.is_err());
        assert_eq!(ledger(&mut tx, mid).await, ledger_before);
        let amounts = tx.query("SELECT liquidated_amount,open_amount,state FROM account_budget_commitment WHERE id=$1",&[&commitment]).await.unwrap();
        assert_eq!(amounts[0].get::<_, Decimal>(0), Decimal::from(135));
        assert_eq!(amounts[0].get::<_, Decimal>(1), Decimal::from(365));
        assert_eq!(amounts[0].get::<_, String>(2), "partially_billed");
        let reset = e
            .doc
            .call::<_, ()>(&mut tx, "button_draft", ())
            .await
            .unwrap_err();
        assert!(
            reset.message().contains("archived purchase origins"),
            "{reset}"
        );
        let facts=tx.query("SELECT purchase_line_id,l.quantity FROM purchase_direct_bill_line s
           JOIN account_move_line l ON l.id=s.bill_line_id WHERE s.bill_id=$1 ORDER BY s.purchase_line_id",&[&mid]).await.unwrap();
        assert_eq!(facts.len(), 2);
        assert_eq!(
            (facts[0].get::<_, i64>(0), facts[0].get::<_, Decimal>(1)),
            (line_a, Decimal::TWO)
        );
        assert_eq!(
            (facts[1].get::<_, i64>(0), facts[1].get::<_, Decimal>(1)),
            (line_b, Decimal::from(3))
        );
        let pol = env_of(&tx, f.company)
            .records("purchase.order.line")
            .unwrap()
            .browse([line_a, line_b])
            .unwrap();
        assert_eq!(
            pol.cells(&mut tx, "qty_to_invoice").await.unwrap(),
            vec![Cell::Decimal(Decimal::from(3)), Cell::Decimal(Decimal::TWO)]
        );
        // Another original bill would now overrun the second order's remaining two units.
        let extra = bill(&mut tx, &f).await;
        extra
            .doc
            .call::<_, ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        assert!(
            extra
                .doc
                .call::<_, ()>(&mut tx, call, (extra.bill, extra.items, sources, extra.qty))
                .await
                .is_err()
        );
        assert_eq!(
            tx.query("SELECT COUNT(*) FROM purchase_bill_origin_receipt", &[])
                .await
                .unwrap()[0]
                .get::<_, i64>(0),
            1
        );
        tx.rollback().await.unwrap();
        drop(tx);
        f.db.cleanup().await.unwrap();
    });
}

#[test]
fn draft_origin_and_issued_post_commit_or_roll_back_together() {
    run(async {
        let f = setup().await;
        let mut tx = f.installed.begin(SUPERUSER_ID).await.unwrap();
        let (_, a) = origin(&mut tx, &f).await;
        let (_, b) = origin(&mut tx, &f).await;
        let e = bill(&mut tx, &f).await;
        let mid = e.doc.ids()[0];
        let r=tx.query("SELECT id,balance::text,amount_currency::text,date_maturity::text FROM account_move_line
              WHERE move_id=$1 AND display_type='payment_term'",&[&mid]).await.unwrap();
        let term = external(&mut tx, "account.move.line", r[0].get(0)).await;
        let due: String = r[0].get(3);
        let source = vec![a, b, String::new()];
        let args = (
            e.bill,
            e.items,
            source,
            e.qty,
            due.clone(),
            vec![term],
            vec![due],
            vec![r[0].get::<_, String>(1)],
            vec![r[0].get::<_, String>(2)],
        );
        let call = "action_post_issued_purchase_items";
        let mut wrong = args.clone();
        wrong.7[0] = "42".into();
        assert!(e.doc.call::<_, ()>(&mut tx, call, wrong).await.is_err());
        assert_eq!(e.doc.cell(&mut tx, "state").await.unwrap(), text("draft"));
        assert_eq!(
            tx.query("SELECT COUNT(*) FROM purchase_direct_bill_line", &[])
                .await
                .unwrap()[0]
                .get::<_, i64>(0),
            0
        );
        e.doc
            .call::<_, ()>(&mut tx, call, args.clone())
            .await
            .unwrap();
        assert_eq!(e.doc.cell(&mut tx, "state").await.unwrap(), text("posted"));
        let before = ledger(&mut tx, mid).await;
        e.doc.call::<_, ()>(&mut tx, call, args).await.unwrap();
        assert_eq!(before, ledger(&mut tx, mid).await);
        tx.rollback().await.unwrap();
        drop(tx);
        f.db.cleanup().await.unwrap();
    });
}

#[test]
fn restores_original_section_link_without_a_purchase_quantity_or_a_new_posting() {
    run(async {
        let f = setup().await;
        let mut tx = f.installed.begin(SUPERUSER_ID).await.unwrap();
        let (product, product_ref) = origin(&mut tx, &f).await;
        let env = env_of(&tx, f.company);
        let pol = env
            .records("purchase.order.line")
            .unwrap()
            .browse([product])
            .unwrap();
        let order = pol.related(&mut tx, "order_id").await.unwrap();
        let layout = env
            .records("purchase.order.line")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("order_id", Cell::Id(order.ids()[0]))
                        .set_cell("display_type", text("line_section"))
                        .set_cell("name", text("Installation work")),
                ],
            )
            .await
            .unwrap();
        let source = external(&mut tx, "purchase.order.line", layout.ids()[0]).await;
        let mut issued = bill(&mut tx, &f).await;
        let mid = issued.doc.ids()[0];
        let note = env
            .records("account.move.line")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("move_id", Cell::Id(mid))
                        .set_cell("display_type", text("line_section"))
                        .set_cell("name", text("On-site professional services"))
                        .set_cell("quantity", Cell::Decimal(Decimal::ZERO)),
                ],
            )
            .await
            .unwrap();
        issued
            .items
            .push(external(&mut tx, "account.move.line", note.ids()[0]).await);
        issued.qty.push("0".into());
        issued
            .doc
            .call::<(), ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        let before = ledger(&mut tx, mid).await;
        let args = (
            issued.bill,
            issued.items,
            vec![product_ref, String::new(), String::new(), source],
            issued.qty,
        );
        let call = "action_adopt_issued_purchase_items";
        let mut wrong = args.clone();
        wrong.3[3] = "1".into();
        assert!(
            issued
                .doc
                .call::<_, ()>(&mut tx, call, wrong)
                .await
                .is_err()
        );
        let kind = |role: &str| RawVals::new().set_cell("display_type", text(role));
        layout.write(&mut tx, kind("line_note")).await.unwrap();
        assert!(
            issued
                .doc
                .call::<_, ()>(&mut tx, call, args.clone())
                .await
                .is_err()
        );
        layout.write(&mut tx, kind("line_section")).await.unwrap();
        for _ in 0..2 {
            issued
                .doc
                .call::<_, ()>(&mut tx, call, args.clone())
                .await
                .unwrap();
        }
        assert_eq!(ledger(&mut tx, mid).await, before);
        let link=tx.query("SELECT purchase_line_id,bill_line_id FROM purchase_direct_bill_line WHERE bill_id=$1 AND purchase_line_id=$2",&[&mid,&layout.ids()[0]]).await.unwrap();
        assert_eq!(link.len(), 1);
        assert_eq!(link[0].get::<_, i64>(1), note.ids()[0]);
        assert_eq!(
            layout.cell(&mut tx, "qty_invoiced").await.unwrap(),
            Cell::Decimal(Decimal::ZERO)
        );
        assert_eq!(
            pol.cell(&mut tx, "qty_invoiced").await.unwrap(),
            Cell::Decimal(Decimal::TWO)
        );
        assert_eq!(
            layout.cell(&mut tx, "name").await.unwrap(),
            text("Installation work")
        );
        assert_eq!(
            note.cell(&mut tx, "name").await.unwrap(),
            text("On-site professional services")
        );
        assert!(
            layout
                .write(
                    &mut tx,
                    RawVals::new().set_cell("display_type", text("line_note"))
                )
                .await
                .is_err()
        );
        tx.rollback().await.unwrap();
    });
}

#[test]
fn concurrent_bills_cannot_both_consume_the_same_original_order_quantity() {
    run(async {
        let f = setup().await;
        let mut seed = f.installed.begin(SUPERUSER_ID).await.unwrap();
        let (_, first) = origin(&mut seed, &f).await;
        let (_, second) = origin(&mut seed, &f).await;
        let mut documents = Vec::new();
        for _ in 0..2 {
            let bill = bill(&mut seed, &f).await;
            bill.doc
                .call::<_, ()>(&mut seed, "action_post", ())
                .await
                .unwrap();
            documents.push((
                bill.doc.ids()[0],
                (
                    bill.bill,
                    bill.items,
                    vec![first.clone(), second.clone(), String::new()],
                    bill.qty,
                ),
            ));
        }
        seed.commit().await.unwrap();
        let mut older = f.installed.begin(SUPERUSER_ID).await.unwrap();
        let mut winner = f.installed.begin(SUPERUSER_ID).await.unwrap();
        older
            .query("SELECT id FROM purchase_order ORDER BY id", &[])
            .await
            .unwrap();
        let selection = env_of(&winner, f.company)
            .records("account.move")
            .unwrap()
            .browse([documents[0].0])
            .unwrap();
        selection
            .call::<_, ()>(
                &mut winner,
                "action_adopt_issued_purchase_items",
                documents[0].1.clone(),
            )
            .await
            .unwrap();
        winner.commit().await.unwrap();
        let losing = env_of(&older, f.company)
            .records("account.move")
            .unwrap()
            .browse([documents[1].0])
            .unwrap();
        assert!(
            losing
                .call::<_, ()>(
                    &mut older,
                    "action_adopt_issued_purchase_items",
                    documents[1].1.clone()
                )
                .await
                .is_err()
        );
        older.rollback().await.unwrap();
        let mut verify = f.installed.begin(SUPERUSER_ID).await.unwrap();
        let retry = env_of(&verify, f.company)
            .records("account.move")
            .unwrap()
            .browse([documents[1].0])
            .unwrap();
        let err = retry
            .call::<_, ()>(
                &mut verify,
                "action_adopt_issued_purchase_items",
                documents[1].1.clone(),
            )
            .await
            .unwrap_err();
        assert!(err.message().contains("remaining billable"), "{err}");
        assert_eq!(
            verify
                .query("SELECT COUNT(*) FROM purchase_bill_origin_receipt", &[])
                .await
                .unwrap()[0]
                .get::<_, i64>(0),
            1
        );
        verify.rollback().await.unwrap();
        drop(verify);
        drop(older);
        drop(winner);
        drop(seed);
        f.db.cleanup().await.unwrap();
    });
}
