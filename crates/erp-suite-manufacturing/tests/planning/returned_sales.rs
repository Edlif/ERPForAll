// SPDX-License-Identifier: MIT OR Apache-2.0
//! The cost of a receipt changes after a customer return, before or after its credit note.
use super::*;

/// A company that recognizes the cost of sales on the invoice date.
struct Seller {
    b: Buyer,
    customer: i64,
    interim: i64,
    warehouse: i64,
    /// Balances before the goods of the present case were bought.
    before: [Decimal; 3],
}

/// Goods of one receipt that were delivered in one transfer.
struct Sale {
    receipt: i64,
    order: Records,
    delivery: Records,
}

fn dated(day: Date) -> RawVals {
    RawVals::new()
        .set_cell("date", Cell::Date(day))
        .set_cell("invoice_date", Cell::Date(day))
}

impl Seller {
    async fn setup() -> (erp_testkit::TestDb, Self, Transaction) {
        let (db, b, mut tx) = Buyer::using(&["valuation", "purchase_stock", "sale_stock"]).await;
        let company = b.f.company;
        let interim = account(&mut tx, company, "INV1250", "asset_current").await;
        let landed = account(&mut tx, company, "INV2150", "liability_current").await;
        let income = account(&mut tx, company, "SALE4000", "income").await;
        account(&mut tx, company, "SALE1100", "asset_receivable").await;
        create(
            &mut tx,
            "account.journal",
            RawVals::new()
                .set_cell("name", text("Customer invoices"))
                .set_cell("type", text("sale"))
                .set_cell("company_id", Cell::Id(company))
                .set_cell("code", text("SALE"))
                .set_cell("default_account_id", Cell::Id(income)),
        )
        .await;
        tx.execute(
            "UPDATE stock_posting_book SET method='fifo',landed_cost_id=$2,delivered_interim_id=$3,
                    delivered_interim_from=effective_from WHERE id=$1",
            &[&b.f.book, &landed, &interim],
        )
        .await
        .unwrap();
        tx.execute(
            "UPDATE res_company SET allow_posted_reset=true WHERE id=$1",
            &[&company],
        )
        .await
        .unwrap();
        tx.invalidate_all().await.unwrap();
        let warehouse = tx
            .query(
                "SELECT id FROM stock_warehouse WHERE company_id=$1",
                &[&company],
            )
            .await
            .unwrap()[0]
            .get(0);
        let customer = create(
            &mut tx,
            "res.partner",
            RawVals::new().set_cell("name", text("Returning customer")),
        )
        .await
        .int()
        .unwrap();
        let seller = Self {
            b,
            customer,
            interim,
            warehouse,
            before: [Decimal::ZERO; 3],
        };
        (db, seller, tx)
    }

    async fn balances(&self, tx: &mut Transaction) -> [Decimal; 3] {
        [
            posted(tx, self.b.stock).await,
            posted(tx, self.b.cost).await,
            posted(tx, self.interim).await,
        ]
    }

    /// Inventory, cost of sales and Stock Interim (Delivered) of the present case.
    async fn check(&self, tx: &mut Transaction, step: &str, expected: [&str; 3]) {
        let now = self.balances(tx).await;
        let change: Vec<Decimal> = now.iter().zip(self.before).map(|(a, b)| a - b).collect();
        let expected = expected.map(|amount| amount.parse::<Decimal>().unwrap());
        assert_eq!(change, expected, "{step}: inventory, COGS, interim");
    }

    async fn buy(&self, tx: &mut Transaction, units: i64, price: i64) {
        let details = RawVals::new().set_cell("warehouse_id", Cell::Id(self.warehouse));
        let (_, incoming) = self.b.f.buy(tx, units, price, details).await;
        incoming
            .call::<_, ()>(tx, "button_validate", ())
            .await
            .unwrap();
    }

    /// Value each warehouse on its own and open a second one. Returns its stock location.
    async fn branch(&self, tx: &mut Transaction) -> Cell {
        tx.execute(
            "UPDATE stock_posting_book SET cost_scope='site' WHERE id=$1",
            &[&self.b.f.book],
        )
        .await
        .unwrap();
        tx.invalidate_all().await.unwrap();
        let branch = create(
            tx,
            "stock.warehouse",
            RawVals::new()
                .set_cell("name", text("Second store"))
                .set_cell("code", text("WH2"))
                .set_cell("company_id", Cell::Id(self.b.f.company)),
        )
        .await;
        branch.cell(tx, "lot_stock_id").await.unwrap()
    }

    /// Buy a new product at 100 for each unit and deliver all of it to the customer.
    async fn sell(&mut self, tx: &mut Transaction, units: i64) -> Sale {
        self.before = self.balances(tx).await;
        self.b.f.item = create(
            tx,
            "product.product",
            RawVals::new()
                .set_cell("name", text("Returnable goods"))
                .set_cell("type", text("consu"))
                .set_cell("is_storable", Cell::Bool(true))
                .set_cell("invoice_policy", text("order")),
        )
        .await
        .int()
        .unwrap();
        self.buy(tx, units, 100).await;
        let receipt = tx
            .query(
                "SELECT id FROM stock_cost_distribution WHERE product_id=$1 AND event='receipt'",
                &[&self.b.f.item],
            )
            .await
            .unwrap()[0]
            .get(0);
        let order = create(
            tx,
            "sale.order",
            RawVals::new()
                .set_cell("company_id", Cell::Id(self.b.f.company))
                .set_cell("partner_id", Cell::Id(self.customer))
                .set_cell("warehouse_id", Cell::Id(self.warehouse))
                .set_commands(
                    "order_line",
                    [Command::Create(
                        RawVals::new()
                            .set_cell("product_id", Cell::Id(self.b.f.item))
                            .set_cell("product_uom_qty", Cell::Decimal(whole(units)))
                            .set_cell("price_unit", Cell::Decimal(whole(500))),
                    )],
                ),
        )
        .await;
        order.call::<_, ()>(tx, "action_confirm", ()).await.unwrap();
        let delivery = order.related(tx, "direct_delivery_id").await.unwrap();
        for step in ["action_assign", "button_validate"] {
            delivery.call::<_, ()>(tx, step, ()).await.unwrap();
        }
        self.b.hand_over(tx, self.b.operator).await;
        Sale {
            receipt,
            order,
            delivery,
        }
    }

    async fn give_back(&self, tx: &mut Transaction, sale: &Sale, units: i64) -> Records {
        let returned = self.b.give_back(tx, &sale.delivery, units).await;
        self.b.hand_over(tx, self.b.operator).await;
        returned
    }

    /// The customer brings the goods to this location of another warehouse.
    async fn give_back_to(
        &self,
        tx: &mut Transaction,
        sale: &Sale,
        units: i64,
        shelf: &Cell,
    ) -> Records {
        let back = document(tx, &sale.delivery, "action_return", "stock.picking").await;
        back.write(
            tx,
            RawVals::new().set_cell("location_dest_id", shelf.clone()),
        )
        .await
        .unwrap();
        back.related(tx, "move_ids")
            .await
            .unwrap()
            .write(
                tx,
                RawVals::new().set_cell("product_uom_qty", Cell::Decimal(whole(units))),
            )
            .await
            .unwrap();
        for step in ["action_assign", "button_validate"] {
            back.call::<_, ()>(tx, step, ()).await.unwrap();
        }
        self.b.hand_over(tx, self.b.operator).await;
        back
    }

    async fn post(&self, tx: &mut Transaction, draft: &Records, units: i64) {
        draft.write(tx, dated(self.b.f.today)).await.unwrap();
        draft
            .related(tx, "invoice_line_ids")
            .await
            .unwrap()
            .write(
                tx,
                RawVals::new().set_cell("quantity", Cell::Decimal(whole(units))),
            )
            .await
            .unwrap();
        draft.call::<_, ()>(tx, "action_post", ()).await.unwrap();
    }

    async fn invoice(&self, tx: &mut Transaction, sale: &Sale, units: i64) -> Records {
        let draft = document(
            tx,
            &sale.order,
            "action_create_draft_invoice",
            "account.move",
        )
        .await;
        self.post(tx, &draft, units).await;
        draft
    }

    async fn credit(&self, tx: &mut Transaction, returned: &Records, units: i64) -> Records {
        let draft = document(tx, returned, "action_credit_return", "account.move").await;
        self.post(tx, &draft, units).await;
        draft
    }

    /// No unit of this return is left for another credit note.
    async fn credited(&self, tx: &mut Transaction, returned: &Records) {
        let refused = tx
            .savepoint(async |tx| {
                returned
                    .call::<_, Value>(tx, "action_credit_return", ())
                    .await
            })
            .await
            .unwrap_err();
        assert!(
            refused.message().contains("awaiting a credit note"),
            "{refused}"
        );
    }

    /// Correct the cost of the receipt. The reviewer reads the split that the approval posts.
    async fn correct(&self, tx: &mut Transaction, sale: &Sale, amount: i64, split: [i64; 3]) {
        let request = self
            .b
            .draft(tx, "landed_cost", self.b.f.today, 0, amount)
            .await;
        request
            .write(
                tx,
                RawVals::new()
                    .set_cell("site_id", Cell::Id(self.warehouse))
                    .set_cell("receipt_id", Cell::Id(sale.receipt)),
            )
            .await
            .unwrap();
        self.b.submit(tx, &request).await;
        // Cost 20 · Inventory 10.00 · COGS 10.00 · Delivered interim 0.00 · Other 0.00
        let Cell::Str(estimate) = request.cell(tx, "current_estimate").await.unwrap() else {
            unreachable!("a submitted request has an estimate")
        };
        let parts: Vec<Decimal> = estimate
            .split(" · ")
            .map(|part| part.rsplit_once(' ').unwrap().1.parse().unwrap())
            .collect();
        let [inventory, cost, interim] = split;
        assert_eq!(
            parts,
            [amount, inventory, cost, interim, 0].map(whole),
            "{estimate}"
        );
        // The second approval is a repeated request. It must not post again.
        for _ in 0..2 {
            self.b.approve(tx, &request).await;
        }
    }

    /// The invoices that the cost corrections of the product name, on the allocation and in the
    /// journal, with their amounts.
    async fn corrected(&self, tx: &mut Transaction) -> Vec<(i64, Decimal)> {
        let rows = tx
            .query(
                "SELECT c.invoice_id,c.value,c.invoice_line_id,m.ref FROM stock_cost_sale_clearing c
                 JOIN account_move m ON m.id=c.account_move_id
                 WHERE c.product_id=$1 AND c.quantity=0 AND NOT c.retired ORDER BY c.id",
                &[&self.b.f.item],
            )
            .await
            .unwrap();
        rows.iter()
            .map(|row| {
                let (invoice, item): (i64, i64) = (row.get(0), row.get(2));
                let label: String = row.get(3);
                assert_eq!(
                    label,
                    format!("Sales cost · invoice #{invoice} · item #{item}")
                );
                (invoice, row.get(1))
            })
            .collect()
    }

    /// Close the period of the product in the first warehouse, or take such a close back.
    async fn period(&self, tx: &mut Transaction, kind: &str, reverses: Cell) -> Records {
        let request = self.b.draft(tx, kind, self.b.f.today, 0, 0).await;
        request
            .write(
                tx,
                RawVals::new()
                    .set_cell("site_id", Cell::Id(self.warehouse))
                    .set_cell("reverses_id", reverses),
            )
            .await
            .unwrap();
        self.b.submit(tx, &request).await;
        self.b.approve(tx, &request).await;
        request
    }

    /// The delivered balance on the book shows no amount for any order.
    async fn reconciled(&self, tx: &mut Transaction, step: &str) {
        let book = self.b.f.ledger(tx);
        let Cell::Str(balance) = book.cell(tx, "delivered_balance").await.unwrap() else {
            unreachable!("the book shows its delivered balance")
        };
        assert!(
            balance.starts_with("Total ") && balance.ends_with(" Balance 0"),
            "{step}: {balance}"
        );
    }
}

#[test]
fn a_credit_note_reverses_the_cost_at_which_the_goods_came_back() {
    run(|| async {
        let (_db, mut s, mut tx) = Seller::setup().await;
        for (correction, credit_first, left, both) in [
            (20, false, "110", "220"),
            (20, true, "110", "220"),
            (-20, false, "90", "180"),
            (-20, true, "90", "180"),
            (0, true, "100", "200"),
        ] {
            let case = format!("correction {correction}, credit first {credit_first}");
            let sale = s.sell(&mut tx, 2).await;
            s.check(&mut tx, &case, ["0", "0", "200"]).await;
            s.invoice(&mut tx, &sale, 2).await;
            s.check(&mut tx, &case, ["0", "200", "0"]).await;
            let returned = s.give_back(&mut tx, &sale, 1).await;
            s.check(&mut tx, &case, ["100", "200", "-100"]).await;

            let mut credit = None;
            if credit_first {
                credit = Some(s.credit(&mut tx, &returned, 1).await);
                s.check(&mut tx, &case, ["100", "100", "0"]).await;
            }
            if correction != 0 {
                let half = correction / 2;
                s.correct(&mut tx, &sale, correction, [half, half, 0]).await;
            }
            let credit = match credit {
                Some(credit) => credit,
                None => s.credit(&mut tx, &returned, 1).await,
            };
            s.check(&mut tx, &case, [left, left, "0"]).await;

            // Neither a second credit note nor a second posting reverses the unit again.
            s.credited(&mut tx, &returned).await;
            let repeated = tx
                .savepoint(async |tx| credit.call::<_, ()>(tx, "action_post", ()).await)
                .await;
            assert!(repeated.is_err());
            s.check(&mut tx, &case, [left, left, "0"]).await;
            for step in ["button_draft", "action_post"] {
                credit.call::<_, ()>(&mut tx, step, ()).await.unwrap();
            }
            s.check(&mut tx, &case, [left, left, "0"]).await;

            // The other unit comes back at its corrected cost and leaves nothing behind.
            let other = s.give_back(&mut tx, &sale, 1).await;
            s.credit(&mut tx, &other, 1).await;
            s.check(&mut tx, &case, [both, "0", "0"]).await;
        }
    });
}

#[test]
fn split_credit_notes_clear_the_whole_cost_of_one_return() {
    run(|| async {
        let (_db, mut s, mut tx) = Seller::setup().await;
        for (correction, inventory, cost, remaining) in [
            (30, "220.67", "311", "110.33"),
            (-30, "180.67", "291", "90.33"),
        ] {
            let case = format!("correction {correction}");
            // Three units cost 301, so that one unit has no exact cost.
            let sale = s.sell(&mut tx, 3).await;
            s.invoice(&mut tx, &sale, 2).await;
            s.invoice(&mut tx, &sale, 1).await;
            s.correct(&mut tx, &sale, 1, [0, 1, 0]).await;
            s.check(&mut tx, &case, ["0", "301", "0"]).await;
            let returned = s.give_back(&mut tx, &sale, 2).await;
            s.check(&mut tx, &case, ["200.67", "301", "-200.67"]).await;
            let unit = correction / 3;
            s.correct(&mut tx, &sale, correction, [unit * 2, unit, 0])
                .await;
            s.check(&mut tx, &case, [inventory, cost, "-200.67"]).await;

            s.credit(&mut tx, &returned, 1).await;
            s.credit(&mut tx, &returned, 1).await;
            s.check(&mut tx, &case, [inventory, remaining, "0"]).await;
            s.credited(&mut tx, &returned).await;
        }
    });
}

#[test]
fn a_correction_names_the_invoices_that_keep_their_goods() {
    run(|| async {
        let (_db, mut s, mut tx) = Seller::setup().await;
        // The first invoice waits for the credit note of one unit. It has no other unit, or one.
        for (first, amount, inventory, cost) in [(1, 20, "110", "110"), (2, 30, "110", "220")] {
            let case = format!("{first} units on the first invoice");
            s.b.f.today = s.b.travel(&mut tx, "Pacific/Pago_Pago").await;
            let sale = s.sell(&mut tx, first + 1).await;
            let older = s.invoice(&mut tx, &sale, first).await.int().unwrap();
            let newer = s.invoice(&mut tx, &sale, 1).await.int().unwrap();
            let returned = s.give_back(&mut tx, &sale, 1).await;

            let day = s.b.f.today;
            s.b.f.today = s.b.travel(&mut tx, "Pacific/Kiritimati").await;
            assert!(day < s.b.f.today);
            s.correct(&mut tx, &sale, amount, [10, amount - 10, 0])
                .await;
            let mut named = vec![(older, whole(10)), (newer, whole(10))];
            if first == 1 {
                named.remove(0);
            }
            assert_eq!(s.corrected(&mut tx).await, named, "{case}");

            // The first invoice has no later cost, so its credit note can keep the return date.
            if first == 1 {
                s.b.f.today = day;
            }
            s.credit(&mut tx, &returned, 1).await;
            s.check(&mut tx, &case, [inventory, cost, "0"]).await;
            s.credited(&mut tx, &returned).await;
        }
    });
}

#[test]
fn a_correction_stays_in_interim_for_a_kept_unit_that_is_not_invoiced() {
    run(|| async {
        let (_db, mut s, mut tx) = Seller::setup().await;
        for (correction, credit_first, left) in [
            (20, false, "110"),
            (20, true, "110"),
            (-20, false, "90"),
            (-20, true, "90"),
        ] {
            let case = format!("correction {correction}, credit first {credit_first}");
            let sale = s.sell(&mut tx, 2).await;
            s.invoice(&mut tx, &sale, 1).await;
            s.check(&mut tx, &case, ["0", "100", "100"]).await;
            // The invoiced unit comes back. The customer keeps the other one.
            let returned = s.give_back(&mut tx, &sale, 1).await;
            s.check(&mut tx, &case, ["100", "100", "0"]).await;

            let half = correction / 2;
            if credit_first {
                s.credit(&mut tx, &returned, 1).await;
                s.check(&mut tx, &case, ["100", "0", "100"]).await;
                s.correct(&mut tx, &sale, correction, [half, 0, half]).await;
            } else {
                s.correct(&mut tx, &sale, correction, [half, 0, half]).await;
                s.check(&mut tx, &case, [left, "100", &half.to_string()])
                    .await;
                s.credit(&mut tx, &returned, 1).await;
            }
            s.check(&mut tx, &case, [left, "0", left]).await;

            s.invoice(&mut tx, &sale, 1).await;
            s.check(&mut tx, &case, [left, left, "0"]).await;
        }
    });
}

#[test]
fn a_correction_after_a_full_return_to_another_warehouse_goes_to_the_cost_of_sales() {
    run(|| async {
        let (_db, mut s, mut tx) = Seller::setup().await;
        let shelf = s.branch(&mut tx).await;
        for correction in [10, -10] {
            let own = correction.to_string();
            let own = own.as_str();
            let left = (100 + correction).to_string();
            let left = left.as_str();

            // The correction comes after the credit note, and then before it.
            for credit_first in [true, false] {
                let case = format!("correction {correction}, credit first {credit_first}");
                let sale = s.sell(&mut tx, 1).await;
                s.invoice(&mut tx, &sale, 1).await;
                let returned = s.give_back_to(&mut tx, &sale, 1, &shelf).await;
                s.check(&mut tx, &case, ["100", "100", "-100"]).await;
                if credit_first {
                    s.credit(&mut tx, &returned, 1).await;
                    s.check(&mut tx, &case, ["100", "0", "0"]).await;
                }
                s.correct(&mut tx, &sale, correction, [0, correction, 0])
                    .await;
                if !credit_first {
                    s.check(&mut tx, &case, ["100", left, "-100"]).await;
                    s.credit(&mut tx, &returned, 1).await;
                }
                s.check(&mut tx, &case, ["100", own, "0"]).await;
                s.reconciled(&mut tx, &case).await;
            }

            let case = format!("correction {correction}, never invoiced");
            let sale = s.sell(&mut tx, 1).await;
            s.give_back_to(&mut tx, &sale, 1, &shelf).await;
            s.check(&mut tx, &case, ["100", "0", "0"]).await;
            s.correct(&mut tx, &sale, correction, [0, correction, 0])
                .await;
            s.check(&mut tx, &case, ["100", own, "0"]).await;
            s.reconciled(&mut tx, &case).await;

            let case = format!("correction {correction}, back to the first warehouse");
            let sale = s.sell(&mut tx, 1).await;
            s.invoice(&mut tx, &sale, 1).await;
            let returned = s.give_back(&mut tx, &sale, 1).await;
            s.credit(&mut tx, &returned, 1).await;
            s.correct(&mut tx, &sale, correction, [correction, 0, 0])
                .await;
            s.check(&mut tx, &case, [left, "0", "0"]).await;
            s.reconciled(&mut tx, &case).await;

            let case = format!("correction {correction}, delivered and not invoiced");
            let sale = s.sell(&mut tx, 1).await;
            s.correct(&mut tx, &sale, correction, [0, 0, correction])
                .await;
            s.check(&mut tx, &case, ["0", "0", left]).await;
            s.invoice(&mut tx, &sale, 1).await;
            s.check(&mut tx, &case, ["0", left, "0"]).await;
            s.reconciled(&mut tx, &case).await;
        }
    });
}

#[test]
fn goods_that_follow_a_return_to_another_warehouse_carry_only_their_own_correction() {
    run(|| async {
        let (_db, mut s, mut tx) = Seller::setup().await;
        let shelf = s.branch(&mut tx).await;
        // The second unit was invoiced before the first one came back, or it is invoiced later.
        for (correction, invoiced, step, both, cost) in [
            (20, true, ["100", "120", "0"], "210", "10"),
            (20, false, ["100", "10", "110"], "210", "10"),
            (-20, true, ["100", "80", "0"], "190", "-10"),
            (-20, false, ["100", "-10", "90"], "190", "-10"),
        ] {
            let case = format!("correction {correction}, invoiced {invoiced}");
            let half = correction / 2;
            let sale = s.sell(&mut tx, 2).await;
            if invoiced {
                s.invoice(&mut tx, &sale, 2).await;
            }
            let returned = s.give_back_to(&mut tx, &sale, 1, &shelf).await;
            if invoiced {
                s.correct(&mut tx, &sale, correction, [0, correction, 0])
                    .await;
                s.credit(&mut tx, &returned, 1).await;
            } else {
                s.correct(&mut tx, &sale, correction, [0, half, half]).await;
            }
            s.check(&mut tx, &case, step).await;
            if !invoiced {
                s.invoice(&mut tx, &sale, 1).await;
                s.check(
                    &mut tx,
                    &case,
                    [step[0], if half > 0 { "120" } else { "80" }, "0"],
                )
                .await;
            }
            // The other unit enters the first warehouse at its own corrected cost.
            let other = s.give_back(&mut tx, &sale, 1).await;
            s.credit(&mut tx, &other, 1).await;
            s.check(&mut tx, &case, [both, cost, "0"]).await;
            s.reconciled(&mut tx, &case).await;
        }

        // The same goods when the cost of sales is recognized with the delivery.
        tx.execute(
            "UPDATE stock_posting_book SET delivered_interim_id=NULL,delivered_interim_from=NULL WHERE id=$1",
            &[&s.b.f.book],
        )
        .await
        .unwrap();
        tx.invalidate_all().await.unwrap();
        let sale = s.sell(&mut tx, 2).await;
        s.check(&mut tx, "delivered", ["0", "200", "0"]).await;
        s.give_back_to(&mut tx, &sale, 1, &shelf).await;
        s.correct(&mut tx, &sale, 20, [0, 20, 0]).await;
        s.check(&mut tx, "corrected", ["100", "120", "0"]).await;
        s.give_back(&mut tx, &sale, 1).await;
        s.check(&mut tx, "all returned", ["210", "10", "0"]).await;
    });
}

#[test]
fn a_period_close_leaves_out_the_correction_of_goods_in_another_warehouse() {
    run(|| async {
        let (_db, mut s, mut tx) = Seller::setup().await;
        let shelf = s.branch(&mut tx).await;
        tx.execute(
            "UPDATE stock_posting_book SET method='periodic_average' WHERE id=$1",
            &[&s.b.f.book],
        )
        .await
        .unwrap();
        tx.invalidate_all().await.unwrap();
        let sale = s.sell(&mut tx, 2).await;
        s.invoice(&mut tx, &sale, 2).await;
        let returned = s.give_back_to(&mut tx, &sale, 1, &shelf).await;
        s.credit(&mut tx, &returned, 1).await;
        s.correct(&mut tx, &sale, 20, [0, 20, 0]).await;
        s.check(&mut tx, "corrected", ["100", "120", "0"]).await;

        // The kept unit at 110 and a new one at 130 cost 120 on average.
        s.buy(&mut tx, 1, 130).await;
        let close = s.period(&mut tx, "period_close", Cell::Null).await;
        s.check(&mut tx, "closed", ["220", "130", "0"]).await;

        // The kept unit comes back at 120. Taking the close back does not change that cost.
        let other = s.give_back_to(&mut tx, &sale, 1, &shelf).await;
        s.credit(&mut tx, &other, 1).await;
        s.check(&mut tx, "returned", ["340", "10", "0"]).await;
        let close = Cell::Id(close.int().unwrap());
        s.period(&mut tx, "period_reopen", close).await;
        s.check(&mut tx, "reopened", ["350", "0", "0"]).await;
        s.reconciled(&mut tx, "reopened").await;
    });
}

#[test]
fn a_correction_for_another_warehouse_keeps_the_cost_center_of_the_sale() {
    run(|| async {
        let (_db, mut s, mut tx) = Seller::setup().await;
        let shelf = s.branch(&mut tx).await;
        let internal = xid(&mut tx, "base", "group_user").await;
        let controlling = xid(&mut tx, "account", "group_cost_center_controlling").await;
        tx.env()
            .records("res.groups")
            .unwrap()
            .browse([internal])
            .unwrap()
            .write(
                &mut tx,
                RawVals::new().set_commands(
                    "implied_ids",
                    [Command::link(RecId::from_real(controlling).unwrap())],
                ),
            )
            .await
            .unwrap();
        s.b.hand_over(&mut tx, s.b.operator).await;
        let plan = create(
            &mut tx,
            "account.analytic.plan",
            RawVals::new().set_cell("name", text("Departments")),
        )
        .await;
        let mut centers = Vec::new();
        for name in ["Shop", "Web"] {
            let center = create(
                &mut tx,
                "account.analytic.account",
                RawVals::new()
                    .set_cell("name", text(name))
                    .set_cell("plan_id", Cell::Id(plan.int().unwrap()))
                    .set_cell("company_id", Cell::Id(s.b.f.company)),
            )
            .await;
            centers.push(center.int().unwrap());
        }
        let assign = "UPDATE stock_posting_book SET analytic_account_id=$2 WHERE id=$1";
        tx.execute(assign, &[&s.b.f.book, &centers[0]])
            .await
            .unwrap();
        tx.invalidate_all().await.unwrap();
        let sale = s.sell(&mut tx, 1).await;
        s.give_back_to(&mut tx, &sale, 1, &shelf).await;
        // The book moves to another cost center before the correction.
        tx.execute(assign, &[&s.b.f.book, &centers[1]])
            .await
            .unwrap();
        tx.invalidate_all().await.unwrap();
        s.correct(&mut tx, &sale, 10, [0, 10, 0]).await;
        s.check(&mut tx, "corrected", ["100", "10", "0"]).await;
        let lines = tx
            .query(
                "SELECT analytic_account_id,balance FROM account_move_line
                 WHERE account_id=$1 AND parent_state='posted'",
                &[&s.b.cost],
            )
            .await
            .unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].get::<_, Option<i64>>(0), Some(centers[0]));
        assert_eq!(lines[0].get::<_, Decimal>(1), whole(10));
    });
}

#[test]
fn an_upgrade_keeps_the_corrections_posted_before_it() {
    run(|| async {
        let (db, mut s, mut tx) = Seller::setup().await;
        let shelf = s.branch(&mut tx).await;
        let sale = s.sell(&mut tx, 1).await;
        s.invoice(&mut tx, &sale, 1).await;
        s.correct(&mut tx, &sale, 10, [0, 10, 0]).await;
        // The earlier version had no share of goods in another warehouse.
        tx.execute(
            "ALTER TABLE stock_cost_issue_restatement DROP COLUMN returned_amount",
            &[],
        )
        .await
        .unwrap();
        tx.execute(
            "UPDATE ir_module_module SET latest_version='1.11.0' WHERE name='valuation'",
            &[],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let system = crate::common::module_system(&db);
        let upgraded = Box::pin(system.button_immediate_upgrade(
            &system.system_env(Context::new()),
            &[erp_modules::ModuleName::new("valuation").unwrap()],
        ))
        .await
        .unwrap();
        assert!(upgraded.post_commit.is_clean());
        s.b.orm = policy_orm(&db, &upgraded.orm).await;
        let mut tx = session(&s.b.orm, s.b.operator, s.b.f.company).await;
        let old = tx
            .query(
                "SELECT amount,returned_amount FROM stock_cost_issue_restatement",
                &[],
            )
            .await
            .unwrap();
        assert_eq!(old.len(), 1);
        assert_eq!(old[0].get::<_, Decimal>(0), whole(10));
        assert_eq!(old[0].get::<_, Option<Decimal>>(1), None);

        // The goods come back with the old correction. A new one goes to the cost of sales.
        let again = |record: &Records| {
            tx.env()
                .records(record.model_name())
                .unwrap()
                .browse(record.ids())
                .unwrap()
        };
        let sale = Sale {
            receipt: sale.receipt,
            order: again(&sale.order),
            delivery: again(&sale.delivery),
        };
        let returned = s.give_back_to(&mut tx, &sale, 1, &shelf).await;
        s.credit(&mut tx, &returned, 1).await;
        s.check(&mut tx, "returned", ["110", "0", "0"]).await;
        s.correct(&mut tx, &sale, 10, [0, 10, 0]).await;
        s.check(&mut tx, "corrected", ["110", "10", "0"]).await;
        s.reconciled(&mut tx, "corrected").await;
    });
}
