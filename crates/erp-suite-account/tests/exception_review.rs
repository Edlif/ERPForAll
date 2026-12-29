// SPDX-License-Identifier: MIT OR Apache-2.0
//! The review of an exception: who may decide, what a decision keeps, what it teaches the check,
//! and what opens from a finding.
#![recursion_limit = "256"]
#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

#[allow(dead_code, reason = "shared fixture of the exception suites")]
mod exception_fixture;
#[allow(dead_code, reason = "shared installation fixture")]
mod installed;
use erp_addon_base::ir_actions::{ActionId, get_bindings};
use erp_addon_base::server_action::{RunRequest, run_server_action};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};
use erp_sdk::{Command, ErrorKind, Orm, RealId, SUPERUSER_ID};
use exception_fixture::{
    MANY, PRICES, Shop, begin, events, facts, finding, history, install, leg, named, one, shop,
    sold,
};
use installed::{big_stack, policy_orm, rec, text, user, xml_id};

const DECISION: &str = "state reviewed_by note";

fn exceptions(tx: &Transaction, ids: &[i64]) -> Records {
    tx.env()
        .records("account.exception")
        .unwrap()
        .browse(ids.iter().copied())
        .unwrap()
}

async fn correct(tx: &mut Transaction, id: i64, note: Option<&str>) -> Result<()> {
    let note = note.map(str::to_owned);
    tx.savepoint(async |tx| {
        exceptions(tx, &[id])
            .call(tx, "action_mark_corrected", (note,))
            .await
    })
    .await
}

/// `method` with the answer of its prompt.
async fn answer(tx: &mut Transaction, id: i64, method: &'static str, note: &str) -> Result<()> {
    tx.savepoint(async |tx| {
        exceptions(tx, &[id])
            .call(tx, method, (note.to_owned(),))
            .await
    })
    .await
}

async fn reopen(tx: &mut Transaction, id: i64) -> Result<()> {
    tx.savepoint(async |tx| exceptions(tx, &[id]).call(tx, "action_reopen", ()).await)
        .await
}

/// What `method` opens, as the web client gets it.
async fn opened(tx: &mut Transaction, id: i64, method: &'static str) -> Result<Json> {
    let action: Value = tx
        .savepoint(async |tx| exceptions(tx, &[id]).call(tx, method, ()).await)
        .await?;
    let Value::Json(shown) = exceptions(tx, &[])
        .call(tx, "erp_normalize_action_result", (1_u64, action.clone()))
        .await?
    else {
        panic!("a web action envelope");
    };
    assert_eq!(shown["result"]["kind"], "current_window", "{shown}");
    let Value::Json(action) = action else {
        panic!("an action was expected, not {action:?}");
    };
    Ok(Json::clone(&action))
}

/// Runs the bound action `name` on `ids` and returns what it says.
async fn bulk(tx: &mut Transaction, name: &str, ids: &[i64]) -> Result<String> {
    let action = ActionId::new(xml_id(tx, "account_exceptions", name).await).unwrap();
    let ids: Vec<RealId> = ids.iter().map(|id| RealId::new(*id).unwrap()).collect();
    let result = tx
        .savepoint(async |tx| {
            let env = tx.env();
            let request = RunRequest::new(action, "account.exception", &ids);
            run_server_action(tx, &env, &request).await
        })
        .await?;
    let result = result.unwrap().into_value();
    assert_eq!(result["tag"], "display_notification");
    Ok(result["params"]["message"].as_str().unwrap().to_owned())
}

/// A user of `company` in an accounting group.
async fn person(tx: &mut Transaction, company: i64, group: &str, name: &str) -> i64 {
    let group = xml_id(tx, "account", group).await;
    user(tx, company, group, name).await
}

async fn entry(tx: &mut Transaction, s: &Shop) -> i64 {
    let legs = vec![leg(s.expense, None, "100"), leg(s.accrued, None, "-100")];
    one(tx, s, "entry", None, legs).await
}

#[test]
fn a_decision_is_kept_once_with_its_reviewer_and_its_note() {
    big_stack(decision_body);
}

async fn decision_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let accountant = person(&mut tx, s.company, "group_account_user", "accountant").await;
    let accrual = entry(&mut tx, &s).await;
    let id = finding(&mut tx, s.company, accrual, &[]).await;
    let config = s.settings.int().unwrap();
    tx.commit().await.unwrap();
    let orm = policy_orm(&db, &orm).await;
    let mut tx = begin(&orm, accountant).await;
    let who = accountant.to_string();
    let open_count = async |tx: &mut Transaction| {
        let settings = tx.env().records("account.exception.config").unwrap();
        let settings = settings.browse([config]).unwrap();
        let Cell::Str(card) = settings.cell(tx, "dashboard_card").await.unwrap() else {
            panic!("the settings have a card");
        };
        let card: Json = erp_sdk::serde_json::from_str(&card).unwrap();
        card["stats"][0]["count"].as_i64().unwrap()
    };
    assert_eq!(open_count(&mut tx).await, 1);

    correct(&mut tx, id, Some(" The price was corrected. "))
        .await
        .unwrap();
    let corrected = [["corrected", &who, "The price was corrected."]];
    assert_eq!(facts(&mut tx, &[accrual], DECISION).await, corrected);
    assert_ne!(
        exceptions(&tx, &[id])
            .cell(&mut tx, "reviewed_on")
            .await
            .unwrap(),
        Cell::Null
    );
    assert_eq!(
        exceptions(&tx, &[id]).cell(&mut tx, "state").await.unwrap(),
        text("corrected")
    );
    assert_eq!(open_count(&mut tx).await, 0);
    // a second click, and another decision, change nothing
    for refused in [
        correct(&mut tx, id, Some("Again")).await,
        answer(&mut tx, id, "action_no_action", "It is right.").await,
    ] {
        let refused = refused.unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::UserError);
        assert!(
            refused.message().contains("no longer waits for a review"),
            "{refused}"
        );
    }
    assert_eq!(facts(&mut tx, &[accrual], DECISION).await, corrected);
    assert_eq!(events(&mut tx, &[accrual]).await.len(), 1);

    // taken back: the note stays, the reviewer goes
    reopen(&mut tx, id).await.unwrap();
    assert_eq!(
        facts(&mut tx, &[accrual], "state reviewed_by reviewed_on note").await,
        [["open", "", "", "The price was corrected."]]
    );
    let refused = reopen(&mut tx, id).await.unwrap_err();
    assert!(refused.message().contains("already waits"), "{refused}");

    // "No action needed" says why; "Corrected" needs no note
    let silent = answer(&mut tx, id, "action_no_action", "  ")
        .await
        .unwrap_err();
    assert_eq!(silent.kind(), ErrorKind::Validation);
    answer(&mut tx, id, "action_no_action", "Paid for two years.")
        .await
        .unwrap();
    assert_eq!(
        facts(&mut tx, &[accrual], DECISION).await,
        [["valid", &who, "Paid for two years."]]
    );
    reopen(&mut tx, id).await.unwrap();
    correct(&mut tx, id, None).await.unwrap();

    // a note is possible at any time and leaves the decision alone
    let long = "x".repeat(2000);
    answer(&mut tx, id, "action_add_note", "Asked the buyer.")
        .await
        .unwrap();
    answer(&mut tx, id, "action_add_note", &long).await.unwrap();
    for (note, reason) in [
        (long.as_str(), "already"),
        ("", "Enter a note"),
        (&"é".repeat(2001), "2000"),
    ] {
        let refused = answer(&mut tx, id, "action_add_note", note)
            .await
            .unwrap_err();
        assert!(refused.message().contains(reason), "{refused}");
    }
    assert_eq!(
        facts(&mut tx, &[accrual], DECISION).await,
        [["corrected", &who, &long]]
    );
    let history: Vec<(String, i64, String)> = tx
        .query(
            "SELECT action::text, user_id::int8, COALESCE(note, '') \
             FROM account_exception_event WHERE exception_id = $1 ORDER BY id",
            &[&id],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    let expected = [
        ("corrected", "The price was corrected."),
        ("reopened", ""),
        ("no_action", "Paid for two years."),
        ("reopened", ""),
        ("corrected", ""),
        ("note", "Asked the buyer."),
        ("note", &long),
    ]
    .map(|(action, note)| (action.to_owned(), accountant, note.to_owned()));
    assert_eq!(history, expected);
    tx.rollback().await.unwrap();
}

#[test]
fn an_exception_that_was_closed_automatically_can_be_opened_again_once() {
    big_stack(closed_body);
}

async fn closed_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let accrual = entry(&mut tx, &s).await;
    let closed = ("state", "'closed'");
    let old = finding(&mut tx, s.company, accrual, &[closed]).await;
    let refused = correct(&mut tx, old, None).await.unwrap_err();
    assert!(
        refused.message().contains("no longer waits for a review"),
        "{refused}"
    );
    reopen(&mut tx, old).await.unwrap();
    assert_eq!(facts(&mut tx, &[accrual], "state").await, [["open"]]);
    // the check found the same again after it closed the first
    let older = finding(&mut tx, s.company, accrual, &[closed]).await;
    let refused = reopen(&mut tx, older).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::UserError);
    assert!(refused.message().contains("found again"), "{refused}");
    tx.rollback().await.unwrap();
}

#[test]
fn only_accounting_users_who_may_read_the_entry_review_it() {
    big_stack(access_body);
}

async fn access_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let elsewhere = shop(&mut tx, "Contoh Grosir").await;
    let reader = person(&mut tx, s.company, "group_account_readonly", "reader").await;
    let accountant = person(&mut tx, s.company, "group_account_user", "accountant").await;
    let outsider = person(
        &mut tx,
        elsewhere.company,
        "group_account_manager",
        "outsider",
    )
    .await;
    let entries = [entry(&mut tx, &s).await, entry(&mut tx, &s).await];
    let [shown, hidden] = entries;
    let related = shown.to_string();
    let duplicate = [
        ("signature", "'d:1'"),
        ("kind", "'duplicate'"),
        ("move_type", "'in_invoice'"),
        ("related_move_id", related.as_str()),
    ];
    let id = finding(&mut tx, s.company, shown, &duplicate).await;
    let secret = finding(&mut tx, s.company, hidden, &[]).await;
    // the second entry is confidential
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
    // an administrator offers one of the bound actions to the readers, who still decide nothing
    let action = xml_id(&mut tx, "account_exceptions", "action_mark_corrected").await;
    let readers = xml_id(&mut tx, "account", "group_account_readonly").await;
    tx.env()
        .records("ir.actions.server")
        .unwrap()
        .browse([action])
        .unwrap()
        .write(
            &mut tx,
            RawVals::new().set_commands("group_ids", [Command::link(rec(readers))]),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let orm = policy_orm(&db, &orm).await;

    for (person, exception) in [(reader, id), (outsider, id), (accountant, secret)] {
        let mut tx = begin(&orm, person).await;
        for refused in [
            correct(&mut tx, exception, None).await,
            answer(&mut tx, exception, "action_no_action", "It is right.").await,
            answer(&mut tx, exception, "action_add_note", "Seen.").await,
            reopen(&mut tx, exception).await,
        ] {
            assert_eq!(refused.unwrap_err().kind(), ErrorKind::Access);
        }
        for method in ["action_open_document", "action_open_related"] {
            let result = opened(&mut tx, exception, method).await;
            if person == reader {
                assert_eq!(result.unwrap()["res_id"], shown);
            } else {
                assert_eq!(result.unwrap_err().kind(), ErrorKind::Access);
            }
        }
        // and in the list
        for action in ["action_mark_corrected", "action_no_action_needed"] {
            let refused = bulk(&mut tx, action, &[id, secret]).await;
            if person != accountant {
                let kind = if person == reader {
                    ErrorKind::Access
                } else {
                    ErrorKind::UserError
                };
                assert_eq!(refused.unwrap_err().kind(), kind);
            }
        }
        let env = tx.env();
        let offered = get_bindings(&mut tx, &env, "account.exception")
            .await
            .unwrap();
        let expected = if person == reader { 1 } else { 2 };
        assert_eq!(offered.action().len(), expected);
        assert_eq!(
            facts(&mut tx, &[hidden], DECISION).await,
            [["open", "", ""]]
        );
        if person != accountant {
            assert_eq!(facts(&mut tx, &[shown], DECISION).await, [["open", "", ""]]);
            assert!(events(&mut tx, &entries).await.is_empty());
        }
        tx.rollback().await.unwrap();
    }
}

#[test]
fn many_exceptions_are_decided_at_once_and_the_answer_counts_them() {
    big_stack(bulk_body);
}

async fn bulk_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let accountant = person(&mut tx, s.company, "group_account_user", "accountant").await;
    let accrual = entry(&mut tx, &s).await;
    let mut ids = Vec::new();
    for (signature, state) in [
        ("'a:1'", "'open'"),
        ("'a:2'", "'open'"),
        ("'a:3'", "'valid'"),
        ("'a:4'", "'closed'"),
        ("'a:5'", "'open'"),
    ] {
        let extra = [("signature", signature), ("state", state)];
        ids.push(finding(&mut tx, s.company, accrual, &extra).await);
    }
    tx.commit().await.unwrap();
    let orm = policy_orm(&db, &orm).await;
    let mut tx = begin(&orm, accountant).await;
    assert_eq!(
        bulk(&mut tx, "action_mark_corrected", &ids[..4])
            .await
            .unwrap(),
        "2 exceptions marked as corrected. 2 skipped: only an exception to review can be decided."
    );
    assert_eq!(
        bulk(&mut tx, "action_no_action_needed", &ids)
            .await
            .unwrap(),
        "1 exception marked as no action needed. The same patterns will not be flagged again. \
         Reopen an exception to undo this. 4 skipped: only an exception to review can be decided."
    );
    let who = accountant.to_string();
    let decided = [
        ["corrected", &who, ""],
        ["corrected", &who, ""],
        ["valid", "", ""],
        ["closed", "", ""],
        ["valid", &who, ""],
    ];
    assert_eq!(facts(&mut tx, &[accrual], DECISION).await, decided);
    let told = [
        ("corrected".to_owned(), accountant),
        ("corrected".to_owned(), accountant),
        ("no_action".to_owned(), accountant),
    ];
    assert_eq!(events(&mut tx, &[accrual]).await, told);
    // sent once more, it finds nothing to decide
    for action in ["action_mark_corrected", "action_no_action_needed"] {
        let refused = bulk(&mut tx, action, &ids).await.unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::UserError);
    }
    assert_eq!(facts(&mut tx, &[accrual], DECISION).await, decided);
    assert_eq!(events(&mut tx, &[accrual]).await, told);
    tx.rollback().await.unwrap();
}

#[test]
fn two_reviewers_at_once_make_one_decision() {
    big_stack(twice_body);
}

async fn twice_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let accrual = entry(&mut tx, &s).await;
    let id = finding(&mut tx, s.company, accrual, &[]).await;
    tx.commit().await.unwrap();
    let mut slow = begin(&orm, SUPERUSER_ID.get()).await;
    assert_eq!(facts(&mut slow, &[accrual], "state").await, [["open"]]);
    let mut quick = begin(&orm, SUPERUSER_ID.get()).await;
    correct(&mut quick, id, None).await.unwrap();
    quick.commit().await.unwrap();
    // the request that lost is repeated by the server, and then refused
    let lost = correct(&mut slow, id, None).await.unwrap_err();
    assert_eq!(lost.kind(), ErrorKind::Concurrency, "{lost}");
    slow.rollback().await.unwrap();
    let mut again = begin(&orm, SUPERUSER_ID.get()).await;
    let refused = correct(&mut again, id, None).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::UserError);
    assert_eq!(events(&mut again, &[accrual]).await.len(), 1);
    again.rollback().await.unwrap();
}

/// Commits, and starts the next request of `user`.
async fn next(orm: &Orm, tx: &mut Transaction, user: i64) -> Transaction {
    tx.commit().await.unwrap();
    begin(orm, user).await
}

#[test]
fn no_action_needed_teaches_the_check_until_it_is_taken_back() {
    big_stack(learning_body);
}

async fn learning_body() {
    let (_db, orm) = install().await;
    let me = SUPERUSER_ID.get();
    let mut tx = begin(&orm, me).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let other = named(&mut tx, "res.partner", "Contoh Grosir").await;
    let courier = named(&mut tx, "res.partner", "Contoh Kurir").await;
    let product = named(&mut tx, "product.product", "Server rack").await;
    let price = |price: &str| vec![sold(Some(product), s.expense, "1", price)];
    history(&mut tx, &s, "in_invoice", Some(vendor), &MANY, price).await;
    // an unusual price, an unusual account and two deliveries on one day
    let dear = one(&mut tx, &s, "in_invoice", Some(vendor), price("400")).await;
    let moved = vec![sold(Some(product), s.other_expense, "1", "101")];
    let moved = one(&mut tx, &s, "in_invoice", Some(vendor), moved).await;
    let trip = vec![sold(None, s.other_expense, "1", "20")];
    one(&mut tx, &s, "in_invoice", Some(courier), trip.clone()).await;
    let second = one(&mut tx, &s, "in_invoice", Some(courier), trip.clone()).await;
    assert_eq!(s.check(&mut tx).await, 3);
    let mut ids = Vec::new();
    for (entry, kind) in [(dear, "amount"), (moved, "account"), (second, "duplicate")] {
        let found = facts(&mut tx, &[entry], "kind id").await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0][0], kind);
        ids.push(found[0][1].parse::<i64>().unwrap());
    }
    let mut tx = next(&orm, &mut tx, me).await;
    for id in &ids {
        answer(&mut tx, *id, "action_no_action", "As agreed.")
            .await
            .unwrap();
    }

    // the same price from another vendor, the same account, and two more deliveries
    let mut tx = next(&orm, &mut tx, me).await;
    let mut later = vec![one(&mut tx, &s, "in_invoice", Some(other), price("420")).await];
    let line = vec![sold(Some(product), s.other_expense, "1", "102")];
    later.push(one(&mut tx, &s, "in_invoice", Some(vendor), line).await);
    for _ in 0..2 {
        later.push(one(&mut tx, &s, "in_invoice", Some(courier), trip.clone()).await);
    }
    assert_eq!(s.check(&mut tx).await, 0);

    // taken back, it teaches nothing any more
    let mut tx = next(&orm, &mut tx, me).await;
    for id in &ids {
        reopen(&mut tx, *id).await.unwrap();
    }
    s.restart(&mut tx).await;
    s.check(&mut tx).await;
    let mut kinds = facts(&mut tx, &later, "kind").await.concat();
    kinds.sort();
    kinds.dedup();
    assert_eq!(kinds, ["account", "amount", "duplicate"]);
    tx.rollback().await.unwrap();
}

#[test]
fn a_finding_opens_its_documents_and_the_items_it_was_compared_with() {
    big_stack(open_body);
}

async fn open_body() {
    let (_db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let vendor = named(&mut tx, "res.partner", "Contoh Supplier").await;
    let other = named(&mut tx, "res.partner", "Contoh Grosir").await;
    let landlord = named(&mut tx, "res.partner", "Contoh Properti").await;
    let product = named(&mut tx, "product.product", "Server rack").await;
    let price = |price: &str| vec![sold(Some(product), s.expense, "1", price)];
    let rent = |price: &str| vec![sold(None, s.expense, "1", price)];
    let wages = |amount: &str| {
        vec![
            leg(s.other_expense, None, amount),
            leg(s.accrued, None, &format!("-{amount}")),
        ]
    };
    history(&mut tx, &s, "in_invoice", Some(vendor), &PRICES, price).await;
    history(&mut tx, &s, "in_invoice", Some(landlord), &PRICES, rent).await;
    history(&mut tx, &s, "entry", None, &PRICES, wages).await;
    // what is not compared: the same lines on the side of the customers, and the other side of an
    // account
    let back = |_: &str| {
        vec![
            leg(s.accrued, None, "100"),
            leg(s.other_expense, None, "-100"),
        ]
    };
    history(&mut tx, &s, "entry", None, &["100"], back).await;
    for partner in [vendor, landlord] {
        one(&mut tx, &s, "out_invoice", Some(partner), price("100")).await;
        one(&mut tx, &s, "out_invoice", Some(partner), rent("100")).await;
    }
    let mut found = Vec::new();
    for (kind, partner, lines, basis, account) in [
        (
            "in_invoice",
            Some(vendor),
            price("1000"),
            "partner_product",
            None,
        ),
        ("in_invoice", Some(other), price("5000"), "product", None),
        ("in_invoice", Some(landlord), rent("1000"), "partner", None),
        ("entry", None, wages("1000"), "journal", None),
        (
            "in_invoice",
            Some(other),
            vec![sold(Some(product), s.accrued, "1", "101")],
            "product",
            Some(s.expense),
        ),
        (
            "in_invoice",
            Some(landlord),
            vec![sold(None, s.accrued, "1", "101")],
            "partner",
            Some(s.expense),
        ),
    ] {
        let document = one(&mut tx, &s, kind, partner, lines).await;
        assert_eq!(s.check(&mut tx).await, 1, "{basis}");
        let expected = account.map_or(String::new(), |id: i64| id.to_string());
        let facts = facts(
            &mut tx,
            &[document],
            "basis_level expected_account_id id basis_count",
        )
        .await
        .remove(0);
        assert_eq!(facts[..2], [basis.to_owned(), expected]);
        found.push((
            document,
            facts[2].parse::<i64>().unwrap(),
            facts[3].parse::<usize>().unwrap(),
        ));
    }
    let invoice = xml_id(&mut tx, "account", "view_invoice_form").await;
    let journal = xml_id(&mut tx, "account", "view_move_form").await;
    for (n, (document, id, count)) in found.iter().enumerate() {
        let form = if n == 3 { journal } else { invoice };
        let action = opened(&mut tx, *id, "action_open_document").await.unwrap();
        assert_eq!(action["res_id"], *document);
        assert_eq!(action["views"], json!([[form, "form"]]));

        // the items it was compared with and its own
        let action = opened(&mut tx, *id, "action_open_similar").await.unwrap();
        assert_eq!(action["res_model"], "account.move.line");
        let grouped = if n < 4 { json!(null) } else { json!(true) };
        assert_eq!(action["context"]["search_default_groupby_account"], grouped);
        let domain = Domain::from_json(&action["domain"]).unwrap();
        let items = s
            .entries(&tx, &[])
            .env()
            .records("account.move.line")
            .unwrap()
            .search(&mut tx, &domain)
            .await
            .unwrap();
        let documents = items.cells(&mut tx, "move_id").await.unwrap();
        assert!(documents.contains(&Cell::Id(*document)), "{n}");
        // the second one is listed with the unusual price before it, which was not compared
        let more = if n == 1 { 2 } else { 1 };
        assert_eq!(items.len(), count + more, "{n}");
    }
    let refused = opened(&mut tx, found[0].1, "action_open_related")
        .await
        .unwrap_err();
    assert!(refused.message().contains("no other document"), "{refused}");

    let copy = one(&mut tx, &s, "in_invoice", Some(landlord), rent("7")).await;
    let original = copy.to_string();
    let duplicate = [
        ("kind", "'duplicate'"),
        ("related_move_id", original.as_str()),
    ];
    let id = finding(&mut tx, s.company, found[3].0, &duplicate).await;
    let action = opened(&mut tx, id, "action_open_related").await.unwrap();
    assert_eq!(action["res_id"], copy);
    assert_eq!(action["views"], json!([[invoice, "form"]]));
    let refused = opened(&mut tx, id, "action_open_similar")
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::UserError);
    tx.rollback().await.unwrap();
}
