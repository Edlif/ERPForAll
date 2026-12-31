// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the hourly check of Accounting Exceptions finds in posted entries, with which evidence,
//! and what becomes of a finding when its entry changes.
#![recursion_limit = "256"]
#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

#[allow(dead_code, reason = "shared fixture of the exception suites")]
mod exception_fixture;
#[allow(dead_code, reason = "shared installation fixture")]
mod installed;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};
use erp_sdk::{Command, SUPERUSER_ID};
use exception_fixture::{
    MANY, PRICES, Shop, begin, change, check_now, day, events, facts, history, install, leg, named,
    num, one, reverse, shop, sold,
};
use installed::{big_stack, rec, text, xml_id};

/// The bill, invoice or entry lines, in their order.
async fn lines(tx: &mut Transaction, entry: i64) -> Vec<i64> {
    tx.query(
        "SELECT id::int8 FROM account_move_line \
         WHERE move_id = $1 AND display_type = 'product' ORDER BY id",
        &[&entry],
    )
    .await
    .unwrap()
    .iter()
    .map(|row| row.get(0))
    .collect()
}

#[test]
fn an_unusual_price_is_kept_with_the_prices_it_was_compared_with() {
    big_stack(price_body);
}

async fn price_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let newcomer = named(&mut tx, "res.partner", "Contoh Grosir").await;
    let product = named(&mut tx, "product.product", "Server rack").await;
    let rare = named(&mut tx, "product.product", "Generator").await;
    let price = |price: &str| vec![sold(Some(product), s.expense, "3", price)];
    history(&mut tx, &s, "in_invoice", Some(vendor), &PRICES, price).await;
    let seven = |price: &str| vec![sold(Some(rare), s.expense, "1", price)];
    history(&mut tx, &s, "in_invoice", Some(vendor), &PRICES[1..], seven).await;

    // five times the usual price, on two pieces, next to an ordinary line and a product that was
    // bought too seldom to say what is usual
    let bill = one(
        &mut tx,
        &s,
        "in_invoice",
        Some(vendor),
        vec![
            sold(Some(product), s.expense, "4", "104"),
            sold(Some(product), s.expense, "2", "500"),
            sold(Some(rare), s.expense, "1", "9000"),
        ],
    )
    .await;
    assert_eq!(s.check(&mut tx).await, 1);
    let line = lines(&mut tx, bill).await[1];
    let date = day(&mut tx, s.company, 1).await;
    let since = day(&mut tx, s.company, 400).await;
    let (year, month, _) = date.ymd();
    assert_eq!(
        facts(
            &mut tx,
            &[bill],
            "kind state confidence score move_line_id move_type journal_id partner_id account_id \
             product_id date period basis_level basis_count basis_from"
        )
        .await,
        [[
            "amount",
            "open",
            "medium",
            "77",
            &line.to_string(),
            "in_invoice",
            &s.bills.to_string(),
            &vendor.to_string(),
            &s.expense.to_string(),
            &product.to_string(),
            &date.to_string(),
            &format!("{year:04}/{month:02}"),
            "partner_product",
            "8",
            &since.to_string(),
        ]]
    );
    let values = "amount expected_amount impact ratio sigma measure accept_key signature";
    assert_eq!(
        facts(&mut tx, &[bill], values).await,
        [[
            "1000.00",
            "200.00",
            "800.00",
            "5.0000",
            "0.241730",
            "500.000000",
            &format!("p:purchase:{}:{product}", s.expense),
            &format!("amount:{line}:{}:100000", s.expense),
        ]]
    );
    assert_eq!(
        events(&mut tx, &[bill]).await,
        [("detected".to_owned(), SUPERUSER_ID.get())]
    );

    // A partner without a history is compared with all that bought the product. The price is the
    // one of a piece before the discount, whatever the unit of the line.
    let dozen = xml_id(&mut tx, "uom", "product_uom_dozen").await;
    let dear = sold(Some(product), s.expense, "1", "6000")
        .set_cell("product_uom_id", Cell::Id(dozen))
        .set_cell("discount", Cell::Decimal(num("50")));
    let cheap = sold(Some(product), s.expense, "1", "10");
    let bill = one(&mut tx, &s, "in_invoice", Some(newcomer), vec![dear, cheap]).await;
    assert_eq!(s.check(&mut tx).await, 2);
    assert_eq!(
        facts(
            &mut tx,
            &[bill],
            "basis_level basis_count amount expected_amount impact ratio measure score"
        )
        .await,
        [
            [
                "product",
                "8",
                "3000.00",
                "600.00",
                "2400.00",
                "5.0000",
                "500.000000",
                "72"
            ],
            [
                "product",
                "8",
                "10.00",
                "100.00",
                "90.00",
                "0.1000",
                "10.000000",
                "96"
            ],
        ]
    );

    // an entry dated tomorrow is compared like the others; it is not in the history itself
    let ahead = s
        .document(&mut tx, "in_invoice", Some(vendor), -1, price("500"))
        .await;
    let ahead = s.post(&mut tx, vec![ahead]).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(facts(&mut tx, &ahead, "basis_count").await, [["8"]]);
    tx.rollback().await.unwrap();
}

#[test]
fn a_line_without_product_is_compared_by_its_amount() {
    big_stack(amount_body);
}

async fn amount_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let landlord = named(&mut tx, "res.partner", "Contoh Properti").await;
    let agent = named(&mut tx, "res.partner", "Contoh Jasa").await;
    let rent = |price: &str| vec![sold(None, s.expense, "2", price)];
    let rents = history(&mut tx, &s, "in_invoice", Some(landlord), &PRICES, rent).await;
    let fee = |amount: &str| {
        vec![
            leg(s.expense, Some(agent), amount),
            leg(s.accrued, None, &format!("-{amount}")),
        ]
    };
    let fees = history(&mut tx, &s, "entry", None, &PRICES, fee).await;
    // two of them name a contact of the agent, who is the same firm
    let contact = named(&mut tx, "res.partner", "Contoh Jasa, Bandung").await;
    tx.env()
        .with_company(s.company)
        .unwrap()
        .records("res.partner")
        .unwrap()
        .browse([contact])
        .unwrap()
        .write(
            &mut tx,
            RawVals::new().set_cell("parent_id", Cell::Id(agent)),
        )
        .await
        .unwrap();
    tx.execute(
        "UPDATE account_move_line SET partner_id = $2 \
         WHERE partner_id = $3 AND move_id = ANY($1::int8[])",
        &[&fees[..2].to_vec(), &contact, &agent],
    )
    .await
    .unwrap();
    // what is no entry of the ordinary kind is not compared: a corrected price, a closing entry,
    // and an entry of another journal than a general one
    price_credit(&mut tx, &s, rents[0], "15").await;
    let others = history(&mut tx, &s, "entry", None, &["7", "7"], fee).await;
    for (entry, change) in others.iter().zip([
        "UPDATE account_move SET is_closing_entry = true WHERE id = $1 AND $2::int8 > 0",
        "UPDATE account_move_line SET journal_id = $2 WHERE move_id = $1",
    ]) {
        tx.execute(change, &[entry, &s.bills]).await.unwrap();
    }

    // the quantity of such a line says nothing; a small amount among larger ones is ordinary
    let bill = one(
        &mut tx,
        &s,
        "in_invoice",
        Some(landlord),
        vec![
            sold(None, s.expense, "10", "100"),
            sold(None, s.expense, "1", "2"),
        ],
    )
    .await;
    // Both sides of an entry are wrong together. The one of the partner is the better known.
    let accrual = one(&mut tx, &s, "entry", None, fee("500")).await;
    assert_eq!(s.check(&mut tx).await, 2);
    let evidence =
        "partner_id basis_level basis_count amount expected_amount ratio score accept_key";
    assert_eq!(
        facts(&mut tx, &[bill], evidence).await,
        [[
            &landlord.to_string(),
            "partner",
            "8",
            "1000.00",
            "200.00",
            "5.0000",
            "72",
            &format!("n:purchase:{landlord}:{}", s.expense),
        ]]
    );
    assert_eq!(
        facts(&mut tx, &[accrual], evidence).await,
        [[
            &agent.to_string(),
            "partner",
            "8",
            "500.00",
            "100.00",
            "5.0000",
            "72",
            &format!("e:{}:{}:1", s.general, s.expense),
        ]]
    );
    // without a partner it is compared with the same side of the account in the journal
    let wages = |amount: &str| {
        vec![
            leg(s.other_expense, None, amount),
            leg(s.accrued, None, &format!("-{amount}")),
        ]
    };
    history(&mut tx, &s, "entry", None, &PRICES, wages).await;
    let accrual = one(&mut tx, &s, "entry", None, wages("500")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(
        facts(
            &mut tx,
            &[accrual],
            "basis_level basis_count score account_id"
        )
        .await,
        [["journal", "16", "75", &s.accrued.to_string()]]
    );
    tx.rollback().await.unwrap();
}

/// Leaves out the copies: the bills of these tests repeat on purpose.
async fn no_copies(tx: &mut Transaction, s: &Shop) {
    change(tx, &s.settings, "check_duplicate", Cell::Bool(false))
        .await
        .unwrap();
}

/// Has a reviewer decide on the findings of `entries`; the review itself has its own tests.
async fn decide(tx: &mut Transaction, entries: &[i64], state: &str) {
    tx.execute(
        "UPDATE account_exception SET state = $2 WHERE move_id = ANY($1::int8[])",
        &[&entries, &state],
    )
    .await
    .unwrap();
}

/// Posts a credit note that takes `amount` off the price of the bill, dated 30 days ago.
async fn price_credit(tx: &mut Transaction, s: &Shop, bill: i64, amount: &str) {
    let date = day(tx, s.company, 30).await;
    let credit = reverse(tx, s, bill, "price", date).await;
    credit
        .related(tx, "invoice_line_ids")
        .await
        .unwrap()
        .write(
            tx,
            RawVals::new().set_cell("price_unit", Cell::Decimal(num(amount))),
        )
        .await
        .unwrap();
    credit.call::<_, ()>(tx, "action_post", ()).await.unwrap();
    s.settle(tx).await;
}

/// Lets the bills of the company post their dimensions; returns two cost centers.
async fn dimensions(tx: &mut Transaction, s: &Shop) -> [i64; 2] {
    let env = tx.env().with_company(s.company).unwrap();
    env.records("res.company")
        .unwrap()
        .browse([s.company])
        .unwrap()
        .write(
            tx,
            RawVals::new().set_cell("native_bill_dimensions", Cell::Bool(true)),
        )
        .await
        .unwrap();
    let plan = named(tx, "account.analytic.plan", "Cost Center").await;
    let centers = ["Bandung", "Jakarta"].map(|name| {
        RawVals::new()
            .set_cell("name", text(name))
            .set_cell("company_id", Cell::Id(s.company))
            .set_cell("plan_id", Cell::Id(plan))
    });
    let centers = env
        .records("account.analytic.account")
        .unwrap()
        .create(tx, centers.to_vec())
        .await
        .unwrap()
        .ids();
    [centers[0], centers[1]]
}

/// `line` with its cost on two cost centers, 0.6% and the rest.
fn split(line: RawVals, centers: [i64; 2]) -> RawVals {
    line.set_cell(
        "analytic_distribution",
        Cell::Json(std::sync::Arc::new(json!({
            centers[0].to_string(): 0.6,
            centers[1].to_string(): 99.4,
        }))),
    )
}

#[test]
fn corrections_and_doubtful_entries_do_not_say_what_is_usual() {
    big_stack(past_body);
}

async fn past_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    no_copies(&mut tx, &s).await;
    let centers = dimensions(&mut tx, &s).await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let product = named(&mut tx, "product.product", "Server rack").await;
    let price = |price: &str| vec![sold(Some(product), s.expense, "2", price)];
    let known = history(&mut tx, &s, "in_invoice", Some(vendor), &MANY[..15], price).await;
    // a line that posting divides over two cost centers is one line of 130
    let line = split(price("130").remove(0), centers);
    let divided = s
        .document(&mut tx, "in_invoice", Some(vendor), 30, vec![line])
        .await;
    // an old price, and one line that is returned on the bill of another product
    let old = s
        .document(&mut tx, "in_invoice", Some(vendor), 401, price("7"))
        .await;
    let returned = s
        .document(
            &mut tx,
            "in_invoice",
            Some(vendor),
            30,
            vec![
                sold(Some(product), s.expense, "-2", "9"),
                sold(None, s.expense, "1", "900"),
            ],
        )
        .await;
    s.post(&mut tx, vec![divided, old, returned]).await;
    // a bill that is credited in full, which counts no more, and one whose price is corrected
    let date = day(&mut tx, s.company, 30).await;
    reverse(&mut tx, &s, known[0], "cancel", date).await;
    price_credit(&mut tx, &s, known[1], "15").await;

    let bill = one(&mut tx, &s, "in_invoice", Some(vendor), price("400")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    let basis = "basis_count expected_amount ratio sigma";
    assert_eq!(
        facts(&mut tx, &[bill], basis).await,
        [["15", "210.00", "3.8095", "0.197845"]]
    );
    // What waits for a review or was confirmed as wrong does not count, what was found right does.
    // The same price comes back: twice it is told, then it is known.
    let again = one(&mut tx, &s, "in_invoice", Some(vendor), price("400")).await;
    let third = one(&mut tx, &s, "in_invoice", Some(vendor), price("400")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(facts(&mut tx, &[again], "basis_count").await, [["16"]]);
    assert!(facts(&mut tx, &[third], "id").await.is_empty());
    decide(&mut tx, &[bill, again], "corrected").await;
    let fourth = one(&mut tx, &s, "in_invoice", Some(vendor), price("400")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(facts(&mut tx, &[fourth], "basis_count").await, [["16"]]);
    decide(&mut tx, &[bill, again], "valid").await;
    let fifth = one(&mut tx, &s, "in_invoice", Some(vendor), price("1000")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(facts(&mut tx, &[fifth], "basis_count").await, [["18"]]);
    tx.rollback().await.unwrap();
}

#[test]
fn an_accepted_price_is_accepted_for_the_product_whoever_sells_it() {
    big_stack(accepted_body);
}

async fn accepted_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let other = named(&mut tx, "res.partner", "Contoh Grosir").await;
    let product = named(&mut tx, "product.product", "Server rack").await;
    let price = |price: &str| vec![sold(Some(product), s.expense, "1", price)];
    history(&mut tx, &s, "in_invoice", Some(vendor), &MANY, price).await;
    let first = one(&mut tx, &s, "in_invoice", Some(vendor), price("400")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    decide(&mut tx, &[first], "valid").await;
    // within 10% of it, and further away
    let near = one(&mut tx, &s, "in_invoice", Some(other), price("440")).await;
    assert_eq!(s.check(&mut tx).await, 0);
    let far = one(&mut tx, &s, "in_invoice", Some(other), price("450")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert!(facts(&mut tx, &[near], "id").await.is_empty());
    assert_eq!(facts(&mut tx, &[far], "state").await, [["open"]]);
    // a review that is taken back takes back what it taught
    decide(&mut tx, &[first], "corrected").await;
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(facts(&mut tx, &[near], "state").await, [["open"]]);
    tx.rollback().await.unwrap();
}

#[test]
fn an_account_that_such_lines_never_use_is_found_once_for_the_document() {
    big_stack(account_body);
}

async fn account_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    no_copies(&mut tx, &s).await;
    let mut vendors = Vec::new();
    for name in [
        "Contoh Supplier",
        "Contoh Grosir",
        "Contoh Impor",
        "Contoh Properti",
    ] {
        vendors.push(named(&mut tx, "res.partner", name).await);
    }
    let [vendor, second, buyer, landlord] = vendors[..] else {
        panic!("four vendors");
    };
    let product = named(&mut tx, "product.product", "Printer").await;
    let paper = named(&mut tx, "product.product", "Paper").await;
    let fixed = ["100"; 8];
    let usual = |price: &str| vec![sold(Some(product), s.expense, "1", price); 9];
    history(&mut tx, &s, "in_invoice", Some(vendor), &fixed, usual).await;

    let wrong = |amounts: &[&str]| -> Vec<RawVals> {
        amounts
            .iter()
            .map(|amount| sold(Some(product), s.other_expense, "1", amount))
            .collect()
    };
    let mut documents = Vec::new();
    // two wrong lines around a right one, and the same mistake once more in the same hour
    let mut mixed = wrong(&["100", "50"]);
    mixed.insert(1, sold(Some(product), s.expense, "1", "100"));
    for (partner, lines) in [(second, mixed), (vendor, wrong(&["100"]))] {
        documents.push(
            s.document(&mut tx, "in_invoice", Some(partner), 1, lines)
                .await,
        );
    }
    let bills = s.post(&mut tx, documents).await;
    assert_eq!(s.check(&mut tx).await, 1);
    let line = lines(&mut tx, bills[0]).await[0];
    assert_eq!(
        facts(
            &mut tx,
            &bills,
            "kind move_id move_line_id account_id expected_account_id amount impact score \
             confidence basis_level basis_count signature"
        )
        .await,
        [[
            "account",
            &bills[0].to_string(),
            &line.to_string(),
            &s.other_expense.to_string(),
            &s.expense.to_string(),
            "150.00",
            "150.00",
            "95",
            "high",
            "product",
            "73",
            &format!("account:{}:{}:15000", bills[0], s.other_expense),
        ]]
    );

    // a vendor who is billed on the account for something else is no exception, a new one is
    let scanner = named(&mut tx, "product.product", "Scanner").await;
    let usual = |price: &str| vec![sold(Some(scanner), s.expense, "1", price)];
    history(&mut tx, &s, "in_invoice", Some(vendor), &fixed, usual).await;
    let elsewhere = |price: &str| vec![sold(Some(paper), s.other_expense, "1", price)];
    history(&mut tx, &s, "in_invoice", Some(buyer), &["5"], elsewhere).await;
    for (partner, found) in [(landlord, 1), (buyer, 0)] {
        let line = sold(Some(scanner), s.other_expense, "1", "100");
        one(&mut tx, &s, "in_invoice", Some(partner), vec![line]).await;
        assert_eq!(s.check(&mut tx).await, found, "{partner}");
    }

    // Lines without product: by the partner of a bill, by journal and partner of an entry.
    let rent = |price: &str| vec![sold(None, s.expense, "1", price)];
    history(&mut tx, &s, "in_invoice", Some(landlord), &fixed, rent).await;
    let fee = |account: i64| {
        vec![
            leg(account, Some(landlord), "100"),
            leg(s.accrued, None, "-100"),
        ]
    };
    history(&mut tx, &s, "entry", None, &fixed, |_| fee(s.income)).await;
    let rented = one(
        &mut tx,
        &s,
        "in_invoice",
        Some(landlord),
        vec![sold(None, s.other_expense, "1", "100")],
    )
    .await;
    let accrued = one(&mut tx, &s, "entry", None, fee(s.other_expense)).await;
    assert_eq!(s.check(&mut tx).await, 2);
    for (entry, usual) in [(rented, s.expense), (accrued, s.income)] {
        assert_eq!(
            facts(
                &mut tx,
                &[entry],
                "expected_account_id basis_level basis_count score"
            )
            .await,
            [[&usual.to_string(), "partner", "8", "60"]]
        );
    }
    // Told again while it waits. Once it is found right, the partner uses the account.
    let rent = |s: &Shop| vec![sold(None, s.other_expense, "1", "100")];
    let next = one(&mut tx, &s, "in_invoice", Some(landlord), rent(&s)).await;
    assert_eq!(s.check(&mut tx).await, 1);
    decide(&mut tx, &[rented, next], "valid").await;
    one(&mut tx, &s, "in_invoice", Some(landlord), rent(&s)).await;
    assert_eq!(s.check(&mut tx).await, 0);
    tx.rollback().await.unwrap();
}

#[test]
fn a_mark_on_a_line_does_not_take_it_out_of_the_check() {
    big_stack(marks_body);
}

async fn marks_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let accrual = |amount: &str| {
        vec![
            leg(s.expense, None, amount),
            leg(s.accrued, None, &format!("-{amount}")),
        ]
    };
    // as few entries as say what is usual, so each of them has to count
    let past = history(&mut tx, &s, "entry", None, &PRICES, accrual).await;
    let mut wrong = Vec::new();
    for _ in 0..2 {
        wrong.push(one(&mut tx, &s, "entry", None, accrual("1000")).await);
    }
    // the person who enters a line can keep it on its side, or name the asset it belongs to
    let project: i64 = tx
        .query(
            "INSERT INTO account_asset (name, asset_type, company_id, state, acquisition_date, \
                    method, method_number, method_period, journal_id, account_asset_id) \
             VALUES ('Warehouse', 'cip', $1, 'draft', now(), 'linear', 5, 12, $2, $3) \
             RETURNING id::int8",
            &[&s.company, &s.general, &s.expense],
        )
        .await
        .unwrap()[0]
        .get(0);
    for (entries, change) in [
        ([past[0], wrong[0]], "is_storno = $2::int8 > 0"),
        ([past[1], wrong[1]], "asset_id = $2::int8"),
    ] {
        tx.execute(
            &format!("UPDATE account_move_line SET {change} WHERE move_id = ANY($1::int8[])"),
            &[&entries.to_vec(), &project],
        )
        .await
        .unwrap();
    }
    assert_eq!(s.check(&mut tx).await, 2);
    assert_eq!(
        facts(&mut tx, &wrong, "kind amount basis_count").await,
        [["amount", "1000.00", "9"], ["amount", "1000.00", "9"]]
    );
    tx.rollback().await.unwrap();
}

#[test]
fn a_decision_on_an_account_covers_the_amount_that_was_reviewed() {
    big_stack(covered_body);
}

async fn covered_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    no_copies(&mut tx, &s).await;
    s.allow_reset(&mut tx).await;
    let landlord = named(&mut tx, "res.partner", "Contoh Properti").await;
    let rent = |price: &str| vec![sold(None, s.expense, "1", price)];
    history(&mut tx, &s, "in_invoice", Some(landlord), &["100"; 8], rent).await;
    let line = vec![sold(None, s.other_expense, "1", "100")];
    let bill = one(&mut tx, &s, "in_invoice", Some(landlord), line).await;
    assert_eq!(s.check(&mut tx).await, 1);
    let entry = s.entries(&tx, &[bill]);
    let correct = async |tx: &mut Transaction, price: &str| {
        entry.call::<_, ()>(tx, "button_draft", ()).await.unwrap();
        entry
            .related(tx, "invoice_line_ids")
            .await
            .unwrap()
            .write(
                tx,
                RawVals::new().set_cell("price_unit", Cell::Decimal(num(price))),
            )
            .await
            .unwrap();
        entry.call::<_, ()>(tx, "action_post", ()).await.unwrap();
        s.settle(tx).await;
        s.restart(tx).await;
        s.check(tx).await
    };
    // it waited for a review with the old amount, which is closed
    assert_eq!(correct(&mut tx, "110").await, 1);
    let shown = "state amount";
    assert_eq!(
        facts(&mut tx, &[bill], shown).await,
        [["closed", "100.00"], ["open", "110.00"]]
    );
    // it was decided: the decision stays, and the larger amount waits for one of its own
    for state in ["valid", "corrected"] {
        tx.execute(
            "UPDATE account_exception SET state = $2 WHERE move_id = $1 AND state <> 'closed'",
            &[&bill, &state],
        )
        .await
        .unwrap();
        assert_eq!(correct(&mut tx, "110").await, 0, "{state}");
        assert_eq!(correct(&mut tx, "9000").await, 1, "{state}");
        assert_eq!(
            facts(&mut tx, &[bill], shown).await[1..],
            [[state, "110.00"], ["open", "9000.00"]]
        );
        tx.execute(
            "DELETE FROM account_exception WHERE move_id = $1 AND state = 'open'",
            &[&bill],
        )
        .await
        .unwrap();
    }
    tx.rollback().await.unwrap();
}

#[test]
fn ordinary_bookkeeping_raises_nothing_and_each_mistake_is_found() {
    big_stack(ordinary_body);
}

async fn ordinary_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let centers = dimensions(&mut tx, &s).await;
    let dozen = xml_id(&mut tx, "uom", "product_uom_dozen").await;
    let customer = named(&mut tx, "res.partner", "Contoh Toko").await;
    let passer = named(&mut tx, "res.partner", "Contoh Pelanggan").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let soap = named(&mut tx, "product.product", "Soap").await;
    let phone = named(&mut tx, "product.product", "Phone").await;
    let cleaning = named(&mut tx, "product.product", "Cleaning").await;

    // the past months: a list price, two price tiers, a service, and an accrual every month
    let soaps = |price: &str| vec![sold(Some(soap), s.income, "24", price)];
    let sales = history(
        &mut tx,
        &s,
        "out_invoice",
        Some(customer),
        &["5"; 40],
        soaps,
    )
    .await;
    let tiers = [
        "60", "60", "60", "60", "60", "60", "600", "600", "600", "600",
    ];
    let phones = |price: &str| vec![sold(Some(phone), s.income, "1", price)];
    history(&mut tx, &s, "out_invoice", Some(customer), &tiers, phones).await;
    let cleaned = |price: &str| vec![sold(Some(cleaning), s.expense, "1", price)];
    let bills = history(
        &mut tx,
        &s,
        "in_invoice",
        Some(vendor),
        &["1000000"; 12],
        cleaned,
    )
    .await;
    let accrual = |amount: &str| {
        vec![
            leg(s.other_expense, None, amount),
            leg(s.accrued, None, &format!("-{amount}")),
        ]
    };
    let months = [
        "12000000", "11500000", "12600000", "12000000", "11800000", "12300000", "12100000",
        "11900000", "12400000", "12000000", "11700000",
    ];
    history(&mut tx, &s, "entry", None, &months, accrual).await;
    // the three months that can be checked, with the widest setting
    let from = day(&mut tx, s.company, 92).await;
    for (field, value) in [
        ("scan_from", Cell::Date(from)),
        ("sensitivity", text("more")),
    ] {
        change(&mut tx, &s.settings, field, value).await.unwrap();
    }
    assert_eq!(s.check(&mut tx).await, 0);

    // An ordinary week. The soap is sold by the dozen, and at 60% off; the phone in the higher
    // tier; the cleaning is divided over two cost centers.
    let mut week = Vec::new();
    let by_dozen =
        sold(Some(soap), s.income, "2", "60").set_cell("product_uom_id", Cell::Id(dozen));
    let promotion =
        sold(Some(soap), s.income, "24", "5").set_cell("discount", Cell::Decimal(num("60")));
    for (kind, partner, lines) in [
        ("out_invoice", customer, vec![by_dozen]),
        ("out_invoice", passer, vec![promotion]),
        ("out_invoice", passer, phones("600")),
        ("out_refund", customer, soaps("5")),
        (
            "in_invoice",
            vendor,
            vec![split(cleaned("1000000").remove(0), centers)],
        ),
    ] {
        week.push(s.document(&mut tx, kind, Some(partner), 2, lines).await);
    }
    week.push(
        s.document(&mut tx, "entry", None, 2, accrual("12200000"))
            .await,
    );
    let week = s.post(&mut tx, week).await;
    // the accrual is reversed the day after, one invoice is credited in full, and a price of a
    // bill is corrected
    let date = day(&mut tx, s.company, 1).await;
    reverse(&mut tx, &s, week[5], "cancel", date).await;
    reverse(&mut tx, &s, sales[39], "cancel", date).await;
    price_credit(&mut tx, &s, bills[11], "25000").await;
    assert_eq!(s.check(&mut tx).await, 0);

    change(&mut tx, &s.settings, "sensitivity", text("fewer"))
        .await
        .unwrap();
    // the mistakes: a price with a zero too many, on a line that is divided as well, a bill on
    // another account, the bill of the week once more, and an accrual with a zero too many
    let mut mistakes = Vec::new();
    for (kind, partner, lines) in [
        ("out_invoice", Some(passer), soaps("50")),
        (
            "in_invoice",
            Some(vendor),
            vec![split(cleaned("10000000").remove(0), centers)],
        ),
        (
            "in_invoice",
            Some(vendor),
            vec![sold(Some(cleaning), s.other_expense, "1", "990000")],
        ),
        ("in_invoice", Some(vendor), cleaned("1000000")),
        ("entry", None, accrual("120000000")),
    ] {
        mistakes.push(s.document(&mut tx, kind, partner, 1, lines).await);
    }
    let mistakes = s.post(&mut tx, mistakes).await;
    assert_eq!(s.check(&mut tx).await, 5);
    let mut found = Vec::new();
    for entry in &mistakes {
        let mut one = facts(&mut tx, &[*entry], "kind confidence amount impact").await;
        assert_eq!(one.len(), 1);
        found.push(one.remove(0));
    }
    assert_eq!(
        found,
        [
            ["amount", "high", "1200.00", "1080.00"],
            ["amount", "high", "10000000.00", "9000000.00"],
            ["account", "medium", "990000.00", "990000.00"],
            ["duplicate", "medium", "1000000.00", "1000000.00"],
            ["amount", "high", "120000000.00", "108000000.00"],
        ]
    );
    // the finding is on the line of the bill, not on one of its parts
    let line = lines(&mut tx, mistakes[1]).await[0];
    assert_eq!(
        facts(&mut tx, &mistakes[1..2], "move_line_id").await,
        [[line.to_string()]]
    );
    // and everything read once more is still no reason to doubt the rest
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 0);
    let all: i64 = tx
        .query("SELECT count(*) FROM account_exception", &[])
        .await
        .unwrap()[0]
        .get(0);
    assert_eq!(all, 5);
    tx.rollback().await.unwrap();
}

#[test]
fn a_finding_follows_its_entry_until_a_person_decides() {
    big_stack(lifecycle_body);
}

async fn lifecycle_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    no_copies(&mut tx, &s).await;
    s.allow_reset(&mut tx).await;
    let landlord = named(&mut tx, "res.partner", "Contoh Properti").await;
    let rent = |price: &str| vec![sold(None, s.expense, "1", price)];
    history(&mut tx, &s, "in_invoice", Some(landlord), &MANY, rent).await;
    let bill = one(&mut tx, &s, "in_invoice", Some(landlord), rent("1000")).await;
    let worker = xml_id(&mut tx, "account_exceptions", "user_checker").await;
    tx.commit().await.unwrap();

    // a step that is interrupted leaves nothing; the next one starts where it did
    let mut job = begin(&orm, worker).await;
    assert_eq!(s.check(&mut job).await, 1);
    job.rollback().await.unwrap();
    let mut job = begin(&orm, worker).await;
    assert!(facts(&mut job, &[bill], "id").await.is_empty());
    assert_eq!(s.check(&mut job).await, 1);
    job.commit().await.unwrap();
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let basis = "state basis_count expected_amount";
    assert_eq!(
        facts(&mut tx, &[bill], basis).await,
        [["open", "16", "100.00"]]
    );
    assert_eq!(
        events(&mut tx, &[bill]).await,
        [("detected".to_owned(), worker)]
    );

    // read again, it is the same finding: silent with the same evidence, brought up to date with
    // another
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(events(&mut tx, &[bill]).await.len(), 1);
    one(&mut tx, &s, "in_invoice", Some(landlord), rent("100")).await;
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(
        facts(&mut tx, &[bill], basis).await,
        [["open", "17", "100.00"]]
    );
    let mut history = vec![
        ("detected".to_owned(), worker),
        ("updated".to_owned(), SUPERUSER_ID.get()),
    ];
    assert_eq!(events(&mut tx, &[bill]).await, history);

    // a rule that is off looks for nothing, so it closes nothing
    change(&mut tx, &s.settings, "check_amount", Cell::Bool(false))
        .await
        .unwrap();
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(facts(&mut tx, &[bill], "state").await, [["open"]]);
    change(&mut tx, &s.settings, "check_amount", Cell::Bool(true))
        .await
        .unwrap();

    // Taken back to draft, the entry has nothing left to review. The same mistake posted again is
    // a new finding, and posting the right amount closes that one.
    let entry = s.entries(&tx, &[bill]);
    entry
        .call::<_, ()>(&mut tx, "button_draft", ())
        .await
        .unwrap();
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(
        facts(&mut tx, &[bill], "state reviewed_by").await,
        [["closed", ""]]
    );
    history.push(("closed".to_owned(), SUPERUSER_ID.get()));
    assert_eq!(events(&mut tx, &[bill]).await, history);
    entry
        .call::<_, ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    s.settle(&mut tx).await;
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 1);
    entry
        .call::<_, ()>(&mut tx, "button_draft", ())
        .await
        .unwrap();
    entry
        .related(&mut tx, "invoice_line_ids")
        .await
        .unwrap()
        .write(
            &mut tx,
            RawVals::new().set_cell("price_unit", Cell::Decimal(num("100"))),
        )
        .await
        .unwrap();
    entry
        .call::<_, ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    s.settle(&mut tx).await;
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(
        facts(&mut tx, &[bill], "state").await,
        [["closed"], ["closed"]]
    );

    // what a person decided stays, however often the entry is read
    for (days, state) in [(3, "corrected"), (2, "valid")] {
        let amount = format!("{days}000");
        let document = s
            .document(&mut tx, "in_invoice", Some(landlord), days, rent(&amount))
            .await;
        let decided = s.post(&mut tx, vec![document]).await[0];
        assert_eq!(s.check(&mut tx).await, 1);
        decide(&mut tx, &[decided], state).await;
        s.restart(&mut tx).await;
        assert_eq!(s.check(&mut tx).await, 0);
        assert_eq!(facts(&mut tx, &[decided], "state").await, [[state]]);
        assert_eq!(events(&mut tx, &[decided]).await.len(), 1);
    }
    tx.rollback().await.unwrap();
}

#[test]
fn a_reversal_closes_a_finding_when_it_takes_the_entry_back() {
    big_stack(reversal_body);
}

async fn reversal_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let customer = named(&mut tx, "res.partner", "Contoh Toko").await;
    let accrual = |amount: &str| {
        vec![
            leg(s.expense, None, amount),
            leg(s.accrued, None, &format!("-{amount}")),
        ]
    };
    history(&mut tx, &s, "entry", None, &MANY, accrual).await;
    let sale = |amount: &str| vec![sold(None, s.income, "1", amount)];
    history(&mut tx, &s, "out_invoice", Some(customer), &MANY, sale).await;
    // the last day of the past month, and the first of this one
    let today = day(&mut tx, s.company, 0).await;
    let rows = tx
        .query(
            "SELECT date_trunc('month', d)::date - 1, date_trunc('month', d)::date \
             FROM (SELECT $1::date AS d) t",
            &[&today],
        )
        .await
        .unwrap();
    let (last, first): (Date, Date) = (rows[0].get(0), rows[0].get(1));
    let from = day(&mut tx, s.company, 60).await;
    change(&mut tx, &s.settings, "scan_from", Cell::Date(from))
        .await
        .unwrap();
    s.check(&mut tx).await;

    let mut entries = Vec::new();
    for (kind, partner, lines) in [
        ("entry", None, accrual("1000")),
        ("entry", None, accrual("5000")),
        ("out_invoice", Some(customer), sale("1000")),
        ("out_invoice", Some(customer), sale("5000")),
    ] {
        let mut document = s.document(&mut tx, kind, partner, 0, lines).await;
        document.insert("date".into(), Cell::Date(last));
        if partner.is_some() {
            document.insert("invoice_date".into(), Cell::Date(last));
        }
        entries.extend(s.post(&mut tx, vec![document]).await);
    }
    assert_eq!(s.check(&mut tx).await, 4);
    // an accrual reversed the month after leaves its own month wrong
    reverse(&mut tx, &s, entries[0], "cancel", first).await;
    reverse(&mut tx, &s, entries[1], "cancel", last).await;
    reverse(&mut tx, &s, entries[2], "cancel", first).await;
    // a credit note for a part, still a draft
    reverse(&mut tx, &s, entries[3], "refund", first).await;
    // the reversals are no findings themselves
    assert_eq!(s.check(&mut tx).await, 0);
    let mut states = Vec::new();
    for entry in &entries {
        states.extend(facts(&mut tx, &[*entry], "state").await.concat());
    }
    assert_eq!(states, ["open", "closed", "closed", "open"]);
    // Found right, the accrual that stood in its month says what is usual. The other one does not.
    decide(&mut tx, &entries[..1], "valid").await;
    let next = one(&mut tx, &s, "entry", None, accrual("9000")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(facts(&mut tx, &[next], "basis_count").await, [["17"]]);
    tx.rollback().await.unwrap();
}

#[test]
fn a_mistake_that_was_taken_back_is_found_when_it_is_made_again() {
    big_stack(repeated_body);
}

async fn repeated_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    no_copies(&mut tx, &s).await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let product = named(&mut tx, "product.product", "Server rack").await;
    let line = |account: i64, price: &str| vec![sold(Some(product), account, "1", price)];
    history(&mut tx, &s, "in_invoice", Some(vendor), &MANY, |price| {
        line(s.expense, price)
    })
    .await;
    let today = day(&mut tx, s.company, 0).await;
    let mut mistakes = Vec::new();
    // Nobody marks an exception: the credit note closes it. The second time it comes before the
    // check has read the bill.
    for (round, found) in [2, 0, 2, 2].into_iter().enumerate() {
        let dear = one(
            &mut tx,
            &s,
            "in_invoice",
            Some(vendor),
            line(s.expense, "1000"),
        )
        .await;
        let moved = line(s.other_expense, "100");
        let moved = one(&mut tx, &s, "in_invoice", Some(vendor), moved).await;
        if found > 0 {
            assert_eq!(s.check(&mut tx).await, found, "{round}");
            for (entry, kind) in [(dear, "amount"), (moved, "account")] {
                assert_eq!(
                    facts(&mut tx, &[entry], "kind state").await,
                    [[kind, "open"]]
                );
            }
        }
        for entry in [dear, moved] {
            reverse(&mut tx, &s, entry, "cancel", today).await;
            mistakes.push(entry);
        }
        assert_eq!(s.check(&mut tx).await, 0, "{round}");
    }
    // read once more from the start, they are no new exceptions
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(
        facts(&mut tx, &mistakes, "state").await.concat(),
        ["closed"; 6]
    );
    tx.rollback().await.unwrap();
}

#[test]
fn the_settings_of_the_company_decide_what_is_looked_for() {
    big_stack(settings_body);
}

async fn settings_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let landlord = named(&mut tx, "res.partner", "Contoh Properti").await;
    let rent = |price: &str| vec![sold(None, s.expense, "1", price)];
    history(
        &mut tx,
        &s,
        "in_invoice",
        Some(landlord),
        &["100"; 40],
        rent,
    )
    .await;
    // 1.4 and 1.6 times the usual, and another account
    let mut documents = Vec::new();
    for line in [
        rent("140"),
        rent("160"),
        vec![sold(None, s.other_expense, "1", "100")],
    ] {
        documents.push(
            s.document(&mut tx, "in_invoice", Some(landlord), 1, line)
                .await,
        );
    }
    let bills = s.post(&mut tx, documents).await;
    let bill_journal = Command::set([rec(s.bills)]);
    let mut settings = Vec::new();
    for (field, value) in [
        ("sensitivity", text("fewer")),
        ("sensitivity", text("standard")),
        ("sensitivity", text("more")),
        ("min_impact", Cell::Decimal(num("60"))),
        ("min_impact", Cell::Decimal(num("100.01"))),
        ("min_impact", Cell::Decimal(num("0"))),
        ("check_account", Cell::Bool(false)),
        ("check_amount", Cell::Bool(false)),
    ] {
        settings.push(RawVals::new().set_cell(field, value));
    }
    settings.push(
        RawVals::new()
            .set_cell("check_account", Cell::Bool(true))
            .set_cell("check_amount", Cell::Bool(true))
            .set_commands("excluded_journal_ids", [bill_journal]),
    );
    let mut found = Vec::new();
    for vals in settings {
        s.settings.write(&mut tx, vals).await.unwrap();
        tx.execute("DELETE FROM account_exception", &[])
            .await
            .unwrap();
        s.restart(&mut tx).await;
        s.check(&mut tx).await;
        let mut kinds = Vec::new();
        for bill in &bills {
            kinds.push(facts(&mut tx, &[*bill], "kind").await.concat().concat());
        }
        found.push(kinds);
    }
    assert_eq!(
        found,
        [
            ["", "", "account"],
            ["", "amount", "account"],
            ["amount", "amount", "account"],
            ["", "amount", "account"],
            ["", "", ""],
            ["amount", "amount", "account"],
            ["amount", "amount", ""],
            ["", "", ""],
            ["", "", ""],
        ]
    );

    // the button uses the same rules and says what it found
    s.settings
        .write(
            &mut tx,
            RawVals::new().set_commands("excluded_journal_ids", [Command::clear()]),
        )
        .await
        .unwrap();
    s.restart(&mut tx).await;
    let config = s.settings.int().unwrap();
    assert_eq!(
        check_now(&mut tx, config).await.unwrap(),
        "Checked 3 entries, 3 exceptions found."
    );
    let Cell::Str(card) = s.settings.cell(&mut tx, "dashboard_card").await.unwrap() else {
        panic!("the settings have a card");
    };
    let card: Json = erp_sdk::serde_json::from_str(&card).unwrap();
    assert_eq!(card["stats"][0]["count"], 2);
    tx.rollback().await.unwrap();
}
