// SPDX-License-Identifier: MIT OR Apache-2.0
//! Location pickers of a company with a branch. A location is read by the users of its own company, while a branch may
//! link the locations of its parent company: a picker keeps those as long as both companies are active.

use erp_orm::web::{Spec, WebNameSearch};
use erp_orm::{Env, UserId};
use erp_sdk::domain::{Domain, Operator};
use erp_sdk::serde_json::{Value as Json, json};

use super::*;

fn active(env: &Env, companies: &[i64]) -> Env {
    let companies = Value::list(companies.iter().copied().map(Value::Int));
    env.with_context([("allowed_company_ids", companies)])
}

async fn shelves(env: &Env, tx: &mut Transaction, domain: Json) -> Vec<i64> {
    let search = WebNameSearch {
        name: "Shelf".into(),
        specification: Spec::new().field("display_name"),
        domain: Domain::from_json(&domain).unwrap(),
        operator: Operator::ILike,
        limit: Some(8),
    };
    let locations = env.records("stock.location").unwrap();
    let rows = locations.web_name_search(tx, search).await.unwrap();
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

#[test]
fn a_branch_keeps_the_locations_of_its_parent_company_in_the_picker() {
    run(async {
        let (db, orm) = cloned_sales(true).await;
        let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
            .await
            .unwrap();
        admin(&mut tx).await;
        let main = xmlid(&mut tx, "base", "main_company").await;
        advanced_routes(&mut tx, main).await;
        let companies = tx.env().records("res.company").unwrap();
        let currency = many2one(&mut tx, &companies.browse([main]).unwrap(), "currency_id").await;
        let company = |name: &str| {
            RawVals::new()
                .set_cell("name", Cell::Str(name.into()))
                .set_cell("currency_id", Cell::Id(currency.unwrap()))
        };
        let vals = vec![
            company("Branch").set_cell("parent_id", Cell::Id(main)),
            company("Other"),
        ];
        let created = companies.create(&mut tx, vals).await.unwrap().ids();
        let (branch, other) = (created[0], created[1]);
        let shelf = |owner: Cell| {
            RawVals::new()
                .set_cell("name", Cell::Str("Shelf".into()))
                .set_cell("usage", Cell::Str("internal".into()))
                .set_cell("company_id", owner)
        };
        let owners = [
            Cell::Id(main),
            Cell::Id(branch),
            Cell::Id(other),
            Cell::Null,
        ];
        let locations = tx.env().records("stock.location").unwrap();
        let created = locations
            .create(&mut tx, owners.map(shelf).to_vec())
            .await
            .unwrap()
            .ids();
        let (of_main, of_branch, of_other, shared) =
            (created[0], created[1], created[2], created[3]);
        let keeper = user(&mut tx, "keeper", "group_sale_salesman").await;
        let manager = xmlid(&mut tx, "stock", "group_stock_manager").await;
        let users = tx.env().records("res.users").unwrap();
        let rights = RawVals::new()
            .set_commands(
                "company_ids",
                [Command::link(id(branch)), Command::link(id(other))],
            )
            .set_commands("group_ids", [Command::link(id(manager))]);
        users
            .browse([keeper])
            .unwrap()
            .write(&mut tx, rights)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        let policy = policy_orm(&db, &orm).await;
        let mut tx = policy.begin(UserId::new(keeper).unwrap()).await.unwrap();
        let env = active(&tx.env(), &[branch, main, other]);
        let parents = json!({"field": "company_id", "parents": true, "current": false});
        for (model, field, rule) in [
            ("stock.location", "location_id", &parents),
            ("stock.scrap", "location_id", &parents),
            // the operation type decides the company of a transfer: every type stays a choice
            ("stock.picking", "picking_type_id", &Json::Null),
        ] {
            let views = vec![Value::list([Value::False, Value::str("form")])];
            let described = erp_addon_web::metadata_test_support::test_get_views(
                &env,
                &mut tx,
                model,
                views,
                32 * 1024 * 1024,
            )
            .await
            .unwrap();
            let described = &json!(described)["fields"][model][field];
            assert_ne!(*described, Json::Null, "{model}.{field}");
            assert_eq!(described["company_rule"], *rule, "{model}.{field}");
        }
        // what the web client sends for a document of the branch: its company first, the others kept
        let domain = json!([
            "|",
            ["company_id", "=", false],
            ["company_id", "parent_of", branch]
        ]);
        let found = shelves(&env, &mut tx, domain.clone()).await;
        assert_eq!(found, [of_main, of_branch, shared]);
        // with the branch alone active the parent company's location would be missing
        let alone = active(&env, &[branch]);
        assert_eq!(shelves(&alone, &mut tx, domain).await, [of_branch, shared]);
        // and a document of the parent company is not offered the branch's
        let domain = json!([
            "|",
            ["company_id", "=", false],
            ["company_id", "parent_of", main]
        ]);
        let first = active(&env, &[main, branch, other]);
        assert_eq!(shelves(&first, &mut tx, domain).await, [of_main, shared]);

        // the save agrees: a location of the branch may be inside one of the parent company
        let inside = async |tx: &mut Transaction, parent: i64| {
            let vals = shelf(Cell::Id(branch)).set_cell("location_id", Cell::Id(parent));
            let locations = env.records("stock.location").unwrap();
            tx.savepoint(async move |tx| locations.create(tx, vec![vals]).await.map(|_| ()))
                .await
        };
        inside(&mut tx, of_main).await.unwrap();
        let refused = inside(&mut tx, of_other).await.unwrap_err();
        assert!(
            refused.message().contains("different companies"),
            "{refused}"
        );
        tx.rollback().await.unwrap();
    });
}
