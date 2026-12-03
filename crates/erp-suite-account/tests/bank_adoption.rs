// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::unwrap_used, reason = "integration tests")]
use erp_sdk::{Command, ErrorKind, prelude::*};
use erp_testkit::Harness;
fn dec(n: &str) -> Decimal {
    n.parse().unwrap()
}
fn d(y: i32, m: u32, day: u32) -> Date {
    Date::from_ymd(y, m, day).unwrap()
}
async fn create(tx: &mut Transaction, env: &Env, model: &str, vals: RawVals) -> i64 {
    env.records(model)
        .unwrap()
        .create(tx, vec![vals])
        .await
        .unwrap()
        .ids()[0]
}

async fn external(tx: &mut Transaction, model: &str, name: &str, id: i64) {
    tx.execute(
        "INSERT INTO ir_model_data(module,name,model,res_id) VALUES ('historic', $1,$2,$3)",
        &[&name, &model, &id],
    )
    .await
    .unwrap();
}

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
    let h = Harness::builder([
        &erp_addon_base::ADDON,
        &erp_addon_web::ADDON,
        &erp_addon_uom::ADDON,
        &erp_addon_product::ADDON,
        &erp_addon_analytic::ADDON,
        &erp_addon_account::ADDON,
        &erp_data::model_data::ADDON,
    ])
    .policy(
        erp_testkit::FieldPolicy::new()
            .member(90211, ["base.group_user"])
            .member(1, ["account.group_account_manager", "base.group_user"]),
    )
    .with_decls([erp_data::ir_model_data_decl()])
    .require_sql_objects([&erp_addon_account::reconcile::history_guard::MANIFEST])
    .schema_sync_options(erp_testkit::SchemaSyncOptions::inline().lifecycle(true))
    .build()
    .await
    .unwrap();
    let mut tx = h.begin().await.unwrap();

    for (module, name) in [
        ("base", "group_system"),
        ("base", "group_user"),
        ("base", "group_erp_manager"),
        ("account", "group_account_manager"),
        ("account", "group_account_user"),
        ("account", "group_account_readonly"),
    ] {
        let label = format!("{module}.{name}");
        let id:i64=tx.query("INSERT INTO res_groups(name) VALUES (jsonb_build_object('en_US',$1::text)) RETURNING id::int8",&[&label]).await.unwrap()[0].get(0);
        tx.execute(
            "INSERT INTO ir_model_data(module,name,model,res_id) VALUES ($1,$2,'res.groups',$3)",
            &[&module, &name, &id],
        )
        .await
        .unwrap();
    }
    let system = tx.env().clone();
    let currency = create(
        &mut tx,
        &system,
        "res.currency",
        RawVals::new()
            .set_cell("name", Cell::Str("USD".into()))
            .set_cell("symbol", Cell::Str("$".into()))
            .set_cell("rounding", Cell::Decimal(dec("0.01"))),
    )
    .await;
    let company = create(
        &mut tx,
        &system,
        "res.company",
        RawVals::new()
            .set_cell("name", Cell::Str("Bank History".into()))
            .set_cell("currency_id", Cell::Id(currency)),
    )
    .await;
    let env = system.with_company(company).unwrap();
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
