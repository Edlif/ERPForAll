// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::unwrap_used, reason = "integration tests")]
use erp_sdk::{Command, ErrorKind, prelude::*};
mod history_fixture;
use history_fixture::{create, d, dec, external};

async fn adopt(
    tx: &mut Transaction,
    payments: &Records,
    pairs: &[(&str, &str, &str)],
) -> Result<()> {
    let refs: Vec<_> = pairs.iter().map(|p| format!("historic.{}", p.0)).collect();
    let mids: Vec<_> = pairs.iter().map(|p| format!("historic.{}", p.1)).collect();
    let nums: Vec<_> = pairs.iter().map(|p| p.2.to_owned()).collect();
    payments
        .call(
            tx,
            "action_adopt_posted_moves",
            (refs, mids, nums, Vec::<String>::new()),
        )
        .await
}

async fn balances(tx: &mut Transaction) -> String {
    tx.query(
        "SELECT jsonb_build_array(
      (SELECT jsonb_agg(to_jsonb(l) ORDER BY l.id) FROM account_move_line l),
      (SELECT jsonb_agg(to_jsonb(o) ORDER BY o.line_id) FROM account_open_item o),
      (SELECT jsonb_agg(to_jsonb(p) ORDER BY p.id) FROM account_partial_reconcile p),
      (SELECT count(*) FROM account_move))::text",
        &[],
    )
    .await
    .unwrap()[0]
        .get(0)
}

#[tokio::test]
async fn adopt_original_payment_keeps_the_settled_ledger_and_one_owner() {
    let (h, mut tx, env, currency, company) = history_fixture::ledger().await;
    let date = d(2026, 6, 15);
    let account = |name: &str, code: &str, kind: &str, reconcile| {
        RawVals::new()
            .set_cell("name", Cell::Str(name.into()))
            .set_cell("code", Cell::Str(code.into()))
            .set_cell("account_type", Cell::Str(kind.into()))
            .set_cell("reconcile", Cell::Bool(reconcile))
    };
    let bank = create(
        &mut tx,
        &env,
        "account.account",
        account("Bank", "101", "asset_cash", false),
    )
    .await;
    let recv = create(
        &mut tx,
        &env,
        "account.account",
        account("Debtors", "111", "asset_receivable", true),
    )
    .await;
    let fee = create(
        &mut tx,
        &env,
        "account.account",
        account("Processing Fees", "610", "expense_other", false),
    )
    .await;
    let journal = create(
        &mut tx,
        &env,
        "account.journal",
        RawVals::new()
            .set_cell("name", Cell::Str("Operating Bank".into()))
            .set_cell("code", Cell::Str("BNK".into()))
            .set_cell("type", Cell::Str("bank".into()))
            .set_cell("default_account_id", Cell::Id(bank)),
    )
    .await;
    let method = create(
        &mut tx,
        &env,
        "account.payment.method",
        RawVals::new()
            .set_cell("name", Cell::Str("Transfer".into()))
            .set_cell("code", Cell::Str("transfer".into()))
            .set_cell("payment_type", Cell::Str("inbound".into())),
    )
    .await;
    let method_line = create(
        &mut tx,
        &env,
        "account.payment.method.line",
        RawVals::new()
            .set_cell("journal_id", Cell::Id(journal))
            .set_cell("payment_method_id", Cell::Id(method))
            .set_cell("payment_account_id", Cell::Id(bank)),
    )
    .await;
    let partner = create(
        &mut tx,
        &env,
        "res.partner",
        RawVals::new().set_cell("name", Cell::Str("Customer".into())),
    )
    .await;
    let fx = create(
        &mut tx,
        &env,
        "res.currency",
        RawVals::new()
            .set_cell("name", Cell::Str("EUR".into()))
            .set_cell("symbol", Cell::Str("€".into()))
            .set_cell("rounding", Cell::Decimal(dec("0.01"))),
    )
    .await;
    let other_company = create(
        &mut tx,
        &env,
        "res.company",
        RawVals::new()
            .set_cell("name", Cell::Str("Another Legal Entity".into()))
            .set_cell("currency_id", Cell::Id(currency)),
    )
    .await;
    let item = |acc, amount: &str| {
        Command::create(
            RawVals::new()
                .set_cell("account_id", Cell::Id(acc))
                .set_cell("name", Cell::Str("Original".into()))
                .set_cell("currency_id", Cell::Id(currency))
                .set_cell("partner_id", Cell::Id(partner))
                .set_cell("balance", Cell::Decimal(dec(amount)))
                .set_cell("amount_currency", Cell::Decimal(dec(amount)))
                .set_cell("date_maturity", Cell::Date(date)),
        )
    };
    let entry = |items| {
        RawVals::new()
            .set_cell("move_type", Cell::Str("entry".into()))
            .set_cell("journal_id", Cell::Id(journal))
            .set_cell("currency_id", Cell::Id(currency))
            .set_cell("partner_id", Cell::Id(partner))
            .set_cell("date", Cell::Date(date))
            .set_commands("line_ids", items)
    };
    let moves = env
        .records("account.move")
        .unwrap()
        .create(
            &mut tx,
            vec![
                entry(vec![item(bank, "125"), item(recv, "-125")]),
                entry(vec![item(bank, "125"), item(recv, "-125")]),
                entry(vec![item(bank, "-20"), item(recv, "20")]),
                entry(vec![
                    item(bank, "125"),
                    item(recv, "-124"),
                    item(recv, "-1"),
                ]),
                entry(vec![item(bank, "125"), item(recv, "-127"), item(fee, "2")]),
                entry(vec![item(bank, "125"), item(recv, "-125")]),
            ],
        )
        .await
        .unwrap();
    for (alias, id) in [
        "entry1",
        "entry2",
        "offset",
        "split",
        "fee_entry",
        "bank_entry",
    ]
    .iter()
    .zip(moves.ids())
    {
        external(&mut tx, "account.move", alias, id).await;
    }
    let draft = |cur| {
        RawVals::new()
            .set_cell("journal_id", Cell::Id(journal))
            .set_cell("currency_id", Cell::Id(cur))
            .set_cell("partner_id", Cell::Id(partner))
            .set_cell("amount", Cell::Decimal(dec("125")))
            .set_cell("date", Cell::Date(date))
            .set_cell("payment_type", Cell::Str("inbound".into()))
            .set_cell("partner_type", Cell::Str("customer".into()))
            .set_cell("payment_method_line_id", Cell::Id(method_line))
            .set_cell("destination_account_id", Cell::Id(recv))
            .set_cell("payment_reference", Cell::Str("ORIGINAL-WIRE".into()))
    };
    let pays = env
        .records("account.payment")
        .unwrap()
        .create(
            &mut tx,
            vec![
                draft(currency),
                draft(currency),
                draft(fx),
                draft(currency),
                draft(currency),
            ],
        )
        .await
        .unwrap();
    let ids = pays.ids();
    let mids = moves.ids();
    for (alias, id) in ["p1", "p2", "foreign", "competing", "with_fee"]
        .iter()
        .zip(&ids)
    {
        external(&mut tx, "account.payment", alias, *id).await;
    }
    let fee_line: i64 = tx
        .query(
            "SELECT id::int8 FROM account_move_line WHERE move_id=$1 AND account_id=$2",
            &[&mids[4], &fee],
        )
        .await
        .unwrap()[0]
        .get(0);
    external(&mut tx, "account.move.line", "payment_fee", fee_line).await;
    let bank_line = create(
        &mut tx,
        &env,
        "account.bank.statement.line",
        RawVals::new()
            .set_cell("journal_id", Cell::Id(journal))
            .set_cell("partner_id", Cell::Id(partner))
            .set_cell("amount", Cell::Decimal(dec("125")))
            .set_cell("date", Cell::Date(date))
            .set_cell("payment_ref", Cell::Str("Historical deposit".into())),
    )
    .await;
    external(
        &mut tx,
        "account.bank.statement.line",
        "statement",
        bank_line,
    )
    .await;
    let first = pays.browse([ids[0]]).unwrap();
    let success = [("p1", "entry1", "OLD/001")];
    assert!(
        adopt(&mut tx, &first, &success).await.is_err(),
        "unposted entry"
    );
    moves
        .call::<(), ()>(&mut tx, "action_post", ())
        .await
        .unwrap();
    let settlement:Vec<i64>=tx.query("SELECT id::int8 FROM account_move_line WHERE account_id=$1 AND move_id=ANY($2) ORDER BY id",&[&recv,&vec![mids[0],mids[2]]]).await.unwrap().iter().map(|r|r.get(0)).collect();
    env.records("account.move.line")
        .unwrap()
        .browse(settlement)
        .unwrap()
        .call::<(), ()>(&mut tx, "reconcile", ())
        .await
        .unwrap();
    let partials: i64 = tx
        .query("SELECT count(*) FROM account_partial_reconcile", &[])
        .await
        .unwrap()[0]
        .get(0);
    assert_eq!(partials, 1);
    let before = balances(&mut tx).await;
    let outsider = env
        .with_user(90211)
        .sudo(false)
        .records("account.payment")
        .unwrap()
        .browse([ids[0]])
        .unwrap();
    assert_eq!(
        adopt(&mut tx, &outsider, &success)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::Access
    );
    let foreign = pays.browse([ids[2]]).unwrap();
    assert!(
        adopt(&mut tx, &foreign, &[("foreign", "entry1", "OLD/FX")])
            .await
            .is_err()
    );
    assert!(
        adopt(&mut tx, &first, &[("p1", "split", "OLD/SPLIT")])
            .await
            .is_err()
    );
    assert!(
        adopt(
            &mut tx,
            &pays.browse([ids[0], ids[2]]).unwrap(),
            &[success[0], ("foreign", "entry2", "OLD/FX")]
        )
        .await
        .is_err()
    );
    assert_eq!(first.cell(&mut tx, "move_id").await.unwrap(), Cell::Null);
    // Corrupt an imported draft's legal entity to exercise strict ownership independent of ACLs.
    tx.execute(
        "UPDATE account_payment SET company_id=$1 WHERE id=$2",
        &[&other_company, &ids[1]],
    )
    .await
    .unwrap();
    assert!(
        adopt(
            &mut tx,
            &pays.browse([ids[1]]).unwrap(),
            &[("p2", "entry2", "OLD/002")]
        )
        .await
        .is_err()
    );
    tx.execute(
        "UPDATE account_payment SET company_id=$1 WHERE id=$2",
        &[&company, &ids[1]],
    )
    .await
    .unwrap();
    assert_eq!(
        first
            .cell(&mut tx, "original_payment_evidence")
            .await
            .unwrap(),
        Cell::Null
    );
    adopt(&mut tx, &first, &success).await.unwrap();
    let audit = first.cell(&mut tx, "history_adoption").await.unwrap();
    let evidence = first
        .cell(&mut tx, "original_payment_evidence")
        .await
        .unwrap();
    assert!(
        matches!((&audit, evidence), (Cell::Json(original), Cell::Str(text))
        if erp_sdk::serde_json::from_str::<erp_sdk::serde_json::Value>(&text).unwrap() == **original)
    );
    adopt(&mut tx, &first, &success).await.unwrap();
    assert_eq!(
        first.cell(&mut tx, "history_adoption").await.unwrap(),
        audit
    );
    assert_eq!(
        first.cell(&mut tx, "payment_reference").await.unwrap(),
        Cell::Str("ORIGINAL-WIRE".into())
    );
    assert_eq!(
        first.cell(&mut tx, "name").await.unwrap(),
        Cell::Str("OLD/001".into())
    );
    assert_eq!(
        first.cell(&mut tx, "move_id").await.unwrap(),
        Cell::Id(mids[0])
    );
    assert_eq!(
        first.cell(&mut tx, "is_reconciled").await.unwrap(),
        Cell::Bool(false)
    );
    assert_eq!(
        first.cell(&mut tx, "is_matched").await.unwrap(),
        Cell::Bool(true)
    );
    assert_eq!(
        moves
            .browse([mids[0]])
            .unwrap()
            .cell(&mut tx, "origin_payment_id")
            .await
            .unwrap(),
        Cell::Id(ids[0])
    );
    assert!(
        adopt(&mut tx, &first, &[("p1", "entry1", "ALTERED")])
            .await
            .is_err()
    );
    assert!(
        first
            .write(
                &mut tx,
                RawVals::new().set_cell("memo", Cell::Str("Changed".into()))
            )
            .await
            .is_err()
    );
    assert!(
        first
            .write(
                &mut tx,
                RawVals::new().set_cell("history_adoption", Cell::Null)
            )
            .await
            .is_err()
    );
    let with_fee = pays.browse([ids[4]]).unwrap();
    assert!(
        adopt(&mut tx, &with_fee, &[("with_fee", "fee_entry", "FEE/001")])
            .await
            .is_err()
    );
    let fee_request = |adj: &str| {
        (
            vec!["historic.with_fee".to_owned()],
            vec!["historic.fee_entry".to_owned()],
            vec!["FEE/001".to_owned()],
            vec![adj.to_owned()],
        )
    };
    assert!(
        with_fee
            .call::<_, ()>(
                &mut tx,
                "action_adopt_posted_moves",
                fee_request("historic.unrelated")
            )
            .await
            .is_err()
    );
    for _ in 0..2 {
        with_fee
            .call::<_, ()>(
                &mut tx,
                "action_adopt_posted_moves",
                fee_request("historic.payment_fee"),
            )
            .await
            .unwrap();
    }
    assert!(
        adopt(&mut tx, &with_fee, &[("with_fee", "fee_entry", "FEE/001")])
            .await
            .is_err()
    );
    assert_eq!(balances(&mut tx).await, before);
    tx.commit().await.unwrap();
    drop(tx);
    let mut older = h.begin().await.unwrap();
    older
        .query("SELECT id FROM account_move WHERE id=$1", &[&mids[1]])
        .await
        .unwrap();
    let mut winner = h.begin().await.unwrap();
    let payment = winner
        .env()
        .with_company(company)
        .unwrap()
        .records("account.payment")
        .unwrap()
        .browse([ids[1]])
        .unwrap();
    adopt(&mut winner, &payment, &[("p2", "entry2", "OLD/002")])
        .await
        .unwrap();
    winner.commit().await.unwrap();
    drop(winner);
    let rival = older
        .env()
        .with_company(company)
        .unwrap()
        .records("account.payment")
        .unwrap()
        .browse([ids[3]])
        .unwrap();
    assert!(
        adopt(&mut older, &rival, &[("competing", "entry2", "OTHER")])
            .await
            .is_err()
    );
    older.rollback().await.unwrap();
    drop(older);
    let mut earlier_payment = h.begin().await.unwrap();
    earlier_payment
        .query("SELECT id FROM account_move WHERE id=$1", &[&mids[5]])
        .await
        .unwrap();
    let mut bank_winner = h.begin().await.unwrap();
    let bank_owner = bank_winner
        .env()
        .with_company(company)
        .unwrap()
        .records("account.bank.statement.line")
        .unwrap()
        .browse([bank_line])
        .unwrap();
    bank_owner
        .call::<_, ()>(
            &mut bank_winner,
            "action_adopt_posted_moves",
            (
                vec!["historic.statement".to_owned()],
                vec!["historic.bank_entry".to_owned()],
            ),
        )
        .await
        .unwrap();
    bank_winner.commit().await.unwrap();
    drop(bank_winner);
    let competing_payment = earlier_payment
        .env()
        .with_company(company)
        .unwrap()
        .records("account.payment")
        .unwrap()
        .browse([ids[3]])
        .unwrap();
    assert!(
        adopt(
            &mut earlier_payment,
            &competing_payment,
            &[("competing", "bank_entry", "RIVAL")]
        )
        .await
        .is_err(),
        "a payment and a bank statement cannot both own a journal through competing snapshots"
    );
    earlier_payment.rollback().await.unwrap();
    drop(earlier_payment);
    h.cleanup().await.unwrap();
}
