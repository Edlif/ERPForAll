// SPDX-License-Identifier: MIT OR Apache-2.0
//! A vendor's bank account that changed while bills pay to it: which changes the hourly check of
//! Accounting Exceptions tells, on which bills, and what it means that a reviewer verified one.
#![recursion_limit = "256"]
#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

#[allow(dead_code, reason = "shared fixture of the exception suites")]
mod exception_fixture;
#[allow(dead_code, reason = "shared installation fixture")]
mod installed;
use erp_sdk::prelude::*;
use erp_sdk::{Command, ErrorKind, Orm, SUPERUSER_ID};
use exception_fixture::{
    Shop, answer, begin, bulk, change, day, events, exceptions, facts, finding, hide, install, leg,
    named, next, num, one, person, reopen, reverse, shop, sold,
};
use installed::{big_stack, policy_orm, rec, text, xml_id};

const ME: i64 = SUPERUSER_ID.get();

fn banks(tx: &Transaction, ids: &[i64]) -> Records {
    tx.env()
        .records("res.partner.bank")
        .unwrap()
        .browse(ids.iter().copied())
        .unwrap()
}

/// A new bank account of `partner`.
async fn bank(tx: &mut Transaction, partner: i64, number: &str) -> i64 {
    let vals = RawVals::new()
        .set_cell("partner_id", Cell::Id(partner))
        .set_cell("account_number", text(number));
    banks(tx, &[])
        .create(tx, vec![vals])
        .await
        .unwrap()
        .int()
        .unwrap()
}

/// A contact of the firm `vendor`.
async fn contact(tx: &mut Transaction, vendor: i64) -> i64 {
    let id = named(tx, "res.partner", "Contoh Supplier, Bandung").await;
    let main = xml_id(tx, "base", "main_company").await;
    let env = tx.env().with_company(main).unwrap();
    env.records("res.partner")
        .unwrap()
        .browse([id])
        .unwrap()
        .write(tx, RawVals::new().set_cell("parent_id", Cell::Id(vendor)))
        .await
        .unwrap();
    id
}

/// Writes `field` of the contact.
async fn edit(tx: &mut Transaction, contact: i64, field: &'static str, value: Cell) {
    tx.env()
        .records("res.partner")
        .unwrap()
        .browse([contact])
        .unwrap()
        .write(tx, RawVals::new().set_cell(field, value))
        .await
        .unwrap();
}

async fn set(tx: &mut Transaction, bank: i64, field: &'static str, value: Cell) {
    banks(tx, &[bank])
        .write(tx, RawVals::new().set_cell(field, value))
        .await
        .unwrap();
}

/// Lets the bank account of this test pass for one that was there before its bills.
async fn older(tx: &mut Transaction, bank: i64) {
    tx.execute(
        "UPDATE res_partner_bank SET create_date = create_date - interval '1 day' WHERE id = $1",
        &[&bank],
    )
    .await
    .unwrap();
}

/// A posted bill of `amount` that pays to `bank`, or to the first account of the vendor.
async fn bill(tx: &mut Transaction, s: &Shop, vendor: i64, amount: &str, bank: Option<i64>) -> i64 {
    let line = sold(None, s.expense, "1", amount);
    let mut document = s
        .document(tx, "in_invoice", Some(vendor), 1, vec![line])
        .await;
    if let Some(bank) = bank {
        document.insert("partner_bank_id".into(), Cell::Id(bank));
    }
    s.post(tx, vec![document]).await[0]
}

/// Moves the times of a bank account and of a bill back by so many days.
async fn age(tx: &mut Transaction, table: &str, id: i64, created: i32, written: i32) {
    tx.flush().await.unwrap();
    tx.execute(
        &format!(
            "UPDATE {table} SET create_date = now() AT TIME ZONE 'UTC' - make_interval(days => $2), \
                    write_date = now() AT TIME ZONE 'UTC' - make_interval(days => $3) WHERE id = $1"
        ),
        &[&id, &created, &written],
    )
    .await
    .unwrap();
}

/// Settles `amount` of the bill, as a payment does.
async fn pay(tx: &mut Transaction, s: &Shop, vendor: i64, bill: i64, amount: &str) {
    let due = "SELECT id::int8, account_id::int8 FROM account_move_line \
               WHERE move_id = $1 AND (display_type = 'payment_term' OR account_id = $2)";
    let row = &tx.query(due, &[&bill, &0_i64]).await.unwrap()[0];
    let (owed, payable): (i64, i64) = (row.get(0), row.get(1));
    let legs = vec![
        leg(payable, Some(vendor), amount),
        leg(s.accrued, None, &format!("-{amount}")),
    ];
    let paid = one(tx, s, "entry", None, legs).await;
    let paid: i64 = tx.query(due, &[&paid, &payable]).await.unwrap()[0].get(0);
    let items = s.entries(tx, &[]).env().records("account.move.line");
    items
        .unwrap()
        .browse([owed, paid])
        .unwrap()
        .call::<_, ()>(tx, "reconcile", ())
        .await
        .unwrap();
}

/// Takes the credit note off the bill it is matched with.
async fn unmatch(tx: &mut Transaction, credit: &Records) {
    credit
        .related(tx, "line_ids")
        .await
        .unwrap()
        .call::<_, ()>(tx, "remove_move_reconcile", ())
        .await
        .unwrap();
}

/// What the history of the findings of `entries` says about each step.
async fn told(tx: &mut Transaction, entries: &[i64]) -> Vec<[String; 2]> {
    tx.query(
        "SELECT v.action::text, COALESCE(v.note, '') FROM account_exception_event v \
         JOIN account_exception e ON e.id = v.exception_id \
         WHERE e.move_id = ANY($1::int8[]) ORDER BY v.id",
        &[&entries],
    )
    .await
    .unwrap()
    .iter()
    .map(|row| [row.get(0), row.get(1)])
    .collect()
}

/// The one finding of `entry` in `state`.
async fn finding_of(tx: &mut Transaction, entry: i64, state: &str) -> i64 {
    let rows = tx
        .query(
            "SELECT id::int8 FROM account_exception WHERE move_id = $1 AND state = $2",
            &[&entry, &state],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "{state}");
    rows[0].get(0)
}

/// "Mark as corrected" in the form.
async fn correct(tx: &mut Transaction, id: i64) -> Result<()> {
    tx.savepoint(async |tx| {
        exceptions(tx, &[id])
            .call(tx, "action_mark_corrected", (None::<String>,))
            .await
    })
    .await
}

async fn states(tx: &mut Transaction, entries: &[i64]) -> Vec<String> {
    facts(tx, entries, "state").await.concat()
}

#[test]
fn a_changed_number_is_told_on_each_bill_that_is_still_to_be_paid() {
    big_stack(changed_body);
}

async fn changed_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let clerk = person(&mut tx, s.company, "group_account_user", "clerk").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let account = bank(&mut tx, vendor, "123-456-1111").await;
    let first = bill(&mut tx, &s, vendor, "100", None).await;
    let second = bill(&mut tx, &s, vendor, "200", None).await;
    let paid = bill(&mut tx, &s, vendor, "300", None).await;
    pay(&mut tx, &s, vendor, paid, "300").await;
    let elsewhere = bank(&mut tx, vendor, "999").await;
    let other = bill(&mut tx, &s, vendor, "400", Some(elsewhere)).await;
    let line = vec![sold(None, s.expense, "1", "500")];
    let draft = s
        .document(&mut tx, "in_invoice", Some(vendor), 1, line)
        .await;
    let draft = s
        .entries(&tx, &[])
        .create(&mut tx, vec![draft])
        .await
        .unwrap();
    // an account that nobody wrote after its bills were entered is taken as known
    assert_eq!(s.check(&mut tx).await, 0);

    // another order, a bank's name, an archived account and another way to write the number
    let mut tx = next(&orm, &mut tx, ME).await;
    for (field, value) in [
        ("sequence", Cell::Int(1)),
        ("bank_name", text("Bank Contoh")),
        ("active", Cell::Bool(false)),
        ("account_number", text("123 456 1111")),
    ] {
        set(&mut tx, account, field, value).await;
        assert_eq!(s.check(&mut tx).await, 0, "{field}");
    }
    set(&mut tx, account, "active", Cell::Bool(true)).await;

    tx.commit().await.unwrap();
    let people = policy_orm(&db, &orm).await;
    let mut tx = begin(&people, clerk).await;
    set(&mut tx, account, "account_number", text("123-456-5678")).await;
    tx.flush().await.unwrap();
    let changed_on: String = tx
        .query(
            "SELECT write_date::text FROM res_partner_bank WHERE id = $1",
            &[&account],
        )
        .await
        .unwrap()[0]
        .get(0);
    let mut tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 3);
    let evidence = "kind state confidence score move_type journal_id partner_id partner_bank_id \
                    bank_named amount impact bank_number bank_previous changed_on changed_by period";
    let period = facts(&mut tx, &[first], "to_char(date,'YYYY/MM')")
        .await
        .concat();
    let expected = |confidence: &str, score: &str, names: bool, amount: &str| {
        vec![
            "bank".to_owned(),
            "open".to_owned(),
            confidence.to_owned(),
            score.to_owned(),
            "in_invoice".to_owned(),
            s.bills.to_string(),
            vendor.to_string(),
            account.to_string(),
            names.to_string(),
            amount.to_owned(),
            amount.to_owned(),
            "1234565678".to_owned(),
            "1234561111".to_owned(),
            changed_on.clone(),
            clerk.to_string(),
            period[0].clone(),
        ]
    };
    // a payment of the last one could still choose the changed account
    assert_eq!(
        facts(&mut tx, &[first, second, other], evidence).await,
        [
            expected("high", "90", true, "100.00"),
            expected("high", "90", true, "200.00"),
            expected("medium", "70", false, "400.00")
        ]
    );
    assert!(facts(&mut tx, &[paid], "id").await.is_empty());

    // the change is known by now: a new order does not tell it again, under another name
    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, account, "sequence", Cell::Int(5)).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(events(&mut tx, &[first, second]).await.len(), 2);
    // a bill that is posted while nobody has verified the account
    draft
        .call::<_, ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    assert_eq!(s.check(&mut tx).await, 1);
    let late = draft.int().unwrap();
    assert_eq!(facts(&mut tx, &[late], "impact").await, [["500.00"]]);

    // What is still to pay is at stake. The exception stays when the money went to the new
    // account before anybody looked.
    pay(&mut tx, &s, vendor, first, "40").await;
    pay(&mut tx, &s, vendor, second, "200").await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(
        facts(&mut tx, &[first, second], "state impact amount").await,
        [["open", "60.00", "100.00"], ["open", "200.00", "200.00"]]
    );
    assert_eq!(
        told(&mut tx, &[first]).await,
        [["detected", ""], ["updated", ""]]
    );

    // the known number again
    set(&mut tx, account, "account_number", text("1234561111")).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(
        facts(&mut tx, &[first, second, other, late], "state reviewed_by").await,
        [["closed", ""]; 4]
    );
    tx.rollback().await.unwrap();
}

#[test]
fn another_account_of_a_known_vendor_is_told_on_its_bills() {
    big_stack(added_body);
}

async fn added_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    s.allow_reset(&mut tx).await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let contact = contact(&mut tx, vendor).await;
    let old = bank(&mut tx, vendor, "111").await;
    let earlier = bill(&mut tx, &s, vendor, "100", None).await;
    // one bill, still unpaid, of a vendor with one account; a vendor paid in cash so far; one
    // with an account and no bill yet; and a new one, whose first bill waits as a draft
    let single = named(&mut tx, "res.partner", "Contoh Impor").await;
    bank(&mut tx, single, "222").await;
    let only = bill(&mut tx, &s, single, "110", None).await;
    let cash = named(&mut tx, "res.partner", "Contoh Kurir").await;
    let by_cash = bill(&mut tx, &s, cash, "120", None).await;
    let later = named(&mut tx, "res.partner", "Contoh Properti").await;
    let known = bank(&mut tx, later, "333").await;
    let fresh = named(&mut tx, "res.partner", "Contoh Taman").await;
    let line = vec![sold(None, s.expense, "1", "130")];
    let draft = s
        .document(&mut tx, "in_invoice", Some(fresh), 1, line)
        .await;
    let draft = s
        .entries(&tx, &[])
        .create(&mut tx, vec![draft])
        .await
        .unwrap();
    assert_eq!(s.check(&mut tx).await, 0);

    let mut tx = next(&orm, &mut tx, ME).await;
    let added = bank(&mut tx, contact, "444").await;
    assert_eq!(s.check(&mut tx).await, 1);
    let keeps = bill(&mut tx, &s, vendor, "101", Some(old)).await;
    let uses = bill(&mut tx, &s, vendor, "102", Some(added)).await;
    assert_eq!(s.check(&mut tx).await, 2);
    let evidence = "kind confidence score bank_number bank_previous impact partner_id";
    let expected = |confidence, score, impact| {
        ["bank", confidence, score, "444", "", impact].map(str::to_owned)
    };
    for (entry, expected) in [
        (earlier, expected("low", "50", "100.00")),
        (keeps, expected("low", "50", "101.00")),
        (uses, expected("medium", "70", "102.00")),
    ] {
        let expected = [&expected[..], &[vendor.to_string()]].concat();
        assert_eq!(facts(&mut tx, &[entry], evidence).await, [expected]);
    }

    // the bill goes back to draft to pay to the new account, and is posted again
    let moved = bank(&mut tx, single, "555").await;
    let entry = s.entries(&tx, &[only]);
    entry
        .call::<_, ()>(&mut tx, "button_draft", ())
        .await
        .unwrap();
    assert_eq!(s.check(&mut tx).await, 0);
    entry
        .write(
            &mut tx,
            RawVals::new().set_cell("partner_bank_id", Cell::Id(moved)),
        )
        .await
        .unwrap();
    entry
        .call::<_, ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(
        facts(&mut tx, &[only], "score bank_number").await,
        [["70", "555"]]
    );

    // the first account of a vendor we have bought from, also on the bill without an account
    let given = bank(&mut tx, cash, "666").await;
    let transfer = bill(&mut tx, &s, cash, "121", Some(given)).await;
    assert_eq!(s.check(&mut tx).await, 2);
    assert_eq!(
        facts(&mut tx, &[by_cash, transfer], "score").await,
        [["70"], ["70"]]
    );

    // a new vendor is known with what was entered first
    let first = bank(&mut tx, fresh, "777").await;
    draft
        .write(
            &mut tx,
            RawVals::new().set_cell("partner_bank_id", Cell::Id(first)),
        )
        .await
        .unwrap();
    draft
        .call::<_, ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    assert_eq!(s.check(&mut tx).await, 0);
    let newer = named(&mut tx, "res.partner", "Contoh Jasa").await;
    let own = bank(&mut tx, newer, "888").await;
    older(&mut tx, own).await;
    let bought = bill(&mut tx, &s, newer, "140", None).await;
    let opening = bill(&mut tx, &s, later, "150", None).await;
    assert_eq!(s.check(&mut tx).await, 0);
    // and from then on every change is told, also of an account that had no bill at the start
    for (account, entry, before) in [
        (first, draft.int().unwrap(), "777"),
        (own, bought, "888"),
        (known, opening, "333"),
    ] {
        set(&mut tx, account, "account_number", text("000")).await;
        assert_eq!(s.check(&mut tx).await, 1, "{before}");
        assert_eq!(
            facts(&mut tx, &[entry], "score bank_number bank_previous").await,
            [["90", "000", before]]
        );
    }
    tx.rollback().await.unwrap();
}

#[test]
fn the_first_account_of_a_vendor_whose_bill_was_reset_has_to_be_confirmed() {
    big_stack(reset_body);
}

async fn reset_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    s.allow_reset(&mut tx).await;
    let vendor = named(&mut tx, "res.partner", "Contoh Kurir").await;
    let entry = bill(&mut tx, &s, vendor, "100", None).await;
    assert_eq!(s.check(&mut tx).await, 0);

    // the check finds the bill as a draft, which keeps the number it was posted with
    let mut tx = next(&orm, &mut tx, ME).await;
    let document = s.entries(&tx, &[entry]);
    document
        .call::<_, ()>(&mut tx, "button_draft", ())
        .await
        .unwrap();
    let given = bank(&mut tx, vendor, "222").await;
    assert_eq!(s.check(&mut tx).await, 0);
    document
        .write(
            &mut tx,
            RawVals::new().set_cell("partner_bank_id", Cell::Id(given)),
        )
        .await
        .unwrap();
    document
        .call::<_, ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(
        facts(
            &mut tx,
            &[entry],
            "score bank_named bank_number bank_previous"
        )
        .await,
        [["70", "true", "222", ""]]
    );
    tx.rollback().await.unwrap();
}

#[test]
fn a_new_account_is_told_on_the_open_bills_of_its_vendor() {
    big_stack(vendor_body);
}

async fn vendor_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let contact = contact(&mut tx, vendor).await;
    let stranger = named(&mut tx, "res.partner", "Contoh Impor").await;
    let old = bank(&mut tx, vendor, "111").await;
    let kept = bank(&mut tx, vendor, "333").await;
    bank(&mut tx, stranger, "999").await;
    let before = bill(&mut tx, &s, contact, "100", Some(old)).await;
    let line = vec![sold(None, s.expense, "1", "110")];
    let mut without = s
        .document(&mut tx, "in_receipt", Some(vendor), 1, line)
        .await;
    without.insert("partner_bank_id".into(), Cell::Null);
    let without = s.post(&mut tx, vec![without]).await[0];
    let elsewhere = bill(&mut tx, &s, vendor, "120", Some(kept)).await;
    let paid = bill(&mut tx, &s, vendor, "130", Some(old)).await;
    pay(&mut tx, &s, vendor, paid, "130").await;
    let theirs = bill(&mut tx, &s, stranger, "140", None).await;
    // what the vendor owes, or is owed as a customer, is not paid to it
    let line = |amount: &str| vec![sold(None, s.expense, "1", amount)];
    let owed = [
        one(&mut tx, &s, "in_refund", Some(vendor), line("150")).await,
        one(&mut tx, &s, "out_invoice", Some(vendor), line("160")).await,
    ];
    assert_eq!(s.check(&mut tx).await, 0);

    // the known account is archived and another one takes its place
    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, old, "active", Cell::Bool(false)).await;
    let added = bank(&mut tx, vendor, "222").await;
    assert_eq!(s.check(&mut tx).await, 3);
    let bills = [before, without, elsewhere];
    assert_eq!(
        facts(
            &mut tx,
            &bills,
            "state confidence score bank_named bank_number impact"
        )
        .await,
        [
            ["open", "medium", "70", "false", "222", "100.00"],
            ["open", "medium", "70", "false", "222", "110.00"],
            ["open", "low", "50", "false", "222", "120.00"],
        ]
    );
    let rest = [paid, theirs, owed[0], owed[1]];
    assert!(facts(&mut tx, &rest, "id").await.is_empty());
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(events(&mut tx, &bills).await.len(), 3);

    // whoever verifies the account has answered for all of them
    let one = finding_of(&mut tx, elsewhere, "open").await;
    answer(&mut tx, one, "action_no_action", "Called the vendor.")
        .await
        .unwrap();
    assert_eq!(states(&mut tx, &bills).await, ["valid"; 3]);
    assert_eq!(s.check(&mut tx).await, 0);
    // a change of the account that is known now
    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, added, "account_number", text("444")).await;
    assert_eq!(s.check(&mut tx).await, 3);
    for (entry, score) in [(before, "90"), (without, "90"), (elsewhere, "70")] {
        let last = facts(&mut tx, &[entry], "state score").await.pop().unwrap();
        assert_eq!(last, ["open", score]);
    }
    set(&mut tx, added, "account_number", text("222")).await;
    assert_eq!(s.check(&mut tx).await, 0);
    for entry in bills {
        assert_eq!(states(&mut tx, &[entry]).await, ["valid", "closed"]);
    }
    tx.rollback().await.unwrap();
}

#[test]
fn a_verified_account_settles_its_other_exceptions_until_it_changes_again() {
    big_stack(verified_body);
}

async fn verified_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let branch = shop(&mut tx, "Contoh Grosir").await;
    let accountant = person(&mut tx, s.company, "group_account_user", "accountant").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let contact = contact(&mut tx, vendor).await;
    let account = bank(&mut tx, vendor, "111").await;
    let mut bills = Vec::new();
    for amount in ["100", "101", "102"] {
        bills.push(bill(&mut tx, &s, vendor, amount, None).await);
    }
    let theirs = bill(&mut tx, &branch, vendor, "103", None).await;
    hide(&mut tx, bills[2]).await;
    s.check(&mut tx).await;
    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, account, "account_number", text("222")).await;
    assert_eq!(s.check(&mut tx).await, 4);
    let reviewed = finding_of(&mut tx, bills[0], "open").await;
    let name: String = tx
        .query(
            "SELECT name::text FROM account_move WHERE id = $1",
            &[&bills[0]],
        )
        .await
        .unwrap()[0]
        .get(0);
    tx.commit().await.unwrap();

    // One answer is enough: it is the account that was verified. That holds for a bill the
    // reviewer may not read as well, and not for another company.
    let people = policy_orm(&db, &orm).await;
    let mut tx = begin(&people, accountant).await;
    let method = "action_no_action";
    answer(&mut tx, reviewed, method, "Called the vendor.")
        .await
        .unwrap();
    let who = accountant.to_string();
    let along = format!("The bank account was verified in the review of {name}.");
    let decided = [
        ["valid", &who, "Called the vendor."],
        ["valid", &who, &along],
        ["valid", &who, &along],
    ];
    let shown = "state reviewed_by note";
    assert_eq!(facts(&mut tx, &bills, shown).await, decided);
    assert_eq!(states(&mut tx, &[theirs]).await, ["open"]);
    assert_eq!(
        told(&mut tx, &bills[..1]).await,
        [["detected", ""], ["no_action", "Called the vendor."]]
    );
    assert_eq!(
        told(&mut tx, &bills[1..2]).await,
        [["detected", ""], ["no_action", &along]]
    );
    // it cannot be taken back, from none of them
    for entry in &bills[..2] {
        let id = finding_of(&mut tx, *entry, "valid").await;
        let refused = reopen(&mut tx, id).await.unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::UserError);
        assert!(
            refused.message().contains("A later change raises a new"),
            "{refused}"
        );
    }
    tx.commit().await.unwrap();
    let mut tx = begin(&orm, ME).await;
    assert_eq!(s.check(&mut tx).await, 0);
    bills.push(bill(&mut tx, &s, vendor, "104", None).await);
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(facts(&mut tx, &bills, shown).await, decided);
    let known = finding_of(&mut tx, theirs, "open").await;
    answer(&mut tx, known, method, "Known.").await.unwrap();

    // what was verified are the number, the holder and the owner together
    for (field, value) in [
        ("holder_name", text("Contoh Holding")),
        ("partner_id", Cell::Id(contact)),
    ] {
        set(&mut tx, account, field, value).await;
        assert_eq!(s.check(&mut tx).await, 5, "{field}");
        let mut open = Vec::new();
        for entry in &bills {
            open.push(finding_of(&mut tx, *entry, "open").await);
        }
        let first = exceptions(&tx, &open[..1]);
        let numbers = "bank_number bank_previous score";
        assert_eq!(
            facts(&mut tx, &bills[..1], numbers).await.last().unwrap(),
            &["222", "222", "90"]
        );
        let Cell::Str(reason) = first.cell(&mut tx, "reason").await.unwrap() else {
            panic!("a finding says why");
        };
        assert_eq!(&*reason, "Other holder or owner, account ending in 222");
        // from the list, for some of them
        tx.commit().await.unwrap();
        let mut list = begin(&people, accountant).await;
        let said = bulk(&mut list, "action_no_action_needed", &open[..2])
            .await
            .unwrap();
        assert!(said.starts_with("2 exceptions marked"), "{said}");
        tx = next(&orm, &mut list, ME).await;
        for entry in &bills {
            let last = facts(&mut tx, &[*entry], "state").await.pop().unwrap();
            assert_eq!(last, ["valid"], "{field}");
        }
        let known = finding_of(&mut tx, theirs, "open").await;
        answer(&mut tx, known, method, "Known.").await.unwrap();
        assert_eq!(s.check(&mut tx).await, 0, "{field}");
    }
    tx.rollback().await.unwrap();
}

#[test]
fn a_decision_on_an_old_change_does_not_verify_the_new_one() {
    big_stack(stale_body);
}

async fn stale_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let account = bank(&mut tx, vendor, "111").await;
    let first = bill(&mut tx, &s, vendor, "100", None).await;
    let second = bill(&mut tx, &s, vendor, "200", None).await;
    assert_eq!(s.check(&mut tx).await, 0);
    set(&mut tx, account, "account_number", text("222")).await;
    assert_eq!(s.check(&mut tx).await, 2);
    // changed once more before anybody looked; what is known is still the first number
    set(&mut tx, account, "account_number", text("333")).await;
    assert_eq!(s.check(&mut tx).await, 2);
    let numbers = "state bank_number bank_previous";
    let changed = [["closed", "222", "111"], ["open", "333", "111"]];
    assert_eq!(facts(&mut tx, &[first], numbers).await, changed);

    let old = finding_of(&mut tx, first, "closed").await;
    reopen(&mut tx, old).await.unwrap();
    answer(&mut tx, old, "action_no_action", "It was right.")
        .await
        .unwrap();
    assert_eq!(states(&mut tx, &[first]).await, ["valid", "open"]);
    assert_eq!(states(&mut tx, &[second]).await, ["closed", "open"]);
    assert_eq!(s.check(&mut tx).await, 0);
    let now = finding_of(&mut tx, second, "open").await;
    answer(&mut tx, now, "action_no_action", "Called the vendor.")
        .await
        .unwrap();
    assert_eq!(states(&mut tx, &[first]).await, ["valid", "valid"]);
    set(&mut tx, account, "account_number", text("111")).await;
    assert_eq!(s.check(&mut tx).await, 2);
    assert_eq!(
        facts(&mut tx, &[second], numbers).await[2],
        ["open", "111", "333"]
    );
    tx.rollback().await.unwrap();
}

#[test]
fn a_bill_is_told_until_it_is_taken_back_whatever_account_it_names() {
    big_stack(corrected_body);
}

async fn corrected_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    s.allow_reset(&mut tx).await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let account = bank(&mut tx, vendor, "111").await;
    let safe = bank(&mut tx, vendor, "999").await;
    let moved = bill(&mut tx, &s, vendor, "100", Some(account)).await;
    let credited = bill(&mut tx, &s, vendor, "200", Some(account)).await;
    let blocked = bill(&mut tx, &s, vendor, "300", Some(account)).await;
    let apart = bill(&mut tx, &s, vendor, "400", Some(account)).await;
    s.entries(&tx, &[blocked])
        .call::<_, ()>(&mut tx, "action_block_payment", ())
        .await
        .unwrap();
    assert_eq!(s.check(&mut tx).await, 0);
    set(&mut tx, account, "account_number", text("222")).await;
    assert_eq!(s.check(&mut tx).await, 4);
    // between two checks: one bill names the other account now, two are credited in full
    let entry = s.entries(&tx, &[moved]);
    entry
        .call::<_, ()>(&mut tx, "button_draft", ())
        .await
        .unwrap();
    entry
        .write(
            &mut tx,
            RawVals::new().set_cell("partner_bank_id", Cell::Id(safe)),
        )
        .await
        .unwrap();
    entry
        .call::<_, ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    let today = day(&mut tx, s.company, 0).await;
    let credit = reverse(&mut tx, &s, credited, "cancel", today).await;
    let loose = reverse(&mut tx, &s, apart, "cancel", today).await;
    // a bill whose credit note is not matched with it can be paid again
    unmatch(&mut tx, &loose).await;
    let bills = [moved, credited, blocked, apart];
    // the vendor of the first one still has the changed account, which a payment can choose
    for _ in 0..2 {
        assert_eq!(s.check(&mut tx).await, 0);
        assert_eq!(
            facts(&mut tx, &bills, "state score bank_named").await,
            [
                ["open", "70", "false"],
                ["closed", "90", "true"],
                ["open", "90", "true"],
                ["open", "90", "true"]
            ]
        );
    }
    // also when the check closed its exception while the two were matched
    unmatch(&mut tx, &credit).await;
    for found in [1, 0] {
        assert_eq!(s.check(&mut tx).await, found);
        assert_eq!(
            facts(&mut tx, &[credited], "state impact").await,
            [["closed", "200.00"], ["open", "200.00"]]
        );
    }
    tx.rollback().await.unwrap();
}

#[test]
fn the_settings_of_the_company_hold_for_bank_accounts_too() {
    big_stack(settings_body);
}

async fn settings_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let account = bank(&mut tx, vendor, "111").await;
    let entry = bill(&mut tx, &s, vendor, "100", None).await;
    assert_eq!(s.check(&mut tx).await, 0);
    set(&mut tx, account, "account_number", text("222")).await;
    // the last check was three hours ago, and the change came an hour later
    tx.flush().await.unwrap();
    for aged in [
        "UPDATE account_exception_scan SET bank_mark = bank_mark - interval '3 hours'",
        "UPDATE res_partner_bank SET write_date = write_date - interval '2 hours'",
    ] {
        tx.execute(aged, &[]).await.unwrap();
    }
    let on = |on: bool| RawVals::new().set_cell("check_bank", Cell::Bool(on));
    let least = |least: &str| RawVals::new().set_cell("min_impact", Cell::Decimal(num(least)));
    let settings = [
        (on(false), 0),
        // what changed while it was off is told when it is on again
        (
            on(true).set_cell("min_impact", Cell::Decimal(num("100.01"))),
            0,
        ),
        (
            least("100").set_commands("excluded_journal_ids", [Command::set([rec(s.bills)])]),
            0,
        ),
        (
            RawVals::new().set_commands("excluded_journal_ids", [Command::clear()]),
            1,
        ),
    ];
    for (n, (vals, found)) in settings.into_iter().enumerate() {
        s.settings.write(&mut tx, vals).await.unwrap();
        assert_eq!(s.check(&mut tx).await, found, "{n}");
    }
    // a rule that is off looks for nothing, so it closes nothing
    set(&mut tx, account, "account_number", text("111")).await;
    for (check, state) in [(false, "open"), (true, "closed")] {
        change(&mut tx, &s.settings, "check_bank", Cell::Bool(check))
            .await
            .unwrap();
        assert_eq!(s.check(&mut tx).await, 0);
        assert_eq!(states(&mut tx, &[entry]).await, [state]);
    }
    tx.rollback().await.unwrap();
}

#[test]
fn a_change_that_was_decided_is_told_again_when_it_comes_back() {
    big_stack(returned_body);
}

async fn returned_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let account = bank(&mut tx, vendor, "111").await;
    let entry = bill(&mut tx, &s, vendor, "100", None).await;
    assert_eq!(s.check(&mut tx).await, 0);

    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, account, "account_number", text("222")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    // the known number again: no change waits, so its exception can be opened and decided
    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, account, "account_number", text("111")).await;
    assert_eq!(s.check(&mut tx).await, 0);
    let wrong = finding_of(&mut tx, entry, "closed").await;
    reopen(&mut tx, wrong).await.unwrap();
    correct(&mut tx, wrong).await.unwrap();
    // and the same wrong one while the bill still waits to be paid
    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, account, "account_number", text("222")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    // it stays one exception while the change waits, whatever else is written on the account
    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, account, "bank_name", text("Bank Contoh")).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(
        facts(&mut tx, &[entry], "state bank_number bank_previous").await,
        [["corrected", "222", "111"], ["open", "222", "111"]]
    );
    tx.rollback().await.unwrap();
}

#[test]
fn who_changed_a_bank_account_cannot_confirm_it() {
    big_stack(own_change_body);
}

async fn own_change_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let clerk = person(&mut tx, s.company, "group_account_user", "clerk").await;
    let accountant = person(&mut tx, s.company, "group_account_user", "accountant").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let other = named(&mut tx, "res.partner", "Contoh Impor").await;
    let (own, foreign) = (
        bank(&mut tx, vendor, "111").await,
        bank(&mut tx, other, "333").await,
    );
    let bills = [
        bill(&mut tx, &s, vendor, "100", None).await,
        bill(&mut tx, &s, vendor, "200", None).await,
        bill(&mut tx, &s, other, "300", None).await,
    ];
    assert_eq!(s.check(&mut tx).await, 0);
    tx.commit().await.unwrap();
    let people = policy_orm(&db, &orm).await;
    for (who, account, number) in [(clerk, own, "222"), (accountant, foreign, "444")] {
        let mut tx = begin(&people, who).await;
        set(&mut tx, account, "account_number", text(number)).await;
        tx.commit().await.unwrap();
    }
    let mut tx = begin(&orm, ME).await;
    assert_eq!(s.check(&mut tx).await, 3);
    let mut ids = Vec::new();
    for entry in bills {
        ids.push(finding_of(&mut tx, entry, "open").await);
    }
    tx.commit().await.unwrap();

    let mut tx = begin(&people, clerk).await;
    let alone = "You changed this bank account or its contact yourself. Another accountant must \
                 confirm it with the vendor.";
    let chosen = "action_no_action_needed";
    for refused in [
        answer(&mut tx, ids[0], "action_no_action", "I called them.")
            .await
            .unwrap_err(),
        bulk(&mut tx, chosen, &ids[..2]).await.unwrap_err(),
    ] {
        assert_eq!(refused.kind(), ErrorKind::Access);
        assert_eq!(refused.message(), alone);
    }
    // the change of somebody else is decided, the own ones are left out
    assert_eq!(
        bulk(&mut tx, chosen, &ids).await.unwrap(),
        "1 exception marked as no action needed. The same patterns will not be flagged again. \
         Reopen an exception to undo this, unless it verified a bank account. 2 left out: you \
         changed the bank account or its contact yourself, so another accountant must confirm it \
         with the vendor."
    );
    assert_eq!(states(&mut tx, &bills).await, ["open", "open", "valid"]);
    // a note verifies nothing
    answer(&mut tx, ids[0], "action_add_note", "Asked a colleague.")
        .await
        .unwrap();
    let mut tx = next(&people, &mut tx, accountant).await;
    answer(&mut tx, ids[0], "action_no_action", "Called the vendor.")
        .await
        .unwrap();
    assert_eq!(states(&mut tx, &bills).await, ["valid", "valid", "valid"]);
    tx.rollback().await.unwrap();
}

#[test]
fn nobody_marks_a_change_as_corrected_while_it_waits() {
    big_stack(uncorrected_body);
}

async fn uncorrected_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let clerk = person(&mut tx, s.company, "group_account_user", "clerk").await;
    let accountant = person(&mut tx, s.company, "group_account_user", "accountant").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let account = bank(&mut tx, vendor, "111").await;
    let bills = [
        bill(&mut tx, &s, vendor, "100", None).await,
        bill(&mut tx, &s, vendor, "200", None).await,
    ];
    assert_eq!(s.check(&mut tx).await, 0);
    tx.commit().await.unwrap();
    let people = policy_orm(&db, &orm).await;
    let mut tx = begin(&people, clerk).await;
    set(&mut tx, account, "account_number", text("222")).await;
    let mut tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 2);
    let mut ids = Vec::new();
    for entry in bills {
        ids.push(finding_of(&mut tx, entry, "open").await);
    }

    let waits = "This bank account still has values that nobody verified. Put the verified values \
                 back and the exception closes by itself, or let another accountant confirm the \
                 new ones with No action needed.";
    let refused = correct(&mut tx, ids[0]).await.unwrap_err();
    assert_eq!(refused.message(), waits, "an administrator");
    for (who, signature) in [(clerk, "'a:1'"), (accountant, "'a:2'")] {
        let mut admin = next(&orm, &mut tx, ME).await;
        let other = finding(&mut admin, s.company, bills[0], &[("signature", signature)]).await;
        tx = next(&people, &mut admin, who).await;
        for refused in [
            correct(&mut tx, ids[0]).await.unwrap_err(),
            bulk(&mut tx, "action_mark_corrected", &ids)
                .await
                .unwrap_err(),
        ] {
            assert_eq!(refused.kind(), ErrorKind::UserError);
            assert_eq!(refused.message(), waits);
        }
        // another exception is decided, those of the change are left out
        assert_eq!(
            bulk(&mut tx, "action_mark_corrected", &[ids[0], other, ids[1]])
                .await
                .unwrap(),
            "1 exception marked as corrected. 2 left out: the bank account still has values that \
             nobody verified. Put the verified values back, or let another accountant confirm the \
             new ones with No action needed."
        );
        for id in &ids {
            let state = exceptions(&tx, &[*id]).cell(&mut tx, "state").await;
            assert_eq!(state.unwrap(), text("open"));
        }
    }
    tx.rollback().await.unwrap();
}

/// An accountant who may also edit contacts, which only an administrator may in this installation.
async fn editor(tx: &mut Transaction, s: &Shop, name: &str) -> i64 {
    let id = person(tx, s.company, "group_account_user", name).await;
    let system = xml_id(tx, "base", "group_system").await;
    tx.env()
        .records("res.users")
        .unwrap()
        .browse([id])
        .unwrap()
        .write(
            tx,
            RawVals::new().set_commands("group_ids", [Command::link(rec(system))]),
        )
        .await
        .unwrap();
    id
}

/// Sees that `who` cannot confirm the change of the finding, alone or among others.
async fn refused(people: &Orm, tx: &mut Transaction, who: i64, finding: i64) -> Transaction {
    let mut tx = next(people, tx, who).await;
    for refused in [
        answer(&mut tx, finding, "action_no_action", "It is right.")
            .await
            .unwrap_err(),
        bulk(&mut tx, "action_no_action_needed", &[finding])
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.kind(), ErrorKind::Access);
        assert!(refused.message().contains("yourself"), "{refused}");
    }
    tx
}

#[test]
fn an_account_whose_contact_is_filed_under_a_vendor_has_to_be_confirmed() {
    big_stack(moved_body);
}

async fn moved_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let clerk = editor(&mut tx, &s, "clerk").await;
    let accountant = editor(&mut tx, &s, "accountant").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    bank(&mut tx, vendor, "111").await;
    let entry = bill(&mut tx, &s, vendor, "100", None).await;
    // a contact of nobody, and one that is moved together with the firm it is filed under
    let single = named(&mut tx, "res.partner", "Contoh Kontak").await;
    let firm = named(&mut tx, "res.partner", "Contoh Firma").await;
    let below = contact(&mut tx, firm).await;
    let accounts = [
        bank(&mut tx, single, "777").await,
        bank(&mut tx, below, "888").await,
    ];
    assert_eq!(s.check(&mut tx).await, 0);
    tx.commit().await.unwrap();

    let people = policy_orm(&db, &orm).await;
    let mut tx = begin(&people, clerk).await;
    for contact in [single, firm] {
        edit(&mut tx, contact, "parent_id", Cell::Id(vendor)).await;
    }
    tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 2);
    let evidence = "partner_bank_id state score bank_named bank_number bank_previous changed_by";
    let mut shown = facts(&mut tx, &[entry], evidence).await;
    shown.sort();
    let who = clerk.to_string();
    let [first, second] = accounts.map(|account| account.to_string());
    assert_eq!(
        shown,
        [
            [&*first, "open", "70", "false", "777", "777", &*who],
            [&*second, "open", "70", "false", "888", "888", &*who],
        ]
    );
    assert_eq!(s.check(&mut tx).await, 0);
    let ids: Vec<i64> = tx
        .query(
            "SELECT id::int8 FROM account_exception WHERE move_id = $1 ORDER BY partner_bank_id",
            &[&entry],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let Cell::Str(summary) = exceptions(&tx, &ids[..1])
        .cell(&mut tx, "summary")
        .await
        .unwrap()
    else {
        panic!("a finding has a summary");
    };
    assert!(
        summary.contains("has another holder or owner since a change on"),
        "{summary}"
    );
    for id in &ids {
        tx = refused(&people, &mut tx, clerk, *id).await;
    }
    // `states` lists them in the order they were made, which the check does not promise
    let decided = |other| {
        if ids[0] < ids[1] {
            ["valid", other]
        } else {
            [other, "valid"]
        }
    };
    tx = next(&people, &mut tx, accountant).await;
    answer(&mut tx, ids[0], "action_no_action", "Called them.")
        .await
        .unwrap();
    assert_eq!(states(&mut tx, &[entry]).await, decided("open"));

    // the firm is on its own again, as it was verified
    tx = next(&people, &mut tx, clerk).await;
    edit(&mut tx, firm, "parent_id", Cell::Null).await;
    tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 0);
    assert_eq!(states(&mut tx, &[entry]).await, decided("closed"));
    tx.rollback().await.unwrap();
}

#[test]
fn nobody_who_wrote_the_account_while_its_change_waits_confirms_it() {
    big_stack(writers_body);
}

async fn writers_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let clerk = editor(&mut tx, &s, "clerk").await;
    let colleague = editor(&mut tx, &s, "colleague").await;
    let accountant = editor(&mut tx, &s, "accountant").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let account = bank(&mut tx, vendor, "111").await;
    let entry = bill(&mut tx, &s, vendor, "100", None).await;
    assert_eq!(s.check(&mut tx).await, 0);
    tx.commit().await.unwrap();
    let people = policy_orm(&db, &orm).await;
    let last = "state bank_number changed_by";

    // one changes the number, another one corrects the holder before anybody looked
    let mut tx = begin(&people, clerk).await;
    set(&mut tx, account, "account_number", text("222")).await;
    tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 1);
    tx = next(&people, &mut tx, colleague).await;
    set(&mut tx, account, "holder_name", text("Contoh Holding")).await;
    tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(
        facts(&mut tx, &[entry], last).await,
        [
            ["closed", "222", &clerk.to_string()],
            ["open", "222", &colleague.to_string()]
        ]
    );
    let id = finding_of(&mut tx, entry, "open").await;
    for who in [clerk, colleague] {
        tx = refused(&people, &mut tx, who, id).await;
    }
    tx = next(&people, &mut tx, accountant).await;
    answer(&mut tx, id, "action_no_action", "Called the vendor.")
        .await
        .unwrap();

    // The next change is one of its own, whoever wrote the account before it was confirmed. Who
    // only edits the contact has not changed the account.
    tx = next(&people, &mut tx, accountant).await;
    set(&mut tx, account, "account_number", text("333")).await;
    tx = next(&people, &mut tx, colleague).await;
    edit(&mut tx, vendor, "phone", text("021 555")).await;
    tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 1);
    let id = finding_of(&mut tx, entry, "open").await;
    assert_eq!(
        facts(&mut tx, &[entry], last).await[2],
        ["open", "333", &accountant.to_string()]
    );
    // a write of the account that changes nothing the check compares
    tx = next(&people, &mut tx, clerk).await;
    set(&mut tx, account, "bank_name", text("Bank Contoh")).await;
    tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 0);
    let kept: Vec<i64> = tx
        .query(
            "SELECT res_users_id::int8 FROM account_exception_bank_res_users_rel ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(kept, [clerk, accountant]);
    for who in [accountant, clerk] {
        tx = refused(&people, &mut tx, who, id).await;
    }

    // the verified values come back, and then somebody makes another change
    tx = next(&people, &mut tx, accountant).await;
    set(&mut tx, account, "account_number", text("222")).await;
    tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 0);
    tx = next(&people, &mut tx, clerk).await;
    set(&mut tx, account, "account_number", text("444")).await;
    tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 1);
    let id = finding_of(&mut tx, entry, "open").await;
    tx = refused(&people, &mut tx, clerk, id).await;
    tx = next(&people, &mut tx, accountant).await;
    answer(&mut tx, id, "action_no_action", "Called the vendor.")
        .await
        .unwrap();

    // another firm's account is given to the vendor, which somebody else edits before the check runs
    tx = next(&orm, &mut tx, ME).await;
    let other = named(&mut tx, "res.partner", "Contoh Impor").await;
    let given = bank(&mut tx, other, "555").await;
    assert_eq!(s.check(&mut tx).await, 0);
    tx = next(&people, &mut tx, clerk).await;
    set(&mut tx, given, "partner_id", Cell::Id(vendor)).await;
    tx = next(&people, &mut tx, colleague).await;
    edit(&mut tx, vendor, "phone", text("021 556")).await;
    tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 1);
    let id = finding_of(&mut tx, entry, "open").await;
    assert_eq!(
        facts(&mut tx, &[entry], last).await.last().unwrap(),
        &["open", "555", &clerk.to_string()]
    );
    tx = refused(&people, &mut tx, clerk, id).await;
    tx = next(&people, &mut tx, colleague).await;
    answer(&mut tx, id, "action_no_action", "Called the vendor.")
        .await
        .unwrap();
    tx.rollback().await.unwrap();
}

#[test]
fn an_account_that_changed_before_the_check_saw_it_is_not_taken_as_known() {
    big_stack(unseen_body);
}

async fn unseen_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    // both look back to a day of their own, in the time of the company
    let s = shop(&mut tx, "Contoh Retail").await;
    let longer = shop(&mut tx, "Contoh Grosir").await;
    let from = Cell::Date(day(&mut tx, longer.company, 21).await);
    change(&mut tx, &longer.settings, "scan_from", from)
        .await
        .unwrap();
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let account = bank(&mut tx, vendor, "111").await;
    let short = bill(&mut tx, &s, vendor, "100", None).await;
    let long = bill(&mut tx, &longer, vendor, "100", None).await;
    // entered with the account, which was written once more 18 days ago
    for entry in [short, long] {
        age(&mut tx, "account_move", entry, 25, 25).await;
    }
    age(&mut tx, "res_partner_bank", account, 30, 18).await;
    // an account that was written after its creation, but before the vendor sent a bill
    let early = named(&mut tx, "res.partner", "Contoh Impor").await;
    let untouched = bank(&mut tx, early, "222").await;
    age(&mut tx, "res_partner_bank", untouched, 10, 9).await;
    let first = bill(&mut tx, &s, early, "110", None).await;
    age(&mut tx, "account_move", first, 8, 8).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(states(&mut tx, &[short, first]).await, [""; 0]);
    let evidence = "kind confidence score bank_number bank_previous";
    assert_eq!(
        facts(&mut tx, &[long], evidence).await,
        [["bank", "medium", "70", "111", ""]]
    );
    let id = finding_of(&mut tx, long, "open").await;
    let Cell::Str(summary) = exceptions(&tx, &[id])
        .cell(&mut tx, "summary")
        .await
        .unwrap()
    else {
        panic!("a finding has a summary");
    };
    assert!(
        summary.contains("was added or changed on")
            && summary.contains("no earlier number is known"),
        "{summary}"
    );

    // a new vendor between two checks: account, bill, and then another number
    let mut tx = next(&orm, &mut tx, ME).await;
    let fresh = named(&mut tx, "res.partner", "Contoh Jasa").await;
    let account = bank(&mut tx, fresh, "333").await;
    let entry = bill(&mut tx, &s, fresh, "120", None).await;
    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, account, "account_number", text("444")).await;
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(
        facts(&mut tx, &[entry], evidence).await,
        [["bank", "medium", "70", "444", ""]]
    );
    tx.rollback().await.unwrap();
}

/// The company's own contact.
async fn own_contact(tx: &mut Transaction, company: i64) -> i64 {
    tx.query(
        "SELECT partner_id::int8 FROM res_company WHERE id = $1",
        &[&company],
    )
    .await
    .unwrap()[0]
        .get(0)
}

#[test]
fn the_account_of_a_contact_filed_under_the_company_is_watched_like_a_vendors() {
    big_stack(employee_body);
}

async fn employee_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let clerk = person(&mut tx, s.company, "group_account_user", "clerk").await;
    let accountant = person(&mut tx, s.company, "group_account_user", "accountant").await;
    let own = own_contact(&mut tx, s.company).await;
    let employee = contact(&mut tx, own).await;
    let account = bank(&mut tx, employee, "111").await;
    let entry = bill(&mut tx, &s, employee, "100", Some(account)).await;
    assert_eq!(s.check(&mut tx).await, 0);
    tx.commit().await.unwrap();

    let people = policy_orm(&db, &orm).await;
    let mut tx = begin(&people, clerk).await;
    set(&mut tx, account, "account_number", text("222")).await;
    let mut tx = next(&orm, &mut tx, ME).await;
    assert_eq!(s.check(&mut tx).await, 1);
    let evidence = "kind state score bank_number bank_previous changed_by";
    assert_eq!(
        facts(&mut tx, &[entry], evidence).await,
        [["bank", "open", "90", "222", "111", &clerk.to_string()]]
    );
    let id = finding_of(&mut tx, entry, "open").await;

    let mut tx = next(&people, &mut tx, clerk).await;
    let refused = answer(&mut tx, id, "action_no_action", "It is mine.")
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Access);
    assert_eq!(states(&mut tx, &[entry]).await, ["open"]);
    let mut tx = next(&people, &mut tx, accountant).await;
    answer(&mut tx, id, "action_no_action", "Asked her.")
        .await
        .unwrap();
    assert_eq!(states(&mut tx, &[entry]).await, ["valid"]);
    tx.rollback().await.unwrap();
}

#[test]
fn a_change_of_the_account_customers_pay_to_is_told_once_a_bill_pays_to_it() {
    big_stack(receiving_body);
}

async fn receiving_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let own = own_contact(&mut tx, s.company).await;
    let customer = named(&mut tx, "res.partner", "Contoh Pelanggan").await;
    let receiving = bank(&mut tx, own, "111").await;
    let mut sales = Vec::new();
    for amount in ["500", "600"] {
        let line = vec![sold(None, s.income, "1", amount)];
        sales.push(one(&mut tx, &s, "out_invoice", Some(customer), line).await);
    }
    let paid_to: Vec<Option<i64>> = tx
        .query(
            "SELECT partner_bank_id::int8 FROM account_move WHERE id = ANY($1::int8[])",
            &[&sales],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(paid_to, [Some(receiving); 2]);
    assert_eq!(s.check(&mut tx).await, 0);

    // it waits without an exception: customers pay to it, and nobody pays from the books
    let mut tx = next(&orm, &mut tx, ME).await;
    set(&mut tx, receiving, "account_number", text("222")).await;
    for _ in 0..2 {
        assert_eq!(s.check(&mut tx).await, 0);
        assert!(facts(&mut tx, &sales, "id").await.is_empty());
    }

    // and is not forgotten: a vendor document that pays to it later tells it
    let line = vec![sold(None, s.expense, "1", "100")];
    let mut receipt = s.document(&mut tx, "in_receipt", Some(own), 1, line).await;
    receipt.insert("partner_bank_id".into(), Cell::Id(receiving));
    let receipt = s.post(&mut tx, vec![receipt]).await[0];
    assert_eq!(s.check(&mut tx).await, 1);
    assert_eq!(
        facts(&mut tx, &[receipt], "kind score bank_number bank_previous").await,
        [["bank", "90", "222", "111"]]
    );
    assert!(facts(&mut tx, &sales, "id").await.is_empty());
    tx.rollback().await.unwrap();
}

#[test]
fn the_bills_that_pay_to_an_account_are_found_without_reading_customer_invoices() {
    big_stack(index_body);
}

async fn index_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, ME).await;
    let rows = tx
        .query(
            "SELECT indexdef FROM pg_indexes WHERE tablename = 'account_move' \
               AND indexname = 'account_move_exception_bill_bank'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let index: String = rows[0].get(0);
    let (keys, predicate) = index.split_once(" WHERE ").unwrap();
    assert!(keys.ends_with("USING btree (partner_bank_id)"), "{index}");
    // The planner takes it only for a condition that implies its own, so it has to hold what the
    // check asks for; every other type would have the check read documents it throws away.
    let types = |sql: &str| -> Vec<String> {
        let quoted = sql.split('\'').skip(1).step_by(2);
        quoted.map(str::to_owned).collect()
    };
    assert!(predicate.contains("move_type"), "{index}");
    assert_eq!(types(predicate), types(erp_addon_account_exceptions::BILLS));
    // the changes that wait, among all the accounts that are watched
    let waiting: Vec<String> = tx
        .query(
            "SELECT indexdef FROM pg_indexes WHERE tablename = 'account_exception_bank' \
               AND indexname = 'account_exception_bank_waiting'",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert!(
        waiting.len() == 1
            && waiting[0].ends_with("(company_id, bank_id) WHERE (changed_on IS NOT NULL)"),
        "{waiting:?}"
    );
    tx.rollback().await.unwrap();
}
