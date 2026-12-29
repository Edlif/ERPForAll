// SPDX-License-Identifier: MIT OR Apache-2.0
//! The cost of a receipt changes between a customer return and its credit note.
use super::*;

/// A company that recognizes the cost of sales on the invoice date.
struct Seller {
    b: Buyer,
    customer: i64,
    interim: i64,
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
        let (_, incoming) = self.b.f.buy(tx, units, 100, RawVals::new()).await;
        incoming
            .call::<_, ()>(tx, "button_validate", ())
            .await
            .unwrap();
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

    async fn invoice(&self, tx: &mut Transaction, sale: &Sale, units: i64) {
        let draft = document(
            tx,
            &sale.order,
            "action_create_draft_invoice",
            "account.move",
        )
        .await;
        self.post(tx, &draft, units).await;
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
                RawVals::new().set_cell("receipt_id", Cell::Id(sale.receipt)),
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
