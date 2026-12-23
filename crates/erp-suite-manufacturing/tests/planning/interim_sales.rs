// SPDX-License-Identifier: MIT OR Apache-2.0
//! Exercise the same Sale, Stock and Accounting methods used by the three forms.
use super::*;

#[test]
fn a_billed_lot_clears_interim_once_in_both_document_orders() {
    run(|| async {
        let (db, initial) = installed(&["valuation", "purchase_stock", "sale_stock"], false).await;
        let mut tx = erp_testkit::begin_audited_fixture(&initial, SUPERUSER_ID)
            .await
            .unwrap();
        let company = xid(&mut tx, "base", "main_company").await;
        ensure_admin(&mut tx, company).await;
        let system = xid(&mut tx, "base", "group_system").await;
        let operator = staff(&mut tx, company, system, "interim-operator").await;
        tx.execute(
            "UPDATE res_company SET allow_posted_reset=true WHERE id=$1",
            &[&company],
        )
        .await
        .unwrap();
        let lots = xid(&mut tx, "stock", "group_production_lot").await;
        let internal = xid(&mut tx, "base", "group_user").await;
        tx.env()
            .records("res.groups")
            .unwrap()
            .browse([internal])
            .unwrap()
            .write(
                &mut tx,
                RawVals::new().set_commands(
                    "implied_ids",
                    [Command::link(RecId::from_real(lots).unwrap())],
                ),
            )
            .await
            .unwrap();
        let today = erp_addon_base::company_calendar::business_date(&mut tx, company)
            .await
            .unwrap();
        let asset = account(&mut tx, company, "SI120", "asset_current").await;
        let interim = account(&mut tx, company, "SI125", "asset_current").await;
        let grni = account(&mut tx, company, "SI210", "liability_current").await;
        let cogs = account(&mut tx, company, "SI610", "expense_direct_cost").await;
        let adjustment = account(&mut tx, company, "SI620", "expense").await;
        let income = account(&mut tx, company, "SI410", "income").await;
        account(&mut tx, company, "SI121", "asset_receivable").await;
        let journal = create(
            &mut tx,
            "account.journal",
            RawVals::new()
                .set_cell("company_id", Cell::Id(company))
                .set_cell("name", text("Stock journals"))
                .set_cell("type", text("general"))
                .set_cell("code", text("SINV"))
                .set_cell("default_account_id", Cell::Id(asset)),
        )
        .await;
        create(
            &mut tx,
            "account.journal",
            RawVals::new()
                .set_cell("company_id", Cell::Id(company))
                .set_cell("name", text("Customer invoices"))
                .set_cell("type", text("sale"))
                .set_cell("code", text("SALE"))
                .set_cell("default_account_id", Cell::Id(income)),
        )
        .await;
        let ledger = create(
            &mut tx,
            "stock.posting.book",
            RawVals::new()
                .set_cell("company_id", Cell::Id(company))
                .set_cell("name", text("Invoice-date COGS"))
                .set_cell("effective_from", Cell::Date(today))
                .set_cell("method", text("specific"))
                .set_cell("journal_id", Cell::Id(journal.int().unwrap()))
                .set_cell("asset_id", Cell::Id(asset))
                .set_cell("grni_id", Cell::Id(grni))
                .set_cell("cogs_id", Cell::Id(cogs))
                .set_cell("adjustment_id", Cell::Id(adjustment))
                .set_cell("delivered_interim_from", Cell::Date(today))
                .set_cell("delivered_interim_id", Cell::Id(interim)),
        )
        .await;
        ledger
            .call::<_, ()>(&mut tx, "action_publish", ())
            .await
            .unwrap();
        let product = create(
            &mut tx,
            "product.product",
            RawVals::new()
                .set_cell("name", text("Tracked component"))
                .set_cell("type", text("consu"))
                .set_cell("is_storable", Cell::Bool(true))
                .set_cell("invoice_policy", text("order")),
        )
        .await;
        product
            .write(&mut tx, RawVals::new().set_cell("tracking", text("lot")))
            .await
            .unwrap();
        let customer = create(
            &mut tx,
            "res.partner",
            RawVals::new().set_cell("name", text("Sales clearing customer")),
        )
        .await;
        let setup = Config {
            company,
            item: product.int().unwrap(),
            book: ledger.int().unwrap(),
            today,
        };
        let customer_id = customer.int().unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        let orm = policy_orm(&db, &initial).await;
        let mut tx = orm
            .begin_with(
                UserId::new(operator).unwrap(),
                Context::new().with_company_id(company),
            )
            .await
            .unwrap();
        let (_, incoming) = setup.purchase(&mut tx).await;
        let line = incoming.related(&mut tx, "move_line_ids").await.unwrap();
        line.write(&mut tx, RawVals::new().set_cell("lot_name", text("LOT-SI")))
            .await
            .unwrap();
        incoming
            .call::<_, ()>(&mut tx, "button_validate", ())
            .await
            .unwrap();
        let lot = line
            .related(&mut tx, "lot_id")
            .await
            .unwrap()
            .int()
            .unwrap();

        for (invoice_first, running_expense) in [(false, 30), (true, 60)] {
            let order = create(
                &mut tx,
                "sale.order",
                RawVals::new()
                    .set_cell("company_id", Cell::Id(company))
                    .set_cell("partner_id", Cell::Id(customer_id))
                    .set_commands(
                        "order_line",
                        [Command::Create(
                            RawVals::new()
                                .set_cell("product_id", Cell::Id(setup.item))
                                .set_cell("product_uom_qty", Cell::Decimal(Decimal::TWO))
                                .set_cell("price_unit", Cell::Decimal(Decimal::from(50))),
                        )],
                    ),
            )
            .await;
            order
                .call::<_, ()>(&mut tx, "action_confirm", ())
                .await
                .unwrap();
            let delivery = order.related(&mut tx, "direct_delivery_id").await.unwrap();
            delivery
                .call::<_, ()>(&mut tx, "action_assign", ())
                .await
                .unwrap();
            if !invoice_first {
                delivery
                    .call::<_, ()>(&mut tx, "button_validate", ())
                    .await
                    .unwrap();
                assert_eq!(posted_balance(&mut tx, interim).await, Decimal::from(30));
            }
            let action: Value = order
                .call(&mut tx, "action_create_draft_invoice", ())
                .await
                .unwrap();
            let Value::Map(action) = action else {
                unreachable!("Expected the invoice action")
            };
            let Some(Value::Int(id)) = action.get("res_id") else {
                unreachable!("Missing invoice")
            };
            let invoice = tx
                .env()
                .records("account.move")
                .unwrap()
                .browse([*id])
                .unwrap();
            if !invoice_first {
                let yesterday = Date::from_days(today.days() - 1);
                let backdated = tx
                    .savepoint(async |tx| {
                        invoice
                            .write(
                                tx,
                                RawVals::new()
                                    .set_cell("date", Cell::Date(yesterday))
                                    .set_cell("invoice_date", Cell::Date(yesterday)),
                            )
                            .await?;
                        invoice.call::<_, ()>(tx, "action_post", ()).await
                    })
                    .await;
                assert!(
                    backdated
                        .unwrap_err()
                        .to_string()
                        .contains("interim posting policy")
                );
                assert_eq!(posted_balance(&mut tx, interim).await, Decimal::from(30));
                assert_eq!(invoice.cell(&mut tx, "state").await.unwrap(), text("draft"));
                let item = invoice.related(&mut tx, "invoice_line_ids").await.unwrap();
                for choice in ["LOT-SI=1", "UNAVAILABLE=2"] {
                    item.write(
                        &mut tx,
                        RawVals::new().set_cell("delivery_lot_choice", text(choice)),
                    )
                    .await
                    .unwrap();
                    // A bad draft must stay readable and editable, but must never post.
                    item.cell(&mut tx, "delivery_lot_details").await.unwrap();
                    let denied = tx
                        .savepoint(async |tx| invoice.call::<_, ()>(tx, "action_post", ()).await)
                        .await;
                    assert!(denied.is_err());
                    assert_eq!(posted_balance(&mut tx, interim).await, Decimal::from(30));
                }
                item.write(
                    &mut tx,
                    RawVals::new().set_cell("delivery_lot_choice", text("LOT-SI=2")),
                )
                .await
                .unwrap();
            }
            invoice
                .call::<_, ()>(&mut tx, "action_post", ())
                .await
                .unwrap();
            if invoice_first {
                assert_eq!(posted_balance(&mut tx, interim).await, Decimal::from(-30));
                delivery
                    .call::<_, ()>(&mut tx, "button_validate", ())
                    .await
                    .unwrap();
            }
            assert_eq!(posted_balance(&mut tx, interim).await, Decimal::ZERO);
            assert_eq!(
                posted_balance(&mut tx, cogs).await,
                Decimal::from(running_expense)
            );
            let retry = tx
                .savepoint(async |tx| invoice.call::<_, ()>(tx, "action_post", ()).await)
                .await;
            assert!(retry.is_err());
            if !invoice_first {
                invoice
                    .call::<_, ()>(&mut tx, "button_draft", ())
                    .await
                    .unwrap();
                assert_eq!(posted_balance(&mut tx, interim).await, Decimal::from(30));
                assert_eq!(posted_balance(&mut tx, cogs).await, Decimal::ZERO);
                invoice
                    .call::<_, ()>(&mut tx, "action_post", ())
                    .await
                    .unwrap();
                assert_eq!(posted_balance(&mut tx, interim).await, Decimal::ZERO);
            }
            let item = invoice.related(&mut tx, "invoice_line_ids").await.unwrap();
            let details = item.cell(&mut tx, "delivery_lot_details").await.unwrap();
            assert!(
                matches!(details, Cell::Str(v) if v.contains("LOT-SI") && v.contains("delivery #"))
            );
            let linked = tx
                .query(
                    "SELECT sum(quantity),sum(value) FROM stock_cost_sale_clearing
                 WHERE invoice_id=$1 AND lot_id=$2 AND distribution_id IS NOT NULL AND NOT retired",
                    &[id, &lot],
                )
                .await
                .unwrap();
            assert_eq!(linked[0].get::<_, Decimal>(0), Decimal::TWO);
            assert_eq!(linked[0].get::<_, Decimal>(1), Decimal::from(30));
            assert_eq!(
                posted_balance(&mut tx, cogs).await,
                Decimal::from(running_expense)
            );
            let credit = tx
                .savepoint(async |tx| invoice.call::<_, Value>(tx, "action_reverse", ()).await)
                .await;
            assert!(
                credit
                    .unwrap_err()
                    .to_string()
                    .contains("Validate the return")
            );
        }
    });
}

async fn posted_balance(tx: &mut Transaction, account: i64) -> Decimal {
    tx.query(
        "SELECT COALESCE(sum(balance),0) FROM account_move_line
         WHERE account_id=$1 AND parent_state='posted'",
        &[&account],
    )
    .await
    .unwrap()[0]
        .get(0)
}
