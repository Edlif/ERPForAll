// SPDX-License-Identifier: MIT OR Apache-2.0
//! Transfer disposition through the check form and shared approval receipt.
use super::*;
use erp_addon_base::ir_config_setting::{read_values, write_values};
use erp_fields::RecId;
use erp_orm::Command;
use erp_sdk::{
    serde_json::json,
    views::wire::{SettingsScope, WireId},
};

async fn reviews(tx: &mut Transaction, company: i64, enabled: bool) {
    let key = "approvals.quality_releases";
    let env = tx.env().with_company(company).unwrap();
    let scope = || SettingsScope::Company {
        company_id: WireId::try_from(u64::try_from(company).unwrap()).unwrap(),
    };
    let current = read_values(&env, tx, scope(), vec![key.into()])
        .await
        .unwrap();
    write_values(
        &env,
        tx,
        scope(),
        json!(current)["revision"].as_str().unwrap().to_owned(),
        vec![(key.into(), Value::Bool(enabled))],
    )
    .await
    .unwrap();
}

async fn manager(tx: &mut Transaction, company: i64, login: &str) -> UserId {
    let group = xid(tx, "stock", "group_stock_manager").await;
    let id = create(
        tx,
        "res.users",
        RawVals::new()
            .set_cell("name", Cell::Str(login.into()))
            .set_cell("login", Cell::Str(login.into()))
            .set_cell("company_id", Cell::Id(company))
            .set_commands(
                "company_ids",
                [Command::link(RecId::from_real(company).unwrap())],
            )
            .set_commands(
                "group_ids",
                [Command::link(RecId::from_real(group).unwrap())],
            ),
    )
    .await
    .int()
    .unwrap();
    UserId::new(id).unwrap()
}

fn check(tx: &Transaction, id: i64) -> Records {
    tx.env()
        .records("quality.check")
        .unwrap()
        .browse([id])
        .unwrap()
}

fn for_cycle(record: &Records, request: i64) -> Records {
    record.with_context([("release_cycle", Value::str(request.to_string()))])
}

async fn failure(tx: &mut Transaction, company: i64, item: i64) -> (Records, Records) {
    let receipt = confirmed_receipt(tx, company, item, 5).await;
    let inspection = create(
        tx,
        "quality.check",
        RawVals::new()
            .set_cell("title", Cell::Str("Damaged outer packaging".into()))
            .set_cell("picking_id", Cell::Id(receipt.int().unwrap()))
            .set_cell("product_id", Cell::Id(item))
            .set_cell("company_id", Cell::Id(company)),
    )
    .await;
    inspection.call::<_, ()>(tx, "do_fail", ()).await.unwrap();
    inspection.write(tx, correction("Repacked")).await.unwrap();
    (receipt, inspection)
}

fn correction(note: &str) -> RawVals {
    RawVals::new().set_cell("release_note", Cell::Str(note.into()))
}

async fn pending(tx: &mut Transaction, doc: i64) -> Records {
    let rows=tx.query("SELECT id,payload FROM ir_approval_request WHERE target_model='quality.check' AND document_id=$1 AND state='pending'", &[&doc]).await.unwrap();
    assert_eq!(rows.len(), 1);
    let id: i64 = rows[0].get(0);
    let digest: String = rows[0].get(1);
    tx.env()
        .records("approval.request.view")
        .unwrap()
        .browse([id])
        .unwrap()
        .with_context([
            ("approval_step", Value::Int(1)),
            ("approval_digest", Value::str(&digest)),
        ])
}

#[test]
fn quality_transfer_review_protects_each_cycle_on_both_screens() {
    common::run(|| async {
        let (db, initial) = installed(&["quality_control", "approvals"], false).await;
        let mut setup = erp_testkit::begin_audited_fixture(&initial, SUPERUSER_ID)
            .await
            .unwrap();
        let company = xid(&mut setup, "base", "main_company").await;
        let clerk = warehouse_user(&mut setup, company).await;
        let inspector = manager(&mut setup, company, "quality-inspector").await;
        let supervisor = manager(&mut setup, company, "quality-manager").await;
        let reviewer = manager(&mut setup, company, "quality-reviewer").await;
        let item = product(&mut setup, "Packaged product", "QC-REVIEW").await;
        reviews(&mut setup, company, true).await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &initial).await;
        let mut tx = orm.begin(inspector).await.unwrap();
        let (receipt, doc) = failure(&mut tx, company, item).await;
        let transfer = receipt.int().unwrap();
        let id = doc.int().unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = orm.begin(supervisor).await.unwrap();
        let doc = check(&tx, id);
        for _ in 0..2 {
            doc.call::<_, ()>(&mut tx, "action_release_hold", ())
                .await
                .unwrap();
            assert_eq!(doc.cell(&mut tx, "released_at").await.unwrap(), Cell::Null);
        }
        let cycle = pending(&mut tx, id).await.int().unwrap();
        assert_eq!(state(&mut tx, &doc, "release_status").await, "pending");
        assert_eq!(
            state(&mut tx, &doc, "release_cycle").await,
            cycle.to_string()
        );
        assert_eq!(
            doc.cell(&mut tx, "can_review_release").await.unwrap(),
            Cell::Bool(false)
        );
        for vals in [
            correction("Different"),
            RawVals::new().set_cell("released_by", Cell::Id(supervisor.get())),
            RawVals::new().set_cell("measure", Cell::Decimal(7.into())),
        ] {
            assert!(
                tx.savepoint(async |tx| doc.write(tx, vals).await)
                    .await
                    .is_err()
            );
        }
        assert!(
            refusal(&mut tx, &for_cycle(&doc, cycle), "action_approve_release")
                .await
                .contains("own request")
        );
        let receipt = tx
            .env()
            .records("stock.picking")
            .unwrap()
            .browse([transfer])
            .unwrap();
        let refusal = refusal(&mut tx, &receipt, "button_validate").await;
        assert!(refusal.contains("quality hold"), "{refusal}");
        assert_eq!(on_hand(&mut tx, item).await, Decimal::ZERO);
        tx.commit().await.unwrap();
        drop(tx);

        for user in [inspector, clerk] {
            let mut tx = orm.begin(user).await.unwrap();
            let doc = check(&tx, id);
            assert!(
                for_cycle(&doc, cycle)
                    .call::<_, ()>(&mut tx, "action_approve_release", ())
                    .await
                    .is_err()
            );
            let request = pending(&mut tx, id).await;
            assert!(
                request
                    .call::<_, ()>(&mut tx, "action_approve", ())
                    .await
                    .is_err()
            );
            if user == clerk {
                assert!(
                    doc.call::<_, Value>(&mut tx, "action_approval_history", ())
                        .await
                        .is_err()
                );
                assert_eq!(
                    doc.cell(&mut tx, "release_cycle").await.unwrap(),
                    Cell::Null
                );
            }
            tx.rollback().await.unwrap();
        }
        let mut tx = orm.begin(reviewer).await.unwrap();
        let first = pending(&mut tx, id).await;
        let Value::Map(open) = first
            .call::<_, Value>(&mut tx, "action_open_document", ())
            .await
            .unwrap()
        else {
            panic!("The inbox must open the inspection");
        };
        assert_eq!(open.get("res_model"), Some(&Value::str("quality.check")));
        assert_eq!(open.get("res_id"), Some(&Value::Int(id)));
        let doc = check(&tx, id);
        assert_eq!(state(&mut tx, &doc, "release_note").await, "Repacked");
        first
            .call::<_, ()>(
                &mut tx,
                "action_deny_document",
                ("Missing secondary inspection".to_owned(),),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = orm.begin(supervisor).await.unwrap();
        let doc = check(&tx, id);
        assert_eq!(state(&mut tx, &doc, "release_status").await, "denied");
        assert!(
            doc.call::<_, ()>(&mut tx, "action_release_hold", ())
                .await
                .is_err()
        );
        doc.write(&mut tx, correction("Repacked and reinspected"))
            .await
            .unwrap();
        doc.call::<_, ()>(&mut tx, "action_release_hold", ())
            .await
            .unwrap();
        let second = pending(&mut tx, id).await.int().unwrap();
        assert_ne!(second, cycle);
        for_cycle(&doc, second)
            .call::<_, ()>(&mut tx, "action_withdraw_release", ())
            .await
            .unwrap();
        assert_eq!(state(&mut tx, &doc, "release_status").await, "cancelled");
        doc.write(
            &mut tx,
            correction("Repacked and verified against receiving sheet"),
        )
        .await
        .unwrap();
        doc.call::<_, ()>(&mut tx, "action_release_hold", ())
            .await
            .unwrap();
        let third = pending(&mut tx, id).await.int().unwrap();
        assert!(
            for_cycle(&doc, second)
                .call::<_, ()>(&mut tx, "action_withdraw_release", ())
                .await
                .is_err()
        );
        tx.commit().await.unwrap();
        drop(tx);

        let mut setup = erp_testkit::begin_audited_fixture(&initial, SUPERUSER_ID)
            .await
            .unwrap();
        reviews(&mut setup, company, false).await;
        setup.commit().await.unwrap();
        drop(setup);
        let mut tx = orm.begin(reviewer).await.unwrap();
        let doc = check(&tx, id);
        let env = tx.env();
        erp_addon_web::metadata_test_support::test_get_views(
            &env,
            &mut tx,
            "quality.check",
            vec![
                Value::list([Value::False, Value::str("form")]),
                Value::list([Value::False, Value::str("list")]),
            ],
            32 * 1024 * 1024,
        )
        .await
        .unwrap();
        doc.call::<_, ()>(&mut tx, "action_release_hold", ())
            .await
            .unwrap();
        assert_eq!(doc.cell(&mut tx, "released_at").await.unwrap(), Cell::Null);
        assert!(
            for_cycle(&doc, cycle)
                .call::<_, ()>(&mut tx, "action_approve_release", ())
                .await
                .is_err()
        );
        assert_eq!(
            doc.cell(&mut tx, "can_review_release").await.unwrap(),
            Cell::Bool(true)
        );
        doc.call::<_, Value>(&mut tx, "action_approval_history", ())
            .await
            .unwrap();
        let request = pending(&mut tx, id).await;
        assert_eq!(request.int().unwrap(), third);
        request
            .call::<_, ()>(&mut tx, "action_approve", ())
            .await
            .unwrap();
        let stamped = doc.cell(&mut tx, "released_at").await.unwrap();
        assert!(matches!(stamped, Cell::DateTime(_)));
        request
            .call::<_, ()>(&mut tx, "action_approve", ())
            .await
            .unwrap();
        doc.call::<_, ()>(&mut tx, "action_release_hold", ())
            .await
            .unwrap();
        assert_eq!(
            doc.cell(&mut tx, "released_by").await.unwrap(),
            Cell::Id(reviewer.get())
        );
        assert_eq!(doc.cell(&mut tx, "released_at").await.unwrap(), stamped);
        let rows=tx.query("SELECT r.state,count(d.id) FROM ir_approval_request r LEFT JOIN ir_approval_decision d ON r.id=d.request_id WHERE r.target_model='quality.check' AND r.document_id=$1 GROUP BY r.id ORDER BY r.id", &[&id]).await.unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| (r.get::<_, String>(0), r.get::<_, i64>(1)))
                .collect::<Vec<_>>(),
            [
                ("denied".to_owned(), 1),
                ("cancelled".to_owned(), 0),
                ("approved".to_owned(), 1)
            ]
        );
        assert_eq!(on_hand(&mut tx, item).await, Decimal::ZERO);
        let receipt = tx
            .env()
            .records("stock.picking")
            .unwrap()
            .browse([transfer])
            .unwrap();
        receipt
            .call::<_, ()>(&mut tx, "button_validate", ())
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(on_hand(&mut tx, item).await, Decimal::from(5));
    });
}

#[test]
fn quality_reviews_are_opt_in_per_company_and_preserve_legacy_releases_on_upgrade() {
    common::run(|| async {
        let (db, initial) = installed(&["quality_control", "approvals"], false).await;
        let mut setup = erp_testkit::begin_audited_fixture(&initial, SUPERUSER_ID)
            .await
            .unwrap();
        let a = xid(&mut setup, "base", "main_company").await;
        ensure_admin(&mut setup, a).await;
        let currency = setup
            .env()
            .records("res.company")
            .unwrap()
            .browse([a])
            .unwrap()
            .cell(&mut setup, "currency_id")
            .await
            .unwrap();
        let b = create(
            &mut setup,
            "res.company",
            RawVals::new()
                .set_cell("name", Cell::Str("Other warehouse".into()))
                .set_cell("currency_id", currency),
        )
        .await
        .int()
        .unwrap();
        let author = manager(&mut setup, a, "quality-proposer").await;
        let approver = manager(&mut setup, a, "quality-independent").await;
        let elsewhere = manager(&mut setup, b, "other-company-manager").await;
        let item = product(&mut setup, "Packing box", "QC-BOX").await;
        reviews(&mut setup, a, true).await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &initial).await;
        let mut tx = orm.begin(elsewhere).await.unwrap();
        let (_, other) = failure(&mut tx, b, item).await;
        other
            .call::<_, ()>(&mut tx, "action_release_hold", ())
            .await
            .unwrap();
        let other_id = other.int().unwrap();
        let stamp = other.cell(&mut tx, "released_at").await.unwrap();
        assert!(matches!(stamp, Cell::DateTime(_)));
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = orm.begin(author).await.unwrap();
        let (_, doc) = failure(&mut tx, a, item).await;
        let id = doc.int().unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let mut setup = erp_testkit::begin_audited_fixture(&initial, SUPERUSER_ID)
            .await
            .unwrap();
        setup.execute("UPDATE ir_module_module SET latest_version=CASE WHEN name='quality_control' THEN '1.3.0' ELSE '1.6.0' END WHERE name IN ('quality_control','approvals')",&[]).await.unwrap();
        setup.commit().await.unwrap();
        drop(setup);
        drop(orm);
        drop(initial);
        let system = common::module_system(&db);
        let upgraded = Box::pin(system.button_immediate_upgrade(
            &system.system_env(erp_orm::Context::new()),
            &[
                erp_modules::ModuleName::new("approvals").unwrap(),
                erp_modules::ModuleName::new("quality_control").unwrap(),
            ],
        ))
        .await
        .unwrap();
        assert!(upgraded.post_commit.is_clean());
        let orm = policy_orm(&db, &upgraded.orm).await;
        let mut tx = orm.begin(elsewhere).await.unwrap();
        assert_eq!(
            check(&tx, other_id)
                .cell(&mut tx, "released_at")
                .await
                .unwrap(),
            stamp
        );
        assert!(
            check(&tx, id)
                .call::<_, ()>(&mut tx, "action_release_hold", ())
                .await
                .is_err()
        );
        tx.rollback().await.unwrap();
        drop(tx);

        // Independent transactions race on the same source. A retry can see
        // the first request or a transaction conflict, never a second decision.
        let submit = || async {
            let mut tx = orm.begin(author).await.unwrap();
            let done = check(&tx, id)
                .call::<_, ()>(&mut tx, "action_release_hold", ())
                .await;
            match done {
                Ok(()) => {
                    tx.commit().await.unwrap();
                    true
                }
                Err(err) => {
                    assert_eq!(err.kind(), erp_sdk::ErrorKind::Lock, "{err}");
                    tx.rollback().await.unwrap();
                    false
                }
            }
        };
        let (first, second) = tokio::join!(submit(), submit());
        assert!(first || second);
        let mut tx = orm.begin(approver).await.unwrap();
        let request = pending(&mut tx, id).await.int().unwrap();
        assert_eq!(
            tx.query(
                "SELECT id FROM ir_approval_request WHERE target_model='quality.check'",
                &[]
            )
            .await
            .unwrap()
            .len(),
            1
        );
        let doc = for_cycle(&check(&tx, id), request);
        // Simulate a material change outside the form. It must not consume approval.
        let changed = tx
            .savepoint(async |tx| {
                tx.execute(
                    "UPDATE quality_check SET release_note='Different disposition' WHERE id=$1",
                    &[&id],
                )
                .await?;
                doc.call::<_, ()>(tx, "action_approve_release", ()).await
            })
            .await
            .unwrap_err();
        assert!(changed.message().contains("changed"), "{changed}");
        assert_eq!(doc.cell(&mut tx, "released_at").await.unwrap(), Cell::Null);
        doc.call::<_, ()>(&mut tx, "action_approve_release", ())
            .await
            .unwrap();
        assert_eq!(
            doc.cell(&mut tx, "released_by").await.unwrap(),
            Cell::Id(approver.get())
        );
        assert_eq!(
            tx.query(
                "SELECT id FROM ir_approval_decision WHERE request_id=$1",
                &[&request]
            )
            .await
            .unwrap()
            .len(),
            1
        );
        tx.commit().await.unwrap();
    });
}

#[test]
fn quality_release_needs_an_eligible_manager_at_submission_and_decision() {
    common::run(|| async {
        let (db, initial) = installed(&["quality_control", "approvals"], false).await;
        let mut setup = erp_testkit::begin_audited_fixture(&initial, SUPERUSER_ID)
            .await
            .unwrap();
        let company = xid(&mut setup, "base", "main_company").await;
        let inspector = ensure_admin(&mut setup, company).await;
        let role = xid(&mut setup, "stock", "group_stock_manager").await;
        setup
            .env()
            .records("res.users")
            .unwrap()
            .browse([inspector])
            .unwrap()
            .write(
                &mut setup,
                RawVals::new().set_commands(
                    "group_ids",
                    [Command::link(RecId::from_real(role).unwrap())],
                ),
            )
            .await
            .unwrap();
        let proposer = manager(&mut setup, company, "release-proposer").await;
        let item = product(&mut setup, "Packaging", "QC-ROLE").await;
        reviews(&mut setup, company, true).await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &initial).await;
        let mut tx = orm.begin(UserId::new(inspector).unwrap()).await.unwrap();
        let (_, doc) = failure(&mut tx, company, item).await;
        let id = doc.int().unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = orm.begin(proposer).await.unwrap();
        let doc = check(&tx, id);
        let error = doc
            .call::<_, ()>(&mut tx, "action_release_hold", ())
            .await
            .unwrap_err();
        assert!(error.message().contains("eligible"), "{error}");
        assert!(
            tx.query(
                "SELECT id FROM ir_approval_request WHERE target_model='quality.check'",
                &[]
            )
            .await
            .unwrap()
            .is_empty()
        );
        assert_eq!(doc.cell(&mut tx, "released_at").await.unwrap(), Cell::Null);
        tx.commit().await.unwrap();
        drop(tx);
        drop(orm);

        let mut setup = erp_testkit::begin_audited_fixture(&initial, SUPERUSER_ID)
            .await
            .unwrap();
        let reviewer = manager(&mut setup, company, "release-reviewer").await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &initial).await;
        let mut tx = orm.begin(proposer).await.unwrap();
        check(&tx, id)
            .call::<_, ()>(&mut tx, "action_release_hold", ())
            .await
            .unwrap();
        let cycle = pending(&mut tx, id).await.int().unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        drop(orm);

        let mut setup = erp_testkit::begin_audited_fixture(&initial, SUPERUSER_ID)
            .await
            .unwrap();
        let warehouse = xid(&mut setup, "stock", "group_stock_user").await;
        setup
            .env()
            .records("res.users")
            .unwrap()
            .browse([reviewer.get()])
            .unwrap()
            .write(
                &mut setup,
                RawVals::new().set_commands(
                    "group_ids",
                    [Command::set([RecId::from_real(warehouse).unwrap()])],
                ),
            )
            .await
            .unwrap();
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &initial).await;
        let mut tx = orm.begin(reviewer).await.unwrap();
        let doc = for_cycle(&check(&tx, id), cycle);
        assert!(
            doc.call::<_, ()>(&mut tx, "action_approve_release", ())
                .await
                .is_err()
        );
        let request = pending(&mut tx, id).await;
        assert!(
            request
                .call::<_, ()>(&mut tx, "action_approve", ())
                .await
                .is_err()
        );
        assert_eq!(doc.cell(&mut tx, "released_at").await.unwrap(), Cell::Null);
        assert_eq!(pending(&mut tx, id).await.int().unwrap(), cycle);
        tx.rollback().await.unwrap();
    });
}

#[test]
fn quality_transfer_release_without_approvals_still_requires_a_manager() {
    common::run(|| async {
        let (db, initial) = installed(&["quality_control"], false).await;
        assert!(initial.registry().model("approval.workflow").is_none());
        let mut setup = erp_testkit::begin_audited_fixture(&initial, SUPERUSER_ID)
            .await
            .unwrap();
        let company = xid(&mut setup, "base", "main_company").await;
        let clerk = warehouse_user(&mut setup, company).await;
        let owner = manager(&mut setup, company, "release-owner").await;
        let item = product(&mut setup, "Shipping package", "QC-DIRECT").await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &initial).await;
        let mut tx = orm.begin(owner).await.unwrap();
        let (_, doc) = failure(&mut tx, company, item).await;
        let id = doc.int().unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = orm.begin(clerk).await.unwrap();
        let doc = check(&tx, id);
        assert!(
            refusal(&mut tx, &doc, "action_release_hold")
                .await
                .contains("inventory managers")
        );
        assert_eq!(state(&mut tx, &doc, "release_status").await, "held");
        tx.rollback().await.unwrap();
        drop(tx);
        let mut tx = orm.begin(owner).await.unwrap();
        let doc = check(&tx, id);
        doc.call::<_, ()>(&mut tx, "action_release_hold", ())
            .await
            .unwrap();
        assert_eq!(
            doc.cell(&mut tx, "released_by").await.unwrap(),
            Cell::Id(owner.get())
        );
        assert_eq!(state(&mut tx, &doc, "release_status").await, "released");
        assert_eq!(
            doc.cell(&mut tx, "release_cycle").await.unwrap(),
            Cell::Null
        );
        tx.commit().await.unwrap();
    });
}
