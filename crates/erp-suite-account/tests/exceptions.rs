// SPDX-License-Identifier: MIT OR Apache-2.0
//! Accounting Exceptions on a full install: the settings of a company, who may see and do what,
//! and which posted entries the hourly check reads, in which order and how often.
#![recursion_limit = "256"]
#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

#[allow(dead_code, reason = "shared fixture of the exception suites")]
mod exception_fixture;
#[allow(dead_code, reason = "shared installation fixture")]
mod installed;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};
use erp_sdk::{Command, ErrorKind, SUPERUSER_ID};
use exception_fixture::{
    Books, CONFIG, Columns, KIND, begin, books, change, check_now, configure, day, finding,
    install, leg, named, sold, step,
};
use installed::{big_stack, policy_orm, text, user, xml_id};

/// An entry posted `minutes` ago with an accounting date `days` ago.
async fn posted(tx: &mut Transaction, b: &Books, days: i32, minutes: i32) -> i64 {
    let date = day(tx, b.company, days).await;
    let leg = |account: i64, amount: i64| {
        Command::create(
            RawVals::new()
                .set_cell("name", text("Office rent"))
                .set_cell("account_id", Cell::Id(account))
                .set_cell("balance", Cell::Decimal(Decimal::from(amount))),
        )
    };
    let entry = tx
        .env()
        .with_company(b.company)
        .unwrap()
        .records("account.move")
        .unwrap()
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("move_type", text("entry"))
                    .set_cell("company_id", Cell::Id(b.company))
                    .set_cell("journal_id", Cell::Id(b.journal))
                    .set_cell("date", Cell::Date(date))
                    .set_commands("line_ids", [leg(b.debit, 100), leg(b.credit, -100)]),
            ],
        )
        .await
        .unwrap();
    entry.call::<_, ()>(tx, "action_post", ()).await.unwrap();
    let id = entry.int().unwrap();
    for (table, column) in [("account_move", "id"), ("account_move_line", "move_id")] {
        // posting stamps the header and its items with the start of its transaction
        tx.execute(
            &format!(
                "UPDATE {table} SET write_date = \
                   date_trunc('minute', now() AT TIME ZONE 'UTC') - make_interval(mins => $2) \
                 WHERE {column} = $1"
            ),
            &[&id, &minutes],
        )
        .await
        .unwrap();
    }
    tx.invalidate_model("account.move", None).await.unwrap();
    tx.invalidate_model("account.move.line", None)
        .await
        .unwrap();
    id
}

/// `(last entry read, checked at least once, last error)` of the company.
async fn position(tx: &mut Transaction, company: i64) -> (Option<i64>, bool, Option<String>) {
    let rows = tx
        .query(
            "SELECT after_id, last_scan IS NOT NULL, last_error \
             FROM account_exception_scan WHERE company_id = $1",
            &[&company],
        )
        .await
        .unwrap();
    rows.first().map_or((None, false, None), |row| {
        (row.get(0), row.get(1), row.get(2))
    })
}

#[test]
fn installing_schedules_the_check_as_an_internal_user_without_accounting_rights() {
    big_stack(install_body);
}

async fn install_body() {
    let (db, orm) = install().await;
    let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
    let jobs = tx
        .query("SELECT 1 FROM erp_job WHERE kind = $1", &[&KIND])
        .await
        .unwrap();
    assert_eq!(jobs.len(), 1);
    let batch: Option<String> = tx
        .query(
            "SELECT value FROM ir_config_parameter WHERE key = 'account_exceptions.scan_batch'",
            &[],
        )
        .await
        .unwrap()[0]
        .get(0);
    assert_eq!(batch.as_deref(), Some("300"));
    // nothing is checked until somebody sets a company up
    assert!(
        tx.query("SELECT 1 FROM account_exception_config", &[])
            .await
            .unwrap()
            .is_empty()
    );
    let worker = xml_id(&mut tx, "account_exceptions", "user_checker").await;
    tx.commit().await.unwrap();

    let orm = policy_orm(&db, &orm).await;
    let mut job = begin(&orm, worker).await;
    let env = job.env();
    assert!(job.has_group(&env, "base.group_user").await.unwrap());
    assert!(
        !job.has_group(&env, "account.group_account_readonly")
            .await
            .unwrap()
    );
    let outcome = step(&mut job, None).await;
    assert!(outcome.finished);
    assert_eq!(outcome.processed, 0);
    job.rollback().await.unwrap();
}

#[test]
fn the_settings_of_a_company_start_quiet_and_refuse_dates_that_cannot_be_checked() {
    big_stack(settings_body);
}

async fn settings_body() {
    let (_db, orm) = install().await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let b = books(&mut tx, "Contoh Retail").await;
    let config = configure(&mut tx, b.company, RawVals::new()).await.unwrap();
    assert_eq!(
        config.cell(&mut tx, "company_id").await.unwrap(),
        Cell::Id(b.company)
    );
    let start = day(&mut tx, b.company, 14).await;
    assert_eq!(
        config.cell(&mut tx, "scan_from").await.unwrap(),
        Cell::Date(start)
    );
    assert_eq!(
        config.cell(&mut tx, "sensitivity").await.unwrap(),
        text("fewer")
    );
    for check in [
        "enabled",
        "check_amount",
        "check_account",
        "check_duplicate",
        "check_bank",
    ] {
        assert_eq!(
            config.cell(&mut tx, check).await.unwrap(),
            Cell::Bool(true),
            "{check}"
        );
    }
    let second = configure(&mut tx, b.company, RawVals::new())
        .await
        .unwrap_err();
    assert!(second.message().contains("already set up"), "{second}");
    let negative = change(
        &mut tx,
        &config,
        "min_impact",
        Cell::Decimal(Decimal::NEGATIVE_ONE),
    )
    .await
    .unwrap_err();
    assert!(negative.message().contains("negative"), "{negative}");

    let limit = day(&mut tx, b.company, 92).await;
    let beyond = day(&mut tx, b.company, 93).await;
    change(&mut tx, &config, "scan_from", Cell::Date(limit))
        .await
        .unwrap();
    let refused = change(&mut tx, &config, "scan_from", Cell::Date(beyond))
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Validation);
    assert!(refused.message().contains(&limit.to_string()), "{refused}");

    // the permanent lock of a parent binds its branch, and moves the proposed date
    let lock = day(&mut tx, b.company, 5).await;
    let branch = tx
        .env()
        .records("res.company")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("name", text("Contoh Retail Bandung"))
                    .set_cell("parent_id", Cell::Id(b.company)),
            ],
        )
        .await
        .unwrap()
        .int()
        .unwrap();
    tx.execute(
        "UPDATE res_company SET hard_lock_date = $2 WHERE id = $1",
        &[&b.company, &lock],
    )
    .await
    .unwrap();
    tx.invalidate_model("res.company", None).await.unwrap();
    let config = configure(&mut tx, branch, RawVals::new()).await.unwrap();
    assert_eq!(
        config.cell(&mut tx, "scan_from").await.unwrap(),
        Cell::Date(lock)
    );
    let before = day(&mut tx, b.company, 6).await;
    let refused = change(&mut tx, &config, "scan_from", Cell::Date(before))
        .await
        .unwrap_err();
    assert!(
        refused.message().contains("locked permanently"),
        "{refused}"
    );
    tx.rollback().await.unwrap();
}

#[test]
fn each_settled_entry_of_the_window_is_read_once_in_posting_order() {
    big_stack(cursor_body);
}

async fn cursor_body() {
    let (db, orm) = install().await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let worker = xml_id(&mut tx, "account_exceptions", "user_checker").await;
    let b = books(&mut tx, "Contoh Retail").await;
    // two entries of one posting run
    let first = posted(&mut tx, &b, 3, 60).await;
    let second = posted(&mut tx, &b, 3, 60).await;
    let edited = posted(&mut tx, &b, 3, 40).await;
    let last = posted(&mut tx, &b, 0, 30).await;
    // dated before the start of the checks, and before the longest window
    posted(&mut tx, &b, 20, 50).await;
    posted(&mut tx, &b, 100, 45).await;
    let settling = posted(&mut tx, &b, 0, 5).await;
    // a reference is still editable after posting; it does not hide the entry from the check
    tx.env()
        .records("account.move")
        .unwrap()
        .browse([edited])
        .unwrap()
        .write(&mut tx, RawVals::new().set_cell("ref", text("INV-77")))
        .await
        .unwrap();
    let config = configure(&mut tx, b.company, RawVals::new()).await.unwrap();
    tx.execute(
        "UPDATE ir_config_parameter SET value = '1' WHERE key = 'account_exceptions.scan_batch'",
        &[],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let policy = policy_orm(&db, &orm).await;
    // a step that is interrupted leaves the position where it was
    let mut job = begin(&policy, worker).await;
    assert_eq!(step(&mut job, None).await.processed, 1);
    job.rollback().await.unwrap();
    let mut read = Vec::new();
    let mut progress = None;
    for _ in 0..4 {
        // each step commits, as in the job runner
        let mut job = begin(&policy, worker).await;
        let outcome = step(&mut job, progress).await;
        assert!(!outcome.finished);
        assert_eq!(outcome.processed, 1);
        read.push(position(&mut job, b.company).await.0.unwrap());
        progress = Some(outcome.progress);
        job.commit().await.unwrap();
    }
    assert_eq!(read, [first, second, edited, last]);
    let mut job = begin(&policy, worker).await;
    let outcome = step(&mut job, progress).await;
    assert!(outcome.finished);
    assert_eq!(outcome.processed, 0);
    assert_eq!(outcome.progress["checked"], 4);
    // the next hour has nothing to read, and the settling entry comes when its time is up
    assert_eq!(step(&mut job, None).await.processed, 0);
    job.execute(
        "UPDATE account_move_line SET write_date = write_date - interval '15 minutes' \
         WHERE move_id = $1",
        &[&settling],
    )
    .await
    .unwrap();
    job.execute(
        "UPDATE ir_config_parameter SET value = '300' WHERE key = 'account_exceptions.scan_batch'",
        &[],
    )
    .await
    .unwrap();
    job.commit().await.unwrap();
    let mut job = begin(&policy, worker).await;
    let outcome = step(&mut job, None).await;
    assert!(outcome.finished);
    assert_eq!(outcome.processed, 1);
    assert_eq!(position(&mut job, b.company).await.0, Some(settling));
    job.commit().await.unwrap();

    // a later start, another setting and turning the checks off keep the position
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let yesterday = day(&mut tx, b.company, 1).await;
    for (field, value) in [
        ("scan_from", Cell::Date(yesterday)),
        ("sensitivity", text("more")),
        ("enabled", Cell::Bool(false)),
    ] {
        change(&mut tx, &config, field, value).await.unwrap();
        assert_eq!(position(&mut tx, b.company).await.0, Some(settling));
    }
    assert_eq!(step(&mut tx, None).await.processed, 0);
    // turning them on reads the entries since the start again: the two of today
    change(&mut tx, &config, "enabled", Cell::Bool(true))
        .await
        .unwrap();
    assert_eq!(position(&mut tx, b.company).await.0, None);
    assert_eq!(step(&mut tx, None).await.processed, 2);
    // and so does an earlier start, for the older entry too
    let earlier = day(&mut tx, b.company, 30).await;
    change(&mut tx, &config, "scan_from", Cell::Date(earlier))
        .await
        .unwrap();
    assert_eq!(position(&mut tx, b.company).await.0, None);
    assert_eq!(step(&mut tx, None).await.processed, 6);
    // a start that lies long ago does not widen the window
    tx.execute(
        "UPDATE account_exception_config SET scan_from = scan_from - 300",
        &[],
    )
    .await
    .unwrap();
    tx.execute("UPDATE account_exception_scan SET mark = NULL", &[])
        .await
        .unwrap();
    assert_eq!(step(&mut tx, None).await.processed, 6);
    tx.rollback().await.unwrap();
}

#[test]
fn a_company_that_fails_keeps_the_reason_and_the_next_one_is_checked() {
    big_stack(failing_body);
}

async fn failing_body() {
    let (_db, orm) = install().await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let broken = books(&mut tx, "Contoh Retail").await;
    let sound = books(&mut tx, "Contoh Grosir").await;
    for b in [&broken, &sound] {
        posted(&mut tx, b, 1, 60).await;
    }
    let config = configure(&mut tx, broken.company, RawVals::new())
        .await
        .unwrap();
    configure(&mut tx, sound.company, RawVals::new())
        .await
        .unwrap();
    tx.execute(
        "UPDATE res_company SET tz = 'Nowhere/Land' WHERE id = $1",
        &[&broken.company],
    )
    .await
    .unwrap();
    let outcome = step(&mut tx, None).await;
    assert!(outcome.finished);
    assert_eq!(outcome.processed, 1);
    let (after, checked, error) = position(&mut tx, broken.company).await;
    assert_eq!((after, checked), (None, false));
    assert!(error.unwrap().contains("Nowhere/Land"));
    let (after, checked, error) = position(&mut tx, sound.company).await;
    assert!(after.is_some() && checked && error.is_none());
    let Cell::Str(shown) = config.cell(&mut tx, "last_error").await.unwrap() else {
        panic!("the settings show the reason");
    };
    assert!(shown.contains("Nowhere/Land"));

    tx.execute(
        "UPDATE res_company SET tz = 'Asia/Jakarta' WHERE id = $1",
        &[&broken.company],
    )
    .await
    .unwrap();
    assert_eq!(step(&mut tx, None).await.processed, 1);
    let (after, checked, error) = position(&mut tx, broken.company).await;
    assert!(after.is_some() && checked && error.is_none());
    assert_eq!(
        config.cell(&mut tx, "last_error").await.unwrap(),
        Cell::Null
    );
    assert_ne!(config.cell(&mut tx, "last_scan").await.unwrap(), Cell::Null);
    tx.rollback().await.unwrap();
}

#[test]
fn two_checks_of_one_company_do_not_run_at_the_same_time() {
    big_stack(locked_body);
}

async fn locked_body() {
    let (_db, orm) = install().await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let busy = books(&mut tx, "Contoh Retail").await;
    let free = books(&mut tx, "Contoh Grosir").await;
    let mut configs = Vec::new();
    for b in [&busy, &free] {
        posted(&mut tx, b, 1, 60).await;
        posted(&mut tx, b, 0, 5).await;
        configs.push(
            configure(&mut tx, b.company, RawVals::new())
                .await
                .unwrap()
                .int()
                .unwrap(),
        );
    }
    // the first check of the company created its row
    tx.commit().await.unwrap();
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    tx.execute(
        "INSERT INTO account_exception_scan (company_id) VALUES ($1)",
        &[&busy.company],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let mut running = begin(&orm, SUPERUSER_ID.get()).await;
    let message = check_now(&mut running, configs[0]).await.unwrap();
    assert_eq!(
        message,
        "Checked 1 entry, 0 exceptions found. About 1 entry is still waiting; the hourly check \
         continues."
    );
    // it has not committed: the job leaves the company to it, a second person is told
    let mut other = begin(&orm, SUPERUSER_ID.get()).await;
    let outcome = step(&mut other, None).await;
    assert!(outcome.finished);
    assert_eq!(outcome.processed, 1);
    assert_eq!(
        position(&mut other, busy.company).await,
        (None, false, None)
    );
    assert!(position(&mut other, free.company).await.1);
    let refused = check_now(&mut other, configs[0]).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::UserError);
    assert!(
        refused.message().contains("A check is running"),
        "{refused}"
    );
    other.rollback().await.unwrap();
    running.commit().await.unwrap();

    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    assert_eq!(
        check_now(&mut tx, configs[0]).await.unwrap(),
        "Checked 0 entries, 0 exceptions found. About 1 entry is still waiting; the hourly check \
         continues."
    );
    tx.rollback().await.unwrap();
}

#[test]
fn findings_are_read_by_those_who_may_read_the_entry_and_written_by_nobody() {
    big_stack(access_body);
}

async fn access_body() {
    let (db, orm) = install().await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let b = books(&mut tx, "Contoh Retail").await;
    let elsewhere = books(&mut tx, "Contoh Grosir").await;
    let mut people = Vec::new();
    for (name, group, company) in [
        ("reader", "group_account_readonly", b.company),
        ("accountant", "group_account_user", b.company),
        ("manager", "group_account_manager", b.company),
        ("outsider", "group_account_manager", elsewhere.company),
    ] {
        let group = xml_id(&mut tx, "account", group).await;
        people.push(user(&mut tx, company, group, name).await);
    }
    let [reader, accountant, manager, outsider] = people[..] else {
        panic!("four people");
    };
    let open = posted(&mut tx, &b, 1, 60).await;
    let hidden = posted(&mut tx, &b, 1, 60).await;
    let shown = finding(&mut tx, b.company, open, &[]).await;
    let secret = finding(&mut tx, b.company, hidden, &[("signature", "'a:2'")]).await;
    for exception in [shown, secret] {
        tx.execute(
            "INSERT INTO account_exception_event (exception_id, action, user_id, date) \
             VALUES ($1, 'detected', $2, now() AT TIME ZONE 'UTC')",
            &[&exception, &reader],
        )
        .await
        .unwrap();
    }
    // the readers of the company may not open the second entry
    let model: i64 = tx
        .query(
            "SELECT id::int8 FROM ir_model WHERE model = 'account.move'",
            &[],
        )
        .await
        .unwrap()[0]
        .get(0);
    tx.env()
        .records("ir.access")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("name", text("A confidential entry"))
                    .set_cell("model_id", Cell::Id(model))
                    .set_cell("operation", text("r"))
                    .set_cell("domain", text(&format!("[('id', '!=', {hidden})]"))),
            ],
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let orm = policy_orm(&db, &orm).await;

    // the manager sets the company up, for the own company only, and cannot delete the settings
    let mut tx = begin(&orm, manager).await;
    let config = configure(&mut tx, b.company, RawVals::new()).await.unwrap();
    change(&mut tx, &config, "sensitivity", text("standard"))
        .await
        .unwrap();
    let refused = tx
        .savepoint(async |tx| config.with_env(tx.env()).unlink(tx).await)
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Access);
    let config = config.int().unwrap();
    tx.commit().await.unwrap();

    for person in [reader, accountant, manager] {
        let mut tx = begin(&orm, person).await;
        let env = tx.env();
        let all = Domain::field("id").unwrap().ne(false);
        for (model, visible) in [(CONFIG, vec![config]), ("account.exception", vec![shown])] {
            let found = env.records(model).unwrap().search(&mut tx, &all).await;
            assert_eq!(found.unwrap().ids(), visible, "{model}");
        }
        let events = env
            .records("account.exception.event")
            .unwrap()
            .search(&mut tx, &all)
            .await
            .unwrap();
        assert_eq!(events.len(), 1);
        let banks = env
            .records("account.exception.bank")
            .unwrap()
            .search(&mut tx, &all)
            .await;
        assert_eq!(banks.unwrap_err().kind(), ErrorKind::Access);

        // the card counts what this person may read
        let settings = env.records(CONFIG).unwrap().browse([config]).unwrap();
        let Cell::Str(card) = settings.cell(&mut tx, "dashboard_card").await.unwrap() else {
            panic!("the settings have a card");
        };
        let card: Json = erp_sdk::serde_json::from_str(&card).unwrap();
        let stats = card["stats"].as_array().unwrap();
        let labels: Vec<&str> = stats
            .iter()
            .map(|stat| stat["label"].as_str().unwrap())
            .collect();
        assert_eq!(
            labels,
            [
                "Unusual amount",
                "Unusual account",
                "Possible duplicate",
                "Vendor bank account changed",
                "High confidence"
            ]
        );
        let counts: Vec<i64> = stats
            .iter()
            .map(|stat| stat["count"].as_i64().unwrap())
            .collect();
        assert_eq!(counts, [1, 0, 0, 0, 1]);
        let amount: Decimal = stats[0]["amount"].as_str().unwrap().parse().unwrap();
        assert_eq!(amount, Decimal::from(50));
        assert_eq!(
            stats[4]["domain"],
            json!([
                ["company_id", "=", b.company],
                ["state", "=", "open"],
                ["confidence", "=", "high"]
            ])
        );

        let exception = env
            .records("account.exception")
            .unwrap()
            .browse([shown])
            .unwrap();
        let refused = tx
            .savepoint(async |tx| {
                exception
                    .write(tx, RawVals::new().set_cell("state", text("valid")))
                    .await
            })
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Access);
        let unreadable = tx
            .savepoint(async |tx| {
                tx.env()
                    .records("account.exception")?
                    .browse([secret])?
                    .cell(tx, "impact")
                    .await
            })
            .await
            .unwrap_err();
        assert_eq!(unreadable.kind(), ErrorKind::Access);
        if person != manager {
            let refused = change(&mut tx, &settings, "sensitivity", text("more"))
                .await
                .unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::Access);
        }
        let checked = tx.savepoint(async |tx| check_now(tx, config).await).await;
        if person == reader {
            assert_eq!(checked.unwrap_err().kind(), ErrorKind::Access);
        } else {
            assert_eq!(checked.unwrap(), "Checked 2 entries, 0 exceptions found.");
            assert_ne!(
                settings.cell(&mut tx, "last_scan").await.unwrap(),
                Cell::Null
            );
        }
        tx.rollback().await.unwrap();
    }

    // a manager of another company sees and starts nothing here
    let mut tx = begin(&orm, outsider).await;
    let all = Domain::field("id").unwrap().ne(false);
    for model in [CONFIG, "account.exception", "account.exception.event"] {
        let found = tx.env().records(model).unwrap().search(&mut tx, &all).await;
        assert!(found.unwrap().is_empty(), "{model}");
    }
    let refused = tx
        .savepoint(async |tx| check_now(tx, config).await)
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Access);
    tx.rollback().await.unwrap();
}

#[test]
fn checks_that_are_turned_off_cannot_be_started_by_hand() {
    big_stack(off_body);
}

async fn off_body() {
    let (_db, orm) = install().await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let b = books(&mut tx, "Contoh Retail").await;
    let off = RawVals::new().set_cell("enabled", Cell::Bool(false));
    let config = configure(&mut tx, b.company, off).await.unwrap();
    let refused = check_now(&mut tx, config.int().unwrap()).await.unwrap_err();
    assert!(refused.message().contains("Turn on"), "{refused}");
    tx.rollback().await.unwrap();
}

#[test]
fn a_finding_says_in_words_what_it_rests_on() {
    big_stack(texts_body);
}

async fn texts_body() {
    let (_db, orm) = install().await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let b = books(&mut tx, "Contoh Retail").await;
    tx.execute(
        "UPDATE res_currency SET symbol = 'Rp', position = 'before', decimal_places = 0 \
         WHERE id = (SELECT currency_id FROM res_company WHERE id = $1)",
        &[&b.company],
    )
    .await
    .unwrap();
    let vendor = tx
        .env()
        .records("res.partner")
        .unwrap()
        .create(
            &mut tx,
            vec![RawVals::new().set_cell("name", text("Contoh Supplier"))],
        )
        .await
        .unwrap()
        .int()
        .unwrap();
    let bank = tx
        .env()
        .records("res.partner.bank")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("account_number", text("123-456-5678"))
                    .set_cell("bank_name", text("Bank Contoh"))
                    .set_cell("partner_id", Cell::Id(vendor)),
            ],
        )
        .await
        .unwrap()
        .int()
        .unwrap();
    let entry = posted(&mut tx, &b, 1, 60).await;
    let other = posted(&mut tx, &b, 1, 60).await;
    let rows = tx
        .query(
            "SELECT m.id::int8, m.name::text, min(l.id)::int8 FROM account_move m \
             JOIN account_move_line l ON l.move_id = m.id WHERE m.id = ANY($1::int8[]) \
             GROUP BY m.id ORDER BY m.id",
            &[&vec![entry, other]],
        )
        .await
        .unwrap();
    let (name, line): (String, i64) = (rows[0].get(1), rows[0].get(2));
    let other_name: String = rows[1].get(1);
    let (line, vendor, bank, other) = (
        line.to_string(),
        vendor.to_string(),
        bank.to_string(),
        other.to_string(),
    );
    let (debit, credit, checker) = (
        b.debit.to_string(),
        b.credit.to_string(),
        xml_id(&mut tx, "account_exceptions", "user_checker")
            .await
            .to_string(),
    );
    let bill = ("move_type", "'in_invoice'");
    let cases: [(Columns, &str, &str, &str); 6] = [
        (
            &[
                bill,
                ("move_line_id", &line),
                ("amount", "68360671"),
                ("expected_amount", "5600000"),
                ("ratio", "12.2073"),
                ("basis_level", "'partner_product'"),
                ("basis_count", "37"),
            ],
            "Unusual amount",
            "12.2 times the usual Rp 5,600,000 (37 entries)",
            "Line \"Office rent\" is Rp 68,360,671: 12.2 times the usual Rp 5,600,000 for this \
             vendor and product (37 entries).",
        ),
        (
            &[
                ("kind", "'account'"),
                ("account_id", &credit),
                ("expected_account_id", &debit),
                ("basis_level", "'product'"),
                ("basis_count", "18"),
            ],
            "Unusual account",
            "Usually 600000 600000 (18 entries)",
            "A line is posted to 210000 210000. The usual account for this product is 600000 \
             600000 (18 entries).",
        ),
        (
            &[
                bill,
                ("kind", "'duplicate'"),
                ("amount", "25000000"),
                ("related_move_id", &other),
            ],
            "Possible duplicate",
            "Same vendor and total as {other}",
            "{name} has the same vendor, currency and total (Rp 25,000,000) as {other}. Check \
             whether the same document was entered twice.",
        ),
        (
            &[
                bill,
                ("kind", "'bank'"),
                ("partner_id", &vendor),
                ("partner_bank_id", &bank),
                ("bank_named", "true"),
                ("bank_number", "'1234565678'"),
                ("bank_previous", "'1234561111'"),
                ("changed_on", "'2024-03-14 05:00:00'"),
                ("changed_by", &checker),
            ],
            "Vendor bank account changed",
            "Number ends in 5678, before in 1111",
            "The bank account of Contoh Supplier at Bank Contoh changed on 2024-03-14 by \
             Exception check (automatic). The number ends in 5678, before it ended in 1111. This \
             document names it as the recipient bank. Confirm the account with the vendor through \
             a known contact before you pay.",
        ),
        (
            &[
                bill,
                ("kind", "'bank'"),
                ("partner_id", &vendor),
                ("bank_number", "'1234565678'"),
            ],
            "Vendor bank account changed",
            "New or changed account ending in 5678",
            "The bank account of Contoh Supplier was added or changed. It ends in 5678, and no \
             earlier number is known. This document does not name the account, but a payment can \
             still choose it. Confirm the account with the vendor through a known contact before \
             you pay.",
        ),
        (
            &[
                bill,
                ("kind", "'bank'"),
                ("partner_id", &vendor),
                ("bank_number", "'1234565678'"),
                ("bank_previous", "'1234565678'"),
                ("bank_named", "true"),
            ],
            "Vendor bank account changed",
            "Other holder or owner, account ending in 5678",
            "The bank account of Contoh Supplier has another holder or owner since a change. It \
             ends in 5678. This document names it as the recipient bank. Confirm the account with \
             the vendor through a known contact before you pay.",
        ),
    ];
    for (index, (facts, kind, reason, summary)) in cases.into_iter().enumerate() {
        let signature = format!("'case:{index}'");
        let mut facts = facts.to_vec();
        facts.push(("signature", &signature));
        let id = finding(&mut tx, b.company, entry, &facts).await;
        let exception = tx
            .env()
            .with_company(b.company)
            .unwrap()
            .records("account.exception")
            .unwrap()
            .browse([id])
            .unwrap();
        for (field, expected) in [
            ("display_name", format!("{name} - {kind}").as_str()),
            ("reason", reason),
            ("summary", summary),
        ] {
            let Cell::Str(shown) = exception.cell(&mut tx, field).await.unwrap() else {
                panic!("{field} is empty");
            };
            assert_eq!(
                shown.replace('\u{a0}', " "),
                expected
                    .replace("{name}", &name)
                    .replace("{other}", &other_name),
                "{field}"
            );
        }
    }
    tx.rollback().await.unwrap();
}

#[test]
fn an_exception_is_kept_once_until_the_check_closed_it() {
    big_stack(signature_body);
}

async fn signature_body() {
    let (_db, orm) = install().await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let b = books(&mut tx, "Contoh Retail").await;
    let entry = posted(&mut tx, &b, 1, 60).await;
    finding(&mut tx, b.company, entry, &[("state", "'closed'")]).await;
    finding(&mut tx, b.company, entry, &[("state", "'corrected'")]).await;
    let again = tx
        .savepoint(async |tx| {
            tx.execute(
                "INSERT INTO account_exception \
                     (company_id, move_id, kind, state, confidence, signature) \
                 VALUES ($1, $2, 'amount', 'open', 'low', 'a:1')",
                &[&b.company, &entry],
            )
            .await
        })
        .await
        .unwrap_err();
    assert_eq!(again.sqlstate(), Some("23505"), "{again}");
    tx.rollback().await.unwrap();
}

/// How many statements it takes to post an entry and a bill after the first ones, in a database
/// with `module`.
async fn posting_statements(module: &'static str) -> [u64; 2] {
    let (_db, orm) = installed::install(module).await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let b = books(&mut tx, "Contoh Retail").await;
    installed::account(&mut tx, b.company, "211000", "liability_payable").await;
    let bills = installed::journal(&mut tx, b.company, "BILL").await;
    tx.execute(
        "UPDATE account_journal SET type = 'purchase' WHERE id = $1",
        &[&bills],
    )
    .await
    .unwrap();
    tx.invalidate_model("account.journal", None).await.unwrap();
    let vendor = named(&mut tx, "res.partner", "Contoh Pemasok").await;
    if module == "account_exceptions" {
        configure(&mut tx, b.company, RawVals::new()).await.unwrap();
    }
    let date = Cell::Date(day(&mut tx, b.company, 1).await);
    let entries = tx
        .env()
        .with_company(b.company)
        .unwrap()
        .records("account.move")
        .unwrap();
    let mut counts = [0; 2];
    for _ in 0..2 {
        let vals = |kind: &str, journal: i64| {
            RawVals::new()
                .set_cell("move_type", text(kind))
                .set_cell("company_id", Cell::Id(b.company))
                .set_cell("journal_id", Cell::Id(journal))
                .set_cell("date", date.clone())
        };
        let accrual = vals("entry", b.journal).set_commands(
            "line_ids",
            [("100", b.debit), ("-100", b.credit)]
                .map(|(amount, account)| Command::create(leg(account, None, amount))),
        );
        let bill = vals("in_invoice", bills)
            .set_cell("invoice_date", date.clone())
            .set_cell("partner_id", Cell::Id(vendor))
            .set_commands(
                "invoice_line_ids",
                [Command::create(sold(None, b.debit, "2", "50"))],
            );
        for (at, vals) in [accrual, bill].into_iter().enumerate() {
            let entry = entries.create(&mut tx, vec![vals]).await.unwrap();
            tx.flush().await.unwrap();
            let before = tx.query_count();
            entry
                .call::<_, ()>(&mut tx, "action_post", ())
                .await
                .unwrap();
            tx.flush().await.unwrap();
            counts[at] = tx.query_count() - before;
        }
    }
    tx.rollback().await.unwrap();
    counts
}

#[test]
fn posting_takes_no_statement_more_where_entries_are_checked() {
    big_stack(posting_body);
}

async fn posting_body() {
    let plain = posting_statements("account").await;
    assert!(plain.iter().all(|count| *count > 0), "{plain:?}");
    assert_eq!(posting_statements("account_exceptions").await, plain);
}
