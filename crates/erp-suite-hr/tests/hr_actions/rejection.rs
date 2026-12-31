// SPDX-License-Identifier: MIT OR Apache-2.0
//! Why HR turned an application down: the managed list of reasons, the Reject dialog and the
//! `action_reject` contract.
use super::recruitment::{APP, JOB, recruitment_user, stage, thread, with_cv_store};
use super::*;
use erp_sdk::prelude::Domain;

const REASON: &str = "hr.applicant.reject.reason";
const DIALOG: &str = "hr.applicant.reject.wizard";

struct Hiring {
    db: TestDb,
    orm: Orm,
    manager: i64,
    officer: i64,
    interviewer: i64,
    applications: Vec<i64>,
}

/// Applications to one open position, assigned to an interviewer.
async fn hiring(names: &[&str]) -> Hiring {
    let (db, orm) = installed("erp-suite-hr:recruitment:v3", "hr_recruitment").await;
    let orm = with_cv_store(&orm).await;
    let company = xid(&db, "base", "main_company").await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let mut users = Vec::new();
    for (login, module, group) in [
        ("Recruitment administrator", "base", "group_system"),
        ("HR manager", "hr", "group_hr_manager"),
        ("Hiring officer", "hr", "group_hr_user"),
        ("Interviewer", "hr_recruitment", "group_interviewer"),
    ] {
        let group = xid(&db, module, group).await;
        users.push(recruitment_user(&mut tx, login, company, group).await);
    }
    let job = create(
        &mut tx,
        JOB,
        named("Planner")
            .set_cell("company_id", Cell::Id(company))
            .set_cell("recruitment_open", Cell::Bool(true)),
    )
    .await;
    let mut applications = Vec::new();
    for name in names {
        let vals = named(name)
            .set_cell("job_id", Cell::Id(job))
            .set_cell("interviewer_id", Cell::Id(users[3]));
        applications.push(create(&mut tx, APP, vals).await);
    }
    tx.commit().await.unwrap();
    drop(tx);
    Hiring {
        db,
        orm,
        manager: users[1],
        officer: users[2],
        interviewer: users[3],
        applications,
    }
}

async fn begin(orm: &Orm, user: i64) -> Transaction {
    orm.begin(erp_orm::UserId::new(user).unwrap())
        .await
        .unwrap()
}

/// Reject as the form does it: open the dialog, save the choice, confirm.
async fn reject_in_dialog(
    tx: &mut Transaction,
    application: i64,
    reason: Option<i64>,
    note: &str,
) -> erp_fields::Result<Records> {
    let action = call(tx, APP, application, "action_open_reject_wizard").await?;
    let env = tx.env();
    let shown =
        erp_addon_web::metadata_test_support::test_normalize_action_result(&env, tx, action)
            .await?;
    let shown = serde_json::to_string(&shown).unwrap();
    assert!(shown.contains(DIALOG), "{shown}");
    let mut vals = RawVals::new().set_cell("note", Cell::Str(note.into()));
    if let Some(reason) = reason {
        vals.insert("reject_reason_id".into(), Cell::Id(reason));
    }
    let dialogs = env
        .records(DIALOG)?
        .with_context([("default_applicant_id", Value::Int(application))]);
    tx.savepoint(async move |tx| {
        let dialog = dialogs.create(tx, vec![vals]).await?;
        tx.flush().await?;
        dialog.call::<(), ()>(tx, "action_confirm", ()).await?;
        Ok(dialog)
    })
    .await
}

async fn outcome(tx: &mut Transaction, application: i64) -> [Cell; 3] {
    let mut cells = [Cell::Null, Cell::Null, Cell::Null];
    for (cell, field) in cells
        .iter_mut()
        .zip(["state", "reject_reason_id", "reject_note"])
    {
        *cell = super::cell(tx, APP, application, field).await;
    }
    cells
}

fn text(value: &str) -> Cell {
    Cell::Str(value.into())
}

#[test]
fn rejected_applications_are_grouped_by_the_reason_chosen_in_the_dialog() {
    use serde_json::json;
    run(|| async {
        let h = hiring(&["First", "Second", "Third"]).await;
        let skills = xid(&h.db, "hr_recruitment", "reject_requirements").await;
        let silent = xid(&h.db, "hr_recruitment", "reject_no_response").await;
        let [first, second, third] = h.applications[..] else {
            panic!("three applications")
        };
        let mut tx = begin(&h.orm, h.officer).await;
        let unchosen = reject_in_dialog(&mut tx, first, None, "").await;
        assert!(unchosen.is_err(), "the reason is required");
        assert_eq!(
            outcome(&mut tx, first).await,
            [text("applied"), Cell::Null, Cell::Null]
        );

        let dialog = reject_in_dialog(&mut tx, first, Some(skills), " Lacks the licence ")
            .await
            .unwrap();
        reject_in_dialog(&mut tx, second, Some(skills), "  ")
            .await
            .unwrap();
        stage(&mut tx, third, "action_screen").await.unwrap();
        reject_in_dialog(&mut tx, third, Some(silent), "")
            .await
            .unwrap();
        let rejected = [
            text("rejected"),
            Cell::Id(skills),
            text("Lacks the licence"),
        ];
        assert_eq!(outcome(&mut tx, first).await, rejected);
        assert_eq!(
            outcome(&mut tx, second).await,
            [text("rejected"), Cell::Id(skills), Cell::Null]
        );
        let groups = tx
            .env()
            .records(APP)
            .unwrap()
            .web_read_group(
                &mut tx,
                erp_orm::WebReadGroup::new(
                    Domain::field("state").unwrap().eq("rejected"),
                    ["reject_reason_id"],
                ),
            )
            .await
            .unwrap();
        let groups = erp_fields::convert::value_to_json(&groups).unwrap();
        let counts: Vec<_> = groups["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| (group["reject_reason_id"].clone(), group["__count"].clone()))
            .collect();
        assert_eq!(
            counts,
            [
                (json!([skills, "Requirements not met"]), json!(2)),
                (json!([silent, "No response"]), json!(1)),
            ]
        );

        // A repeated confirm is the same decision. Another reason is a new one.
        dialog
            .call::<(), ()>(&mut tx, "action_confirm", ())
            .await
            .unwrap();
        assert_eq!(outcome(&mut tx, first).await, rejected);
        let refused = reject(&mut tx, first, &[("reject_reason_id", Value::Int(silent))])
            .await
            .unwrap_err();
        assert!(refused.contains("Reopen it first"), "{refused}");
        assert_eq!(outcome(&mut tx, first).await, rejected);
        let closed = call(&mut tx, APP, first, "action_open_reject_wizard")
            .await
            .unwrap_err();
        assert!(closed.message().contains("in progress"), "{closed}");
        tx.commit().await.unwrap();
        drop(tx);

        // The interviewer reads the application, not why HR rejected it.
        let mut tx = begin(&h.orm, h.interviewer).await;
        assert_eq!(cell(&mut tx, APP, first, "state").await, text("rejected"));
        for field in ["reject_reason_id", "reject_note"] {
            let error = records(&tx, APP, first)
                .read(&mut tx, &[field])
                .await
                .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Access, "{field}");
        }
        let shown = thread(&mut tx, first).await;
        assert!(!shown.contains("Requirements not met"), "{shown}");
        assert!(!shown.contains("Lacks the licence"), "{shown}");
        let error = reject_in_dialog(&mut tx, second, Some(silent), "")
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Access);
        // The answer does not tell which reasons exist.
        for reason in [silent, 987_654_321] {
            let error = reject(&mut tx, second, &[("reject_reason_id", Value::Int(reason))])
                .await
                .unwrap_err();
            assert!(error.contains("Only HR staff"), "{error}");
        }
        tx.rollback().await.unwrap();
        drop(tx);

        let mut tx = begin(&h.orm, h.officer).await;
        stage(&mut tx, first, "action_screen").await.unwrap();
        assert_eq!(
            outcome(&mut tx, first).await,
            [text("screening"), Cell::Null, Cell::Null]
        );
        reject_in_dialog(&mut tx, first, Some(silent), "")
            .await
            .unwrap();
        stage(&mut tx, first, "action_screen").await.unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        // The history keeps the reason that Reopen cleared.
        let mut tx = begin(&h.orm, h.officer).await;
        let shown = thread(&mut tx, first).await;
        assert!(shown.contains("Requirements not met"), "{shown}");
        assert!(shown.contains("Lacks the licence"), "{shown}");
        tx.rollback().await.unwrap();
    });
}

/// What an integration sends to the reject action over JSON-2.
async fn reject(
    tx: &mut Transaction,
    application: i64,
    args: &[(&str, Value)],
) -> Result<(), String> {
    use erp_orm::rpc::{Exposure, RpcArgs};
    let application = records(tx, APP, application);
    let exposure = tx
        .exposure()
        .get(application.model_id(), "action_reject")
        .cloned();
    let Some(Exposure::Exposed(method)) = exposure else {
        panic!("action_reject is exposed")
    };
    let args = args.iter().map(|(k, v)| ((*k).to_owned(), v.clone()));
    let args = RpcArgs::new(args.collect());
    tx.savepoint(async |tx| {
        let answer = method.call(tx, application, args).await;
        answer
            .map(drop)
            .map_err(|error| erp_fields::Error::user(error.to_string()))
    })
    .await
    .map_err(|error| error.to_string())
}

#[test]
fn an_integration_rejects_only_with_an_active_reason_of_the_list() {
    run(|| async {
        let h = hiring(&["Candidate"]).await;
        let application = h.applications[0];
        let skills = xid(&h.db, "hr_recruitment", "reject_requirements").await;
        let archived = xid(&h.db, "hr_recruitment", "reject_salary").await;
        let mut tx = begin(&h.orm, h.manager).await;
        records(&tx, REASON, archived)
            .write(
                &mut tx,
                RawVals::new().set_cell("active", Cell::Bool(false)),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = begin(&h.orm, h.officer).await;
        let reason = |value: Value| ("reject_reason_id", value);
        for (args, message) in [
            (vec![], "missing a required argument: 'reject_reason_id'"),
            (
                vec![reason(Value::str("No licence"))],
                "argument 'reject_reason_id': expected an integer",
            ),
            (vec![reason(Value::Int(987_654_321))], "does not exist"),
            (vec![reason(Value::Int(archived))], "archived"),
            (
                vec![
                    reason(Value::Int(skills)),
                    ("note", Value::str("a".repeat(501))),
                ],
                "500 characters",
            ),
        ] {
            let error = reject(&mut tx, application, &args).await.unwrap_err();
            assert!(error.contains(message), "expected {message:?} in {error:?}");
        }
        for (field, value) in [
            ("reject_reason_id", Cell::Id(skills)),
            ("reject_note", text("Lacks the licence")),
        ] {
            let vals = RawVals::new().set_cell(field, value.clone());
            let error = tx
                .savepoint(async |tx| records(tx, APP, application).write(tx, vals).await)
                .await
                .unwrap_err();
            assert!(error.message().contains("stage actions"), "{error}");
            let job = cell(&mut tx, APP, application, "job_id").await;
            let vals = named("Second candidate")
                .set_cell("job_id", job)
                .set_cell(field, value);
            let error = tx
                .savepoint(async |tx| tx.env().records(APP)?.create(tx, vec![vals]).await)
                .await
                .unwrap_err();
            assert!(error.message().contains("Use Reject"), "{error}");
        }
        assert_eq!(
            outcome(&mut tx, application).await,
            [text("applied"), Cell::Null, Cell::Null]
        );
        let args = [
            reason(Value::Int(skills)),
            ("note", Value::str("Lacks the licence")),
        ];
        let rejected = [
            text("rejected"),
            Cell::Id(skills),
            text("Lacks the licence"),
        ];
        for _ in 0..2 {
            reject(&mut tx, application, &args).await.unwrap();
            assert_eq!(outcome(&mut tx, application).await, rejected);
        }
        tx.commit().await.unwrap();
        drop(tx);

        // The retry of a call that succeeded stays a success when the reason is archived meanwhile.
        let mut tx = begin(&h.orm, h.manager).await;
        records(&tx, REASON, skills)
            .write(
                &mut tx,
                RawVals::new().set_cell("active", Cell::Bool(false)),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = begin(&h.orm, h.officer).await;
        reject(&mut tx, application, &args).await.unwrap();
        let error = reject(&mut tx, application, &[reason(Value::Int(archived))])
            .await
            .unwrap_err();
        assert!(error.contains("Reopen it first"), "{error}");
        assert_eq!(outcome(&mut tx, application).await, rejected);
        tx.rollback().await.unwrap();
    });
}

const STARTERS: [&str; 6] = [
    "Requirements not met",
    "Another candidate chosen",
    "Salary expectations",
    "Not available in time",
    "No response",
    "Candidate withdrew",
];

async fn offered(tx: &mut Transaction) -> Vec<Cell> {
    let reasons = tx.env().records(REASON).unwrap();
    let found = reasons.search(tx, &Domain::TRUE).await.unwrap();
    found.cells(tx, "name").await.unwrap()
}

#[test]
fn hr_managers_maintain_the_rejection_reasons_that_hr_officers_only_choose() {
    run(|| async {
        let h = hiring(&[]).await;
        let shipped = xid(&h.db, "hr_recruitment", "reject_withdrew").await;
        let add = async |tx: &mut Transaction, name: &str| {
            let vals = named(name);
            tx.savepoint(async move |tx| {
                let reason = tx.env().records(REASON)?.create(tx, vec![vals]).await?;
                tx.flush().await?;
                reason.int()
            })
            .await
        };
        let archive = || RawVals::new().set_cell("active", Cell::Bool(false));
        let mut tx = begin(&h.orm, h.manager).await;
        assert_eq!(offered(&mut tx).await, STARTERS.map(text));
        let reason = add(&mut tx, "Vacancy withdrawn").await.unwrap();
        records(&tx, REASON, reason)
            .write(&mut tx, named("Vacancy cancelled"))
            .await
            .unwrap();
        // Other spellings of one reason would split the report.
        for (name, message) in [
            ("  NO response ", "already exists"),
            ("  ", "Enter a reason"),
        ] {
            let error = add(&mut tx, name).await.unwrap_err();
            assert!(error.message().contains(message), "{name:?}: {error}");
        }
        // The next upgrade would bring a deleted starter reason back.
        let error = tx
            .savepoint(async |tx| records(tx, REASON, shipped).unlink(tx).await)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Access);
        records(&tx, REASON, reason)
            .write(&mut tx, archive())
            .await
            .unwrap();
        leave::ui_views(&mut tx, REASON, &["list", "form", "search"]).await;
        leave::ui_views(&mut tx, DIALOG, &["form"]).await;
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = begin(&h.orm, h.officer).await;
        assert_eq!(offered(&mut tx).await, STARTERS.map(text));
        let error = add(&mut tx, "My own reason").await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Access);
        let error = tx
            .savepoint(async |tx| records(tx, REASON, shipped).write(tx, archive()).await)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Access);
        tx.rollback().await.unwrap();
        drop(tx);

        let mut tx = begin(&h.orm, h.interviewer).await;
        let error = records(&tx, REASON, shipped)
            .read(&mut tx, &["name"])
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Access);
        tx.rollback().await.unwrap();
    });
}

async fn upgrade(db: &TestDb) {
    let system = system_for_pool(db.pool().clone());
    let module = [ModuleName::new("hr_recruitment").unwrap()];
    let outcome =
        Box::pin(system.button_immediate_upgrade(&system.system_env(Context::new()), &module))
            .await
            .unwrap();
    assert!(outcome.post_commit.is_clean(), "{:?}", outcome.post_commit);
}

/// An installation without the list gets the starter reasons, which then belong to the company.
/// An application that was rejected before has no reason until HR reopens it.
#[test]
fn an_upgrade_adds_the_rejection_reasons_and_later_keeps_the_changes_of_the_company() {
    run(|| async {
        let h = hiring(&["Rejected before"]).await;
        let application = h.applications[0];
        h.db.client()
            .await
            .unwrap()
            .batch_execute(&format!(
                "ALTER TABLE hr_applicant DROP COLUMN reject_reason_id, DROP COLUMN reject_note; \
                 DROP TABLE hr_applicant_reject_wizard, hr_applicant_reject_reason; \
                 DELETE FROM ir_model_data WHERE module = 'hr_recruitment' AND name LIKE '%reject%'; \
                 UPDATE hr_applicant SET state = 'rejected' WHERE id = {application}; \
                 UPDATE ir_module_module SET latest_version = '1.1.0' WHERE name = 'hr_recruitment'"
            ))
            .await
            .unwrap();
        upgrade(&h.db).await;
        let renamed = xid(&h.db, "hr_recruitment", "reject_requirements").await;
        let archived = xid(&h.db, "hr_recruitment", "reject_salary").await;
        let orm = policy_orm(&h.db).await;
        let mut tx = begin(&orm, h.manager).await;
        assert_eq!(offered(&mut tx).await, STARTERS.map(text));
        let without = [text("rejected"), Cell::Null, Cell::Null];
        assert_eq!(outcome(&mut tx, application).await, without);
        let args = [("reject_reason_id", Value::Int(renamed))];
        let refused = reject(&mut tx, application, &args).await.unwrap_err();
        assert!(refused.contains("Reopen it first"), "{refused}");
        stage(&mut tx, application, "action_screen").await.unwrap();
        reject(&mut tx, application, &args).await.unwrap();
        records(&tx, REASON, renamed)
            .write(&mut tx, named("Experience does not fit"))
            .await
            .unwrap();
        records(&tx, REASON, archived)
            .write(
                &mut tx,
                RawVals::new().set_cell("active", Cell::Bool(false)),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        upgrade(&h.db).await;
        let mut tx = begin(&orm, h.manager).await;
        assert_eq!(
            offered(&mut tx).await,
            [
                "Experience does not fit",
                "Another candidate chosen",
                "Not available in time",
                "No response",
                "Candidate withdrew",
            ]
            .map(text)
        );
        assert_eq!(
            outcome(&mut tx, application).await,
            [text("rejected"), Cell::Id(renamed), Cell::Null]
        );
        tx.rollback().await.unwrap();
    });
}
