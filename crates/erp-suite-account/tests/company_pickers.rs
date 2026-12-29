// SPDX-License-Identifier: MIT OR Apache-2.0
//! The company check of a save as the form descriptions publish it (`company_rule`), and what the search a picker
//! builds from it offers a user of several companies.
#![allow(clippy::unwrap_used, clippy::panic, reason = "integration assertions")]
#[allow(dead_code, reason = "shared installation fixture")]
mod installed;

use erp_addon_web::metadata_test_support::test_get_views;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};
use erp_sdk::web::{Spec, WebNameSearch};
use erp_sdk::{Command, Domain, SUPERUSER_ID, UserId, ValueMap, domain::Operator};
use installed::{big_stack, company, install, journal, periods, policy_orm, rec, text, xml_id};

/// The described fields of the default form of `model`.
async fn fields(env: &Env, tx: &mut Transaction, model: &str) -> Json {
    let views = vec![Value::list([Value::False, Value::str("form")])];
    let described = test_get_views(env, tx, model, views, 32 * 1024 * 1024)
        .await
        .unwrap();
    json!(described)["fields"][model].take()
}

/// The search domain a picker with `rule` sends for a record of `company` (`companyDomain` in
/// `addons/web/static/src/client/field-relations.ts`).
fn picker(rule: &Json, company: i64) -> Json {
    let parents = rule["parents"].as_bool().unwrap();
    match (rule["field"].as_str().unwrap(), parents) {
        ("company_id", true) => {
            json!([
                "|",
                ["company_id", "=", false],
                ["company_id", "parent_of", company]
            ])
        }
        ("company_id", false) => {
            json!([
                "|",
                ["company_id", "=", false],
                ["company_id", "=", company]
            ])
        }
        ("company_ids", true) => json!([["company_ids", "parent_of", company]]),
        ("company_ids", false) => json!([["company_ids", "in", [company]]]),
        (field, _) => panic!("unknown company field {field}"),
    }
}

/// The records of `model` the picker offers for `name`, sorted.
async fn hits(env: &Env, tx: &mut Transaction, model: &str, name: &str, domain: Json) -> Vec<i64> {
    let search = WebNameSearch {
        name: name.into(),
        specification: Spec::new().field("display_name"),
        domain: Domain::from_json(&domain).unwrap(),
        operator: Operator::ILike,
        limit: Some(8),
    };
    let records = env.records(model).unwrap();
    let rows = records.web_name_search(tx, search).await.unwrap();
    let mut ids: Vec<i64> = rows
        .iter()
        .map(|row| match row.dict().unwrap().get("id") {
            Ok(Value::Int(id)) => id,
            other => panic!("{other:?}"),
        })
        .collect();
    ids.sort_unstable();
    ids
}

async fn offered(env: &Env, tx: &mut Transaction, name: &str, domain: Json) -> Vec<i64> {
    hits(env, tx, "account.account", name, domain).await
}

async fn supplies(tx: &mut Transaction, company: i64, code: &str) -> i64 {
    let accounts = tx.env().with_company(company).unwrap();
    let vals = RawVals::new()
        .set_cell("name", text("Supplies"))
        .set_cell("code", text(code))
        .set_cell("account_type", text("expense"));
    let accounts = accounts.records("account.account").unwrap();
    accounts.create(tx, vec![vals]).await.unwrap().ids()[0]
}

fn active(env: &Env, companies: &[i64]) -> Env {
    let companies = Value::list(companies.iter().copied().map(Value::Int));
    env.with_context([("allowed_company_ids", companies)])
}

#[test]
fn account_pickers_offer_what_the_company_check_accepts() {
    big_stack(|| async {
        let (db, orm) = install("account").await;
        let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
            .await
            .unwrap();
        let main = xml_id(&mut tx, "base", "main_company").await;
        let other = company(&mut tx, main, "Other").await;
        let vals = RawVals::new()
            .set_cell("name", text("Branch"))
            .set_cell("parent_id", Cell::Id(main));
        let branch = tx.env().records("res.company").unwrap();
        let branch = branch.create(&mut tx, vec![vals]).await.unwrap().ids()[0];
        let own = supplies(&mut tx, main, "690001").await;
        let of_branch = supplies(&mut tx, branch, "690002").await;
        let foreign = supplies(&mut tx, other, "690001").await;
        // an account that two companies share
        let shared = supplies(&mut tx, main, "690003").await;
        let accounts = tx.env().with_company(other).unwrap();
        let accounts = accounts.records("account.account").unwrap();
        let account = accounts.browse([shared]).unwrap();
        for vals in [
            RawVals::new().set_commands("company_ids", [Command::link(rec(other))]),
            RawVals::new().set_cell("code", text("690003")),
        ] {
            account.write(&mut tx, vals).await.unwrap();
        }
        let entries = journal(&mut tx, main, "PCK").await;
        let manager = xml_id(&mut tx, "account", "group_account_manager").await;
        let accountant = installed::user(&mut tx, main, manager, "accountant").await;
        let internal = xml_id(&mut tx, "base", "group_user").await;
        let budgets = xml_id(&mut tx, "account", "group_budget_avc").await;
        tx.execute(
            "INSERT INTO res_groups_implied_rel(gid,hid) VALUES ($1,$2) ON CONFLICT DO NOTHING",
            &[&internal, &budgets],
        )
        .await
        .unwrap();
        let users = tx.env().records("res.users").unwrap();
        let more = [Command::link(rec(branch)), Command::link(rec(other))];
        users
            .browse([accountant])
            .unwrap()
            .write(&mut tx, RawVals::new().set_commands("company_ids", more))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        periods(&orm, main).await;

        let policy = policy_orm(&db, &orm).await;
        let user = UserId::new(accountant).unwrap();
        let mut tx = policy.begin(user).await.unwrap();
        let all = active(&tx.env(), &[main, branch, other]);
        let accounts = json!({"field": "company_ids", "parents": true, "current": false});
        for (document, inverse, model) in [
            ("account.move", "move_id", "account.move.line"),
            ("account.budget", "budget_id", "account.budget.line"),
        ] {
            let line = fields(&all, &mut tx, model).await;
            let rule = &line["account_id"]["company_rule"];
            assert_eq!(*rule, accounts, "{model}");
            // no node of the line forms shows the company, and the client reads it from the described fields
            assert_eq!(line["company_id"]["relation"], "res.company", "{model}");
            // a line that is not saved yet gets it from the document, as the client sends that one
            let header = fields(&all, &mut tx, document).await;
            assert_eq!(header["company_id"]["relation"], "res.company");
            let header = ValueMap::from_iter([
                ("id".to_owned(), Value::False),
                ("company_id".to_owned(), Value::Int(other)),
            ]);
            let draft = ValueMap::from_iter([(inverse.to_owned(), Value::Map(Arc::new(header)))]);
            let company = Spec::new().field("company_id");
            let lines = all.records(model).unwrap();
            let answer = lines.onchange(&mut tx, draft, Vec::new(), company).await;
            let answer = answer.unwrap().dict().unwrap().get("value").unwrap();
            let company = answer.dict().unwrap().get("company_id").unwrap();
            assert_eq!(company, Value::Int(other), "{model}");

            // without the rule the picker lists the accounts of every active company
            assert_eq!(
                offered(&all, &mut tx, "Supplies", json!([])).await,
                [own, of_branch, foreign, shared]
            );
            for (company, expected) in [
                (main, vec![own, shared]),
                (branch, vec![own, of_branch, shared]),
                (other, vec![foreign, shared]),
            ] {
                let domain = picker(rule, company);
                let mut order = vec![company];
                order.extend(
                    [main, branch, other]
                        .into_iter()
                        .filter(|id| *id != company),
                );
                let env = active(&all, &order);
                let found = offered(&env, &mut tx, "Supplies", domain).await;
                assert_eq!(found, expected, "{model} of company {company}");
            }
        }
        // the document's company first: its accounts are found by their code
        let first = active(&all, &[other, main, branch]);
        let domain = picker(&accounts, other);
        let found = offered(&first, &mut tx, "690001", domain).await;
        assert_eq!(found, [foreign]);

        // a user who works in the branch alone still finds the accounts of its parent company
        let alone = active(&all, &[branch]);
        let domain = picker(&accounts, branch);
        let found = offered(&alone, &mut tx, "Supplies", domain).await;
        assert_eq!(found, [own, of_branch, shared]);
        // `parent_of` starts at a company the user works in: the client leaves the rule out for another one, because
        // this search would hide accounts that a save accepts
        let domain = picker(&accounts, main);
        let found = offered(&alone, &mut tx, "Supplies", domain).await;
        assert_eq!(found, Vec::<i64>::new());

        // a user has several companies too, and is found from any company: `in` reads the links as they are
        let people = json!({"field": "company_ids", "parents": false, "current": false});
        let found = hits(
            &alone,
            &mut tx,
            "res.users",
            "accountant",
            picker(&people, main),
        );
        assert_eq!(found.await, [accountant]);

        // the check of the save stays the authority
        let entry = async |tx: &mut Transaction, account: i64| {
            let line = |debit, credit| {
                Command::create(
                    RawVals::new()
                        .set_cell("name", text("Paper"))
                        .set_cell("account_id", Cell::Id(account))
                        .set_cell("debit", Cell::Decimal(Decimal::from(debit)))
                        .set_cell("credit", Cell::Decimal(Decimal::from(credit))),
                )
            };
            let vals = RawVals::new()
                .set_cell("journal_id", Cell::Id(entries))
                .set_cell("company_id", Cell::Id(main))
                .set_cell("date", Cell::Date(Date::from_ymd(2024, 2, 1).unwrap()))
                .set_commands("line_ids", [line(5, 0), line(0, 5)]);
            let moves = all.records("account.move").unwrap();
            tx.savepoint(async move |tx| moves.create(tx, vec![vals]).await.map(|_| ()))
                .await
        };
        let vals = RawVals::new()
            .set_cell("name", text("Supplies"))
            .set_cell("company_id", Cell::Id(main))
            .set_cell("date_from", Cell::Date(Date::from_ymd(2024, 1, 1).unwrap()))
            .set_cell("date_to", Cell::Date(Date::from_ymd(2024, 12, 31).unwrap()));
        let budgets = all.records("account.budget").unwrap();
        let budget = budgets.create(&mut tx, vec![vals]).await;
        let budget = budget.unwrap().ids()[0];
        let budgeted = async |tx: &mut Transaction, account: i64| {
            let vals = RawVals::new()
                .set_cell("budget_id", Cell::Id(budget))
                .set_cell("name", text("Paper"))
                .set_cell("account_id", Cell::Id(account));
            let lines = all.records("account.budget.line").unwrap();
            tx.savepoint(async move |tx| lines.create(tx, vec![vals]).await.map(|_| ()))
                .await
        };
        // the same saves twice, as after an interrupted request
        for _ in 0..2 {
            entry(&mut tx, own).await.unwrap();
            budgeted(&mut tx, own).await.unwrap();
            for refused in [
                entry(&mut tx, foreign).await.unwrap_err(),
                budgeted(&mut tx, foreign).await.unwrap_err(),
            ] {
                assert!(
                    refused.message().contains("different companies"),
                    "{refused}"
                );
            }
        }
        tx.rollback().await.unwrap();
    });
}

#[test]
fn a_picker_that_the_check_does_not_bind_to_the_record_says_so() {
    big_stack(|| async {
        let (db, orm) = install("account").await;
        let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
            .await
            .unwrap();
        let main = xml_id(&mut tx, "base", "main_company").await;
        let manager = xml_id(&mut tx, "account", "group_account_manager").await;
        let accountant = installed::user(&mut tx, main, manager, "accountant").await;
        // an administrator keeps the company of a budget account group from the accountants
        tx.execute(
            "WITH hidden AS (INSERT INTO ir_field_access(field_id, mode) SELECT id, 'extend' \
             FROM ir_model_fields WHERE model = 'account.budget.account.group' AND \
             name = 'company_id' RETURNING id) \
             INSERT INTO ir_field_access_group_rel(access_id, group_id) \
             SELECT hidden.id, data.res_id FROM hidden, ir_model_data data \
             WHERE data.module = 'base' AND data.name = 'group_system'",
            &[],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let policy = policy_orm(&db, &orm).await;
        let user = UserId::new(accountant).unwrap();
        let mut tx = policy.begin(user).await.unwrap();
        let env = tx.env();
        let journals = json!({"field": "company_id", "parents": true, "current": false});
        let entry = fields(&env, &mut tx, "account.move").await;
        assert_eq!(entry["journal_id"]["company_rule"], journals);
        // the company of a batch and of a bank line is the one of the journal: another journal moves
        // the record, so nothing binds that choice; the other choices follow the journal's company
        let batch = fields(&env, &mut tx, "account.batch.payment").await;
        assert_eq!(batch["journal_id"]["company_rule"], Json::Null);
        let bank = fields(&env, &mut tx, "account.bank.statement.line").await;
        assert_eq!(bank["journal_id"]["company_rule"], Json::Null);
        assert_ne!(bank["partner_id"]["company_rule"], Json::Null);
        // an account lists its companies: there is no one company to compare with
        let account = fields(&env, &mut tx, "account.account").await;
        assert_eq!(account["tax_ids"]["company_rule"], Json::Null);
        // a value per company is compared with the current company
        let partner = fields(&env, &mut tx, "res.partner").await;
        assert_eq!(
            partner["property_account_payable_id"]["company_rule"],
            json!({"field": "company_ids", "parents": true, "current": true})
        );
        // the form moves a contact to the company of the parent it chooses
        assert_ne!(partner["parent_id"], Json::Null);
        assert_eq!(partner["parent_id"]["company_rule"], Json::Null);
        // a search over a company field the user may not read would be refused, so no rule names it,
        // and a form does not read that field of its own record either
        let line = fields(&env, &mut tx, "account.budget.line").await;
        assert_eq!(line["account_group_id"]["company_rule"], Json::Null);
        assert_ne!(line["account_id"]["company_rule"], Json::Null);
        let group = fields(&env, &mut tx, "account.budget.account.group").await;
        assert_ne!(group["account_ids"]["company_rule"], Json::Null);
        assert_eq!(group["company_id"], Json::Null);
        // a link that is not checked has no rule
        assert_eq!(partner["country_id"]["company_rule"], Json::Null);
        tx.rollback().await.unwrap();
    });
}
