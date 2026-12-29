// SPDX-License-Identifier: MIT OR Apache-2.0
//! Vendor documents that look like a second copy of an earlier one: which pairs the hourly check
//! of Accounting Exceptions finds, how sure it is of them, and what is a recurring charge.
#![recursion_limit = "256"]
#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

#[allow(dead_code, reason = "shared fixture of the exception suites")]
mod exception_fixture;
#[allow(dead_code, reason = "shared installation fixture")]
mod installed;
use erp_sdk::prelude::*;
use erp_sdk::{Command, SUPERUSER_ID};
use exception_fixture::{
    Shop, begin, change, day, events, facts, install, named, num, one, reverse, shop, sold,
};
use installed::{big_stack, rec, text};

/// Posts bills of 100 dated so many days ago, in this order.
async fn bills(tx: &mut Transaction, s: &Shop, vendor: i64, days: &[i32]) -> Vec<i64> {
    let mut documents = Vec::new();
    for days in days {
        let line = sold(None, s.expense, "1", "100");
        documents.push(
            s.document(tx, "in_invoice", Some(vendor), *days, vec![line])
                .await,
        );
    }
    s.post(tx, documents).await
}

/// The documents that the findings of `entries` name, by the document they are on.
async fn originals(tx: &mut Transaction, entries: &[i64]) -> Vec<(i64, i64)> {
    facts(tx, entries, "move_id related_move_id")
        .await
        .iter()
        .map(|pair| (pair[0].parse().unwrap(), pair[1].parse().unwrap()))
        .collect()
}

async fn state(tx: &mut Transaction, entry: i64) -> Vec<String> {
    facts(tx, &[entry], "state").await.concat()
}

async fn decide(tx: &mut Transaction, entries: &[i64], state: &str) {
    tx.execute(
        "UPDATE account_exception SET state = $2 WHERE move_id = ANY($1::int8[])",
        &[&entries, &state],
    )
    .await
    .unwrap();
}

#[test]
fn a_vendor_document_like_an_earlier_one_is_found_with_it() {
    big_stack(pairs_body);
}

async fn pairs_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let rack = named(&mut tx, "product.product", "Server rack").await;
    let shelf = named(&mut tx, "product.product", "Shelf").await;
    // three ways to a total of 100
    let lines = |what: &str| {
        let (product, quantity, price) = match what {
            "racks" => (rack, "2", "50"),
            "shelves" => (shelf, "2", "50"),
            _ => (rack, "1", "100"),
        };
        vec![sold(Some(product), s.expense, quantity, price)]
    };
    type Paper = (&'static str, i32, &'static str, &'static str);
    let bill = |days, what, number| -> Paper { ("in_invoice", days, what, number) };
    // type, days ago, lines and number of two documents of one vendor
    let cases: [(Paper, Paper, Option<[&str; 2]>); 13] = [
        // the same lines
        (
            bill(5, "racks", "INV-1"),
            bill(5, "racks", "INV-1 copy"),
            Some(["high", "90"]),
        ),
        (
            bill(5, "racks", ""),
            ("in_receipt", 4, "racks", ""),
            Some(["medium", "70"]),
        ),
        // other lines on the same day, with numbers alike and not
        (
            bill(5, "racks", "INV/77"),
            bill(5, "shelves", "inv-77"),
            Some(["medium", "70"]),
        ),
        (
            bill(5, "racks", "2026-0077"),
            bill(5, "rack", "INV 2026/0077/A"),
            Some(["medium", "70"]),
        ),
        (
            bill(5, "racks", "INV/77"),
            bill(5, "shelves", "INV/78"),
            Some(["low", "50"]),
        ),
        (
            bill(5, "racks", ""),
            bill(5, "rack", ""),
            Some(["low", "50"]),
        ),
        (
            bill(5, "racks", "INV/77"),
            bill(4, "rack", "INV-77"),
            Some(["low", "50"]),
        ),
        // 31 days apart, whichever was entered first, and one day more
        (
            bill(35, "racks", ""),
            bill(4, "rack", ""),
            Some(["low", "50"]),
        ),
        (
            bill(4, "racks", ""),
            bill(35, "rack", ""),
            Some(["low", "50"]),
        ),
        (bill(36, "racks", ""), bill(4, "racks", ""), None),
        // credit notes among each other only, and nothing on the side of the customers
        (
            ("in_refund", 5, "racks", ""),
            ("in_refund", 5, "racks", ""),
            Some(["high", "90"]),
        ),
        (bill(5, "racks", ""), ("in_refund", 5, "racks", ""), None),
        (
            ("out_invoice", 5, "racks", ""),
            ("out_invoice", 5, "racks", ""),
            None,
        ),
    ];
    let mut documents = Vec::new();
    for (n, (first, second, _)) in cases.iter().enumerate() {
        let vendor = named(&mut tx, "res.partner", &format!("Contoh Supplier {n}")).await;
        for (kind, days, what, number) in [first, second] {
            let mut document = s
                .document(&mut tx, kind, Some(vendor), *days, lines(what))
                .await;
            if !number.is_empty() {
                document.insert("ref".into(), text(number));
            }
            documents.push(document);
        }
    }
    let from = day(&mut tx, s.company, 40).await;
    // the prices of the racks differ, which is another kind of exception
    for (field, value) in [
        ("scan_from", Cell::Date(from)),
        ("check_amount", Cell::Bool(false)),
    ] {
        change(&mut tx, &s.settings, field, value).await.unwrap();
    }
    let posted = s.post(&mut tx, documents).await;
    s.check(&mut tx).await;
    for ((first, second, expected), pair) in cases.iter().zip(posted.chunks(2)) {
        let found = facts(&mut tx, pair, "confidence score move_id related_move_id").await;
        let expected: Vec<Vec<String>> = expected
            .iter()
            .map(|[confidence, score]| {
                vec![
                    (*confidence).to_owned(),
                    (*score).to_owned(),
                    pair[1].to_string(),
                    pair[0].to_string(),
                ]
            })
            .collect();
        assert_eq!(found, expected, "{first:?} {second:?}");
    }

    let date = day(&mut tx, s.company, 5).await;
    let (year, month, _) = date.ymd();
    let evidence = "kind state move_line_id move_type journal_id date period account_id product_id \
                    amount impact expected_amount basis_level signature";
    assert_eq!(
        facts(&mut tx, &posted[..2], evidence).await,
        [[
            "duplicate",
            "open",
            "",
            "in_invoice",
            &s.bills.to_string(),
            &date.to_string(),
            &format!("{year:04}/{month:02}"),
            "",
            "",
            "100.00",
            "100.00",
            "",
            "",
            &format!("duplicate:{}:{}", posted[1], posted[0]),
        ]]
    );
    assert_eq!(
        events(&mut tx, &posted[..2]).await,
        [("detected".to_owned(), SUPERUSER_ID.get())]
    );
    tx.rollback().await.unwrap();
}

#[test]
fn only_a_document_of_the_same_vendor_company_currency_and_total_is_the_same() {
    big_stack(same_body);
}

async fn same_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let elsewhere = shop(&mut tx, "Contoh Grosir").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let other = named(&mut tx, "res.partner", "Contoh Impor").await;
    let contact = named(&mut tx, "res.partner", "Contoh Supplier, Bandung").await;
    s.entries(&tx, &[])
        .env()
        .records("res.partner")
        .unwrap()
        .browse([contact])
        .unwrap()
        .write(
            &mut tx,
            RawVals::new().set_cell("parent_id", Cell::Id(vendor)),
        )
        .await
        .unwrap();
    bills(&mut tx, &elsewhere, vendor, &[2]).await;
    bills(&mut tx, &s, other, &[2]).await;
    let line = |price: &str| vec![sold(None, s.expense, "1", price)];
    one(&mut tx, &s, "in_invoice", Some(vendor), line("100.01")).await;
    let foreign = bills(&mut tx, &s, vendor, &[2]).await;
    tx.execute(
        "UPDATE account_move m SET currency_id = \
           (SELECT id FROM res_currency c WHERE c.id <> m.currency_id ORDER BY id LIMIT 1) \
         WHERE id = $1",
        &[&foreign[0]],
    )
    .await
    .unwrap();
    let first = bills(&mut tx, &s, vendor, &[2]).await;
    assert_eq!(s.check(&mut tx).await, 0);

    // a contact is the same firm
    let copy = bills(&mut tx, &s, contact, &[2]).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(originals(&mut tx, &copy).await, [(copy[0], first[0])]);
    assert_eq!(
        facts(&mut tx, &copy, "partner_id").await,
        [[vendor.to_string()]]
    );
    tx.rollback().await.unwrap();
}

#[test]
fn a_recurring_charge_is_no_copy_and_the_charge_entered_twice_is() {
    big_stack(recurring_body);
}

async fn recurring_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let from = day(&mut tx, s.company, 40).await;
    change(&mut tx, &s.settings, "scan_from", Cell::Date(from))
        .await
        .unwrap();
    // the rent on the first of the month; the last month between has 28 days
    let landlord = named(&mut tx, "res.partner", "Contoh Properti").await;
    let rent = bills(&mut tx, &s, landlord, &[156, 125, 94, 63, 32, 4]).await;
    assert_eq!(s.check(&mut tx).await, 0);
    let twice = bills(&mut tx, &s, landlord, &[3]).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(originals(&mut tx, &twice).await, [(twice[0], rent[5])]);
    // that one was a mistake, so a day between two rents is still no rhythm
    decide(&mut tx, &twice, "corrected").await;
    let again = bills(&mut tx, &s, landlord, &[2]).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(originals(&mut tx, &again).await, [(again[0], twice[0])]);

    // a delivery every day by a new vendor is told once
    let courier = named(&mut tx, "res.partner", "Contoh Kurir").await;
    let daily = bills(&mut tx, &s, courier, &[7, 6, 5, 4, 3]).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(originals(&mut tx, &daily).await, [(daily[1], daily[0])]);
    // two copies of one day are two findings: a copy is no rhythm
    let copies = bills(&mut tx, &s, courier, &[3, 3]).await;
    assert_eq!(s.check(&mut tx).await, 2);
    assert_eq!(
        originals(&mut tx, &copies).await,
        [(copies[0], daily[4]), (copies[1], copies[0])]
    );
    // what was wrong says nothing about the next day
    decide(&mut tx, &copies, "corrected").await;
    let next = bills(&mut tx, &s, courier, &[2, 2]).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(originals(&mut tx, &next).await, [(next[1], next[0])]);
    // once two on a day are found right, two on a day are usual, until that is taken back
    decide(&mut tx, &next, "valid").await;
    let last = bills(&mut tx, &s, courier, &[1, 1]).await;
    assert_eq!(s.check(&mut tx).await, 0);
    decide(&mut tx, &next, "open").await;
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(originals(&mut tx, &last).await, [(last[1], last[0])]);

    // a rhythm of more than half a year ago is none
    let gardener = named(&mut tx, "res.partner", "Contoh Taman").await;
    let work = bills(&mut tx, &s, gardener, &[230, 200, 33, 3]).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(originals(&mut tx, &work).await, [(work[3], work[2])]);
    tx.rollback().await.unwrap();
}

#[test]
fn a_copy_is_found_and_closed_from_both_of_its_documents() {
    big_stack(both_body);
}

async fn both_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    tx.execute(
        "UPDATE res_company SET allow_posted_reset = true WHERE id = $1",
        &[&s.company],
    )
    .await
    .unwrap();
    tx.invalidate_model("res.company", None).await.unwrap();
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    // a draft that waited, posted after the bill was entered once more
    let line = vec![sold(None, s.expense, "1", "100")];
    let draft = s
        .document(&mut tx, "in_invoice", Some(vendor), 2, line)
        .await;
    let first = s
        .entries(&tx, &[])
        .create(&mut tx, vec![draft])
        .await
        .unwrap();
    let copy = bills(&mut tx, &s, vendor, &[2]).await[0];
    assert_eq!(s.check(&mut tx).await, 0);
    let post = async |tx: &mut Transaction, minutes: i32| {
        first.call::<_, ()>(tx, "action_post", ()).await.unwrap();
        tx.execute(
            "UPDATE account_move_line \
             SET write_date = now() AT TIME ZONE 'UTC' - make_interval(mins => $2) \
             WHERE move_id = $1",
            &[&first.int().unwrap(), &minutes],
        )
        .await
        .unwrap();
    };
    post(&mut tx, 50).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(
        originals(&mut tx, &[copy]).await,
        [(copy, first.int().unwrap())]
    );
    // the same evidence once more is no news
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(events(&mut tx, &[copy]).await.len(), 1);

    // The first document turns out to be another one. Only that one is read again.
    let set_price = async |tx: &mut Transaction, price: &str, minutes: i32| {
        first.call::<_, ()>(tx, "button_draft", ()).await.unwrap();
        first
            .related(tx, "invoice_line_ids")
            .await
            .unwrap()
            .write(
                tx,
                RawVals::new().set_cell("price_unit", Cell::Decimal(num(price))),
            )
            .await
            .unwrap();
        post(tx, minutes).await;
    };
    set_price(&mut tx, "90", 40).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(state(&mut tx, copy).await, ["closed"]);
    // the same after all, and then taken back to draft
    set_price(&mut tx, "100", 30).await;
    assert_eq!(s.check(&mut tx).await, 1);
    first
        .call::<_, ()>(&mut tx, "button_draft", ())
        .await
        .unwrap();
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(state(&mut tx, copy).await, ["closed", "closed"]);

    // two bills found alike, both taken back in full on one day: the credit notes are no copies
    let more = named(&mut tx, "res.partner", "Contoh Impor").await;
    let pair = bills(&mut tx, &s, more, &[2, 2]).await;
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 1);
    let today = day(&mut tx, s.company, 0).await;
    reverse(&mut tx, &s, pair[0], "cancel", today).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(state(&mut tx, pair[1]).await, ["closed"]);
    reverse(&mut tx, &s, pair[1], "cancel", today).await;
    // and neither is the bill that replaces them
    bills(&mut tx, &s, more, &[2]).await;
    s.restart(&mut tx).await;
    assert_eq!(s.check(&mut tx).await, 0);
    tx.rollback().await.unwrap();
}

#[test]
fn the_settings_of_the_company_hold_for_copies_too() {
    big_stack(settings_body);
}

async fn settings_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let copy = bills(&mut tx, &s, vendor, &[2, 2]).await;
    let settings = [
        (
            RawVals::new().set_cell("check_duplicate", Cell::Bool(false)),
            0,
        ),
        (
            RawVals::new()
                .set_cell("check_duplicate", Cell::Bool(true))
                .set_cell("min_impact", Cell::Decimal(num("100.01"))),
            0,
        ),
        (
            RawVals::new()
                .set_cell("min_impact", Cell::Decimal(num("100")))
                .set_commands("excluded_journal_ids", [Command::set([rec(s.bills)])]),
            0,
        ),
        (
            RawVals::new().set_commands("excluded_journal_ids", [Command::clear()]),
            1,
        ),
        // a rule that is off looks for nothing, so it closes nothing
        (
            RawVals::new().set_cell("check_duplicate", Cell::Bool(false)),
            0,
        ),
    ];
    for (n, (vals, found)) in settings.into_iter().enumerate() {
        s.settings.write(&mut tx, vals).await.unwrap();
        s.restart(&mut tx).await;
        assert_eq!(s.check(&mut tx).await, found, "{n}");
    }
    assert_eq!(state(&mut tx, copy[1]).await, ["open"]);
    tx.rollback().await.unwrap();
}
