// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::unwrap_used, reason = "integration tests")]
use erp_sdk::{Command, ErrorKind, prelude::*};
mod history_fixture;
use history_fixture::{create, d, dec, external};
async fn adopt(
    tx: &mut Transaction,
    lines: &Records,
    line_refs: &[&str],
    move_refs: &[&str],
) -> Result<()> {
    let refs = |ids: &[&str]| {
        ids.iter()
            .map(|s| format!("historic.{s}"))
            .collect::<Vec<_>>()
    };
    lines
        .call(
            tx,
            "action_adopt_posted_moves",
            (refs(line_refs), refs(move_refs)),
        )
        .await
}

#[tokio::test]
async fn imported_split_entry_is_adopted_once_with_exact_owner_and_amount() {
    let (h, mut tx, env, currency, company) = history_fixture::ledger().await;
    let account = |name: &str, code: &str, kind: &str| {
        RawVals::new()
            .set_cell("name", Cell::Str(name.into()))
            .set_cell("code", Cell::Str(code.into()))
            .set_cell("account_type", Cell::Str(kind.into()))
    };
    let cash = create(
        &mut tx,
        &env,
        "account.account",
        account("Bank", "101", "asset_cash"),
    )
    .await;
    let income = create(
        &mut tx,
        &env,
        "account.account",
        account("Income", "401", "income"),
    )
    .await;
    let journal = env
        .records("account.journal")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("name", Cell::Str("Checking".into()))
                    .set_cell("code", Cell::Str("BNK".into()))
                    .set_cell("type", Cell::Str("bank".into()))
                    .set_cell("default_account_id", Cell::Id(cash)),
            ],
        )
        .await
        .unwrap();
    let mut items = Vec::new();
    for (account, amount) in [(cash, "100"), (income, "-80"), (income, "-20")] {
        items.push(Command::create(
            RawVals::new()
                .set_cell("name", Cell::Str("Previously booked".into()))
                .set_cell("account_id", Cell::Id(account))
                .set_cell("balance", Cell::Decimal(dec(amount)))
                .set_cell("amount_currency", Cell::Decimal(dec(amount)))
                .set_cell("currency_id", Cell::Id(currency)),
        ));
    }
    let move_vals = RawVals::new()
        .set_cell("move_type", Cell::Str("entry".into()))
        .set_cell("journal_id", Cell::Id(journal.ids()[0]))
        .set_cell("date", Cell::Date(d(2026, 6, 15)))
        .set_commands("line_ids", items);
    let move_model = env.records("account.move").unwrap();
    let entries = move_model
        .create(&mut tx, vec![move_vals.clone(), move_vals])
        .await
        .unwrap();
    let entry = move_model.browse([entries.ids()[0]]).unwrap();
    external(&mut tx, "account.move", "entry", entries.ids()[0]).await;
    external(&mut tx, "account.move", "second", entries.ids()[1]).await;
    let line_vals = |amount, date| {
        RawVals::new()
            .set_cell("journal_id", Cell::Id(journal.ids()[0]))
            .set_cell("date", Cell::Date(date))
            .set_cell("amount", Cell::Decimal(dec(amount)))
            .set_cell("payment_ref", Cell::Str("Wire".into()))
    };
    let model = env.records("account.bank.statement.line").unwrap();
    let lines = model
        .create(
            &mut tx,
            vec![
                line_vals("100", d(2026, 6, 15)),
                line_vals("-100", d(2026, 6, 15)),
                line_vals("100", d(2026, 6, 16)),
                line_vals("100", d(2026, 6, 15)),
            ],
        )
        .await
        .unwrap();
    let ids = lines.ids();
    for (id, alias) in ids
        .iter()
        .zip(["deposit", "wrong_sign", "wrong_date", "other"])
    {
        external(&mut tx, "account.bank.statement.line", alias, *id).await;
    }
    let first = model.browse([ids[0]]).unwrap();
    assert!(
        adopt(&mut tx, &first, &["deposit"], &["entry"])
            .await
            .is_err(),
        "draft journal rejected"
    );
    entries
        .call::<(), ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    let original_items = entry.related(&mut tx, "line_ids").await.unwrap().ids();
    assert_eq!(original_items.len(), 3);
    assert!(
        adopt(&mut tx, &first, &["wrong_sign"], &["entry"])
            .await
            .is_err(),
        "external line identity must match the selection"
    );
    for (idx, alias) in [(1, "wrong_sign"), (2, "wrong_date")] {
        assert!(
            adopt(
                &mut tx,
                &model.browse([ids[idx]]).unwrap(),
                &[alias],
                &["entry"]
            )
            .await
            .is_err()
        );
    }
    assert!(
        adopt(
            &mut tx,
            &model.browse([ids[0], ids[2]]).unwrap(),
            &["deposit", "wrong_date"],
            &["entry", "second"]
        )
        .await
        .is_err()
    );
    assert_eq!(
        first.cell(&mut tx, "is_reconciled").await.unwrap(),
        Cell::Bool(false),
        "an invalid member rolls back the entire batch"
    );
    let ordinary = env
        .with_user(90211)
        .sudo(false)
        .records("account.bank.statement.line")
        .unwrap()
        .browse([ids[0]])
        .unwrap();
    let denied = adopt(&mut tx, &ordinary, &["deposit"], &["entry"])
        .await
        .unwrap_err();
    assert_eq!(denied.kind(), ErrorKind::Access, "{denied}");
    adopt(&mut tx, &first, &["deposit"], &["entry"])
        .await
        .unwrap();
    let audit = first.cell(&mut tx, "history_adoption").await.unwrap();
    assert!(
        matches!(&audit,Cell::Json(j) if j["move_ref"]=="historic.entry" && j["line_ref"]=="historic.deposit" && j["adopted_at"].is_string())
    );
    adopt(&mut tx, &first, &["deposit"], &["entry"])
        .await
        .unwrap();
    assert_eq!(
        first.cell(&mut tx, "history_adoption").await.unwrap(),
        audit
    );
    assert_eq!(
        first.cell(&mut tx, "move_id").await.unwrap(),
        Cell::Id(entry.ids()[0])
    );
    assert_eq!(
        first.cell(&mut tx, "is_reconciled").await.unwrap(),
        Cell::Bool(true)
    );
    assert_eq!(
        entry.related(&mut tx, "line_ids").await.unwrap().ids(),
        original_items
    );
    assert!(
        adopt(
            &mut tx,
            &model.browse([ids[3]]).unwrap(),
            &["other"],
            &["entry"]
        )
        .await
        .is_err(),
        "a move can have only one statement owner"
    );
    let competing_line = model
        .create(&mut tx, vec![line_vals("100", d(2026, 6, 15))])
        .await
        .unwrap()
        .ids()[0];
    external(
        &mut tx,
        "account.bank.statement.line",
        "competing",
        competing_line,
    )
    .await;
    tx.commit().await.unwrap();
    drop(tx);

    // A second importer can hold an older snapshot and select a different bank line.
    let second_move = entries.ids()[1];
    let mut earlier = h.begin().await.unwrap();
    assert_eq!(
        earlier
            .query(
                "SELECT COUNT(*) FROM account_bank_statement_line WHERE move_id=$1",
                &[&second_move]
            )
            .await
            .unwrap()[0]
            .get::<_, i64>(0),
        0
    );
    let mut winner = h.begin().await.unwrap();
    let winning_line = winner
        .env()
        .with_company(company)
        .unwrap()
        .records("account.bank.statement.line")
        .unwrap()
        .browse([ids[3]])
        .unwrap();
    adopt(&mut winner, &winning_line, &["other"], &["second"])
        .await
        .unwrap();
    winner.commit().await.unwrap();
    drop(winner);

    let rival = earlier
        .env()
        .with_company(company)
        .unwrap()
        .records("account.bank.statement.line")
        .unwrap()
        .browse([competing_line])
        .unwrap();
    assert!(
        adopt(&mut earlier, &rival, &["competing"], &["second"])
            .await
            .is_err(),
        "overlapping repeatable-read snapshots cannot both claim the same posted entry"
    );
    earlier.rollback().await.unwrap();
    drop(earlier);
    h.cleanup().await.unwrap();
}

#[tokio::test]
async fn issued_liquidity_keeps_its_party_and_open_suspense_uses_the_existing_ledger() {
    let (h, mut tx, env, currency, _) = history_fixture::ledger().await;
    let mut accounts = Vec::new();
    for (code, kind) in [
        ("101", "asset_cash"),
        ("120", "asset_current"),
        ("410", "income"),
    ] {
        accounts.push(
            create(
                &mut tx,
                &env,
                "account.account",
                RawVals::new()
                    .set_cell("name", Cell::Str(code.into()))
                    .set_cell("code", Cell::Str(code.into()))
                    .set_cell("account_type", Cell::Str(kind.into()))
                    .set_cell("reconcile", Cell::Bool(code == "120")),
            )
            .await,
        );
    }
    let bank = accounts[0];
    let suspense = accounts[1];
    let income = accounts[2];
    let journal = create(
        &mut tx,
        &env,
        "account.journal",
        RawVals::new()
            .set_cell("name", Cell::Str("History".into()))
            .set_cell("code", Cell::Str("HIS".into()))
            .set_cell("type", Cell::Str("bank".into()))
            .set_cell("default_account_id", Cell::Id(bank))
            .set_cell("suspense_account_id", Cell::Id(suspense)),
    )
    .await;
    let mut people = Vec::new();
    for name in ["Beneficiary", "Journal contact"] {
        people.push(
            create(
                &mut tx,
                &env,
                "res.partner",
                RawVals::new().set_cell("name", Cell::Str(name.into())),
            )
            .await,
        );
    }
    let party = people[0];
    let header = people[1];
    let leg = |account, amount: &str| {
        Command::create(
            RawVals::new()
                .set_cell("account_id", Cell::Id(account))
                .set_cell("name", Cell::Str("Issued leg".into()))
                .set_cell("balance", Cell::Decimal(dec(amount)))
                .set_cell("amount_currency", Cell::Decimal(dec(amount)))
                .set_cell("currency_id", Cell::Id(currency))
                .set_cell("partner_id", Cell::Id(party)),
        )
    };
    let entry = |dr, cr| {
        RawVals::new()
            .set_cell("move_type", Cell::Str("entry".into()))
            .set_cell("journal_id", Cell::Id(journal))
            .set_cell("date", Cell::Date(d(2020, 2, 2)))
            .set_cell("partner_id", Cell::Id(header))
            .set_commands("line_ids", vec![leg(dr, "30"), leg(cr, "-30")])
    };
    let moves = env
        .records("account.move")
        .unwrap()
        .create(
            &mut tx,
            vec![
                entry(bank, income),
                entry(bank, suspense),
                entry(suspense, income),
            ],
        )
        .await
        .unwrap();
    moves
        .call::<_, ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    let mids = moves.ids();
    external(&mut tx, "account.move", "booked", mids[0]).await;
    external(&mut tx, "account.move", "pending", mids[1]).await;
    let mut legs = Vec::new();
    for (mid, acct, alias) in [
        (mids[0], bank, "cash1"),
        (mids[1], bank, "cash2"),
        (mids[1], suspense, "holding"),
        (mids[2], suspense, "resolution"),
    ] {
        let id=tx.query("SELECT id::int8 FROM account_move_line WHERE move_id=$1 AND account_id=$2 AND partner_id=$3",&[&mid,&acct,&party]).await.unwrap()[0].get(0);
        external(&mut tx, "account.move.line", alias, id).await;
        legs.push(id);
    }
    let line = RawVals::new()
        .set_cell("journal_id", Cell::Id(journal))
        .set_cell("date", Cell::Date(d(2020, 2, 2)))
        .set_cell("amount", Cell::Decimal(dec("30")))
        .set_cell("payment_ref", Cell::Str("Imported receipt".into()))
        .set_cell("partner_id", Cell::Id(party));
    let model = env.records("account.bank.statement.line").unwrap();
    let lines = model
        .create(&mut tx, vec![line.clone(), line])
        .await
        .unwrap();
    let ids = lines.ids();
    external(&mut tx, "account.bank.statement.line", "row1", ids[0]).await;
    external(&mut tx, "account.bank.statement.line", "row2", ids[1]).await;
    let first = model.browse([ids[0]]).unwrap();
    let second = model.browse([ids[1]]).unwrap();
    assert!(
        adopt(&mut tx, &first, &["row1"], &["booked"])
            .await
            .is_err(),
        "header-only evidence still requires the header party"
    );
    let action = "action_adopt_issued_bank_items";
    let strings = |names: &[&str]| {
        names
            .iter()
            .map(|s| {
                if s.is_empty() {
                    String::new()
                } else {
                    format!("historic.{s}")
                }
            })
            .collect::<Vec<_>>()
    };
    let args = |liquidity: &[&str], sus: &[&str]| {
        (
            strings(&["row1", "row2"]),
            strings(&["booked", "pending"]),
            strings(liquidity),
            strings(sus),
        )
    };
    assert!(
        lines
            .call::<_, ()>(&mut tx, action, args(&["cash2", "cash1"], &["", "holding"]))
            .await
            .is_err()
    );
    assert!(
        lines
            .call::<_, ()>(
                &mut tx,
                action,
                args(&["cash1", "cash2"], &["", "resolution"])
            )
            .await
            .is_err()
    );
    let denied = env
        .with_user(90211)
        .sudo(false)
        .records("account.bank.statement.line")
        .unwrap()
        .browse(ids.clone())
        .unwrap();
    assert_eq!(
        denied
            .call::<_, ()>(&mut tx, action, args(&["cash1", "cash2"], &["", "holding"]))
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::Access
    );
    let matches = args(&["cash1", "cash2"], &["", "holding"]);
    lines
        .call::<_, ()>(&mut tx, action, matches.clone())
        .await
        .unwrap();
    lines
        .call::<_, ()>(&mut tx, action, matches.clone())
        .await
        .unwrap();
    assert_eq!(
        first.cell(&mut tx, "is_reconciled").await.unwrap(),
        Cell::Bool(true)
    );
    assert_eq!(
        second.cell(&mut tx, "is_reconciled").await.unwrap(),
        Cell::Bool(false)
    );
    assert_eq!(
        second.cell(&mut tx, "move_id").await.unwrap(),
        Cell::Id(mids[1])
    );
    assert!(
        second
            .call::<_, ()>(&mut tx, "action_reconcile_line", ())
            .await
            .is_err(),
        "original suspense is still outstanding"
    );
    let original = second.cell(&mut tx, "history_adoption").await.unwrap();
    env.records("account.move.line")
        .unwrap()
        .browse([legs[2], legs[3]])
        .unwrap()
        .call::<_, ()>(&mut tx, "reconcile", ())
        .await
        .unwrap();
    second
        .call::<_, ()>(&mut tx, "action_reconcile_line", ())
        .await
        .unwrap();
    assert_eq!(
        second.cell(&mut tx, "is_reconciled").await.unwrap(),
        Cell::Bool(true)
    );
    assert_eq!(
        second.cell(&mut tx, "history_adoption").await.unwrap(),
        original
    );
    lines.call::<_, ()>(&mut tx, action, matches).await.unwrap();
    assert_eq!(
        first.cell(&mut tx, "partner_id").await.unwrap(),
        Cell::Id(party)
    );
    assert_eq!(
        env.records("account.move")
            .unwrap()
            .browse([mids[0]])
            .unwrap()
            .cell(&mut tx, "partner_id")
            .await
            .unwrap(),
        Cell::Id(header)
    );
    assert_eq!(
        tx.query("SELECT count(*) FROM account_move", &[])
            .await
            .unwrap()[0]
            .get::<_, i64>(0),
        3
    );
    assert_eq!(
        tx.query("SELECT count(*) FROM account_move_line", &[])
            .await
            .unwrap()[0]
            .get::<_, i64>(0),
        6
    );
    let partial: i64 = tx
        .query(
            "SELECT id FROM account_partial_reconcile WHERE debit_move_id=$1 AND credit_move_id=$2",
            &[&legs[3], &legs[2]],
        )
        .await
        .unwrap()[0]
        .get(0);
    env.records("account.partial.reconcile")
        .unwrap()
        .browse([partial])
        .unwrap()
        .unlink(&mut tx)
        .await
        .unwrap();
    assert_eq!(
        second.cell(&mut tx, "is_reconciled").await.unwrap(),
        Cell::Bool(false)
    );
    assert_eq!(
        second.cell(&mut tx, "move_id").await.unwrap(),
        Cell::Id(mids[1])
    );
    tx.rollback().await.unwrap();
    drop(tx);
    h.cleanup().await.unwrap();
}
