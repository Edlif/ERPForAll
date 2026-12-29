// SPDX-License-Identifier: MIT OR Apache-2.0
//! What HR writes about an employee stays with HR and the people it names; every colleague opens
//! the directory without the private fields.
use super::*;
use erp_addon_base::attachments::content::{ContentLookup, lookup_route};
use erp_addon_mail::{Body, PostRequest, Posted, ScheduleRequest};
use erp_sdk::{
    UserId, attachments,
    prelude::{Domain, Operator},
};

/// The messages and files of the thread, as the chatter loads them.
async fn thread(tx: &mut Transaction, person: i64) -> (usize, Vec<i64>) {
    let topics = erp_orm::ir_default::json_to_value(&serde_json::json!([{
        "name": "thread",
        "params": {"model": "hr.employee", "id": person, "messages": true, "attachments": true}
    }]));
    let store = tx.env().records("mail.store").unwrap();
    let Value::Map(answer) = store
        .call::<_, Value>(tx, "store_fetch", (1_u64, topics))
        .await
        .unwrap()
    else {
        panic!("expected a store answer")
    };
    let Some(Value::Json(topics)) = answer.get("topics") else {
        panic!("expected topics")
    };
    let topic = &topics[0];
    assert_eq!(topic["ok"], true, "{topic}");
    let ids = |list: &serde_json::Value| -> Vec<i64> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_i64().unwrap())
            .collect()
    };
    let files = ids(&topic["data"]["attachments"]["attachment_ids"]);
    assert_eq!(topic["data"]["thread"]["attachment_count"], files.len());
    (ids(&topic["data"]["messages"]["message_ids"]).len(), files)
}

async fn found(tx: &mut Transaction, model: &str, field: &str, person: i64) -> usize {
    let domain = Domain::condition(field, Operator::Eq, "hr.employee").unwrap()
        & Domain::condition("res_id", Operator::Eq, person).unwrap();
    let rows = tx.env().records(model).unwrap();
    rows.search(tx, &domain).await.unwrap().len()
}

async fn opens(tx: &mut Transaction, file: i64) -> bool {
    matches!(
        lookup_route(tx, file).await.unwrap(),
        ContentLookup::Found(_)
    )
}

#[test]
fn personnel_notes_files_and_activities_stay_with_hr_and_the_people_they_name() {
    run(|| async {
        let (db, orm) = cloned_installed().await;
        let orm = recruitment::with_cv_store(&orm).await;
        let (company, worker, officer, _, _) = attendance::people(&db, &orm).await;
        let mut tx = orm.begin(UserId::new(officer).unwrap()).await.unwrap();
        leave::ui_views(&mut tx, "hr.employee", &["list", "form"]).await;
        let person = create(&mut tx, "hr.employee", employee("Quiet", company, None)).await;
        let record = records(&tx, "hr.employee", person);
        let (before, _) = thread(&mut tx, person).await;
        let photo =
            attachments::store_field(&mut tx, &record, "image_1920", "face.txt", b"face".to_vec())
                .await
                .unwrap();
        let mut files = Vec::new();
        for name in ["warning.txt", "handover.txt"] {
            let bytes = name.as_bytes().to_vec();
            files.push(
                attachments::store(&mut tx, "hr.employee", person, name, bytes)
                    .await
                    .unwrap()
                    .id,
            );
        }
        let [warning, handover] = files[..] else {
            panic!("two files")
        };
        let contact: i64 = tx
            .query(
                "SELECT partner_id::bigint FROM res_users WHERE id=$1",
                &[&worker],
            )
            .await
            .unwrap()[0]
            .get(0);
        for (body, file, named) in [
            ("Second warning letter", warning, vec![]),
            ("Take over these tasks", handover, vec![contact]),
        ] {
            let mut request = PostRequest::new(Body::Text(body.into()));
            request.attachment_ids = vec![file];
            request.partner_ids = named;
            let _: Posted = record
                .call(&mut tx, "message_post", (request,))
                .await
                .unwrap();
        }
        for assignee in [officer, worker] {
            let mut request = ScheduleRequest::new();
            request.act_type_xmlid = Some("mail.mail_activity_data_todo".into());
            request.summary = Some("Follow up".into());
            request.user_id = Some(assignee);
            record
                .call::<_, Option<Records>>(&mut tx, "activity_schedule", (request,))
                .await
                .unwrap()
                .unwrap();
        }
        let (messages, mut shown) = thread(&mut tx, person).await;
        assert!(messages >= before + 2, "{messages} after {before}");
        shown.sort_unstable();
        assert_eq!(shown, files);
        assert_eq!(
            found(&mut tx, "mail.activity", "res_model", person).await,
            2
        );
        for file in [warning, handover, photo] {
            assert!(opens(&mut tx, file).await);
        }
        tx.commit().await.unwrap();
        drop(tx);

        // The worker reads the directory entry, and of its thread only what names the worker.
        let mut tx = orm.begin(UserId::new(worker).unwrap()).await.unwrap();
        assert_eq!(
            cell(&mut tx, "hr.employee", person, "name").await,
            Cell::Str("Quiet".into())
        );
        assert_eq!(thread(&mut tx, person).await, (1, vec![]));
        assert_eq!(found(&mut tx, "mail.message", "model", person).await, 1);
        assert_eq!(
            found(&mut tx, "mail.activity", "res_model", person).await,
            1
        );
        assert_eq!(
            attachments::read(&mut tx, warning, 64)
                .await
                .unwrap_err()
                .kind(),
            ErrorKind::Access
        );
        assert!(!opens(&mut tx, warning).await);
        assert!(opens(&mut tx, handover).await);
        assert!(opens(&mut tx, photo).await);
        tx.rollback().await.unwrap();
    });
}

/// The Directory menu is offered to every internal user, so each view its action opens must load
/// without an HR role too.
#[test]
fn colleagues_open_the_directory_without_private_fields() {
    use erp_addon_web::metadata_test_support::{test_get_views, test_load_action_views};
    use erp_views::wire::ViewNode;
    run(|| async {
        let (db, orm) = cloned_installed().await;
        let (_, worker, officer, _, _) = attendance::people(&db, &orm).await;
        let action = xid(&db, "hr", "hr_employee_directory_action").await;
        for (user, sees_private) in [(worker, false), (officer, true)] {
            let mut tx = orm.begin(UserId::new(user).unwrap()).await.unwrap();
            let env = tx.env();
            let opened = test_load_action_views(&env, &mut tx, action, 32 * 1024 * 1024)
                .await
                .unwrap_or_else(|e| panic!("the directory, HR officer: {sees_private}: {e}"))
                .views;
            let kinds: Vec<_> = opened.views.iter().map(|v| v.view_type.as_str()).collect();
            assert_eq!(kinds, ["kanban", "list", "hierarchy", "form"]);
            let search = vec![Value::list([Value::False, Value::str("search")])];
            let search = test_get_views(&env, &mut tx, "hr.employee", search, 32 * 1024 * 1024)
                .await
                .unwrap();

            let form = &opened.views[3].nodes;
            assert!(form.iter().any(|node| matches!(
                node,
                ViewNode::Ribbon { text, invisible: Some(_), .. } if text == "Archived"
            )));
            // HR also edits `active`, under Settings.
            let active = form.iter().filter(
                |node| matches!(node, ViewNode::Field { field, .. } if field.name == "active"),
            );
            assert_eq!(active.count(), if sees_private { 2 } else { 1 });

            for shown in [&opened, &search] {
                assert!(shown.fields["hr.employee"].contains_key("name"));
            }
            for private in [
                "private_email",
                "birthday",
                "identification_id",
                "pin",
                "contract_period_label",
            ] {
                assert_eq!(
                    opened.fields["hr.employee"].contains_key(private),
                    sees_private,
                    "{private}"
                );
                assert!(sees_private || !search.fields["hr.employee"].contains_key(private));
            }
            // Pay is for the compensation group, which neither of the two holds.
            for pay in ["wage", "bank_account_number"] {
                assert!(!opened.fields["hr.employee"].contains_key(pay), "{pay}");
            }

            // Colleagues are listed, and every field the views show can be read.
            let fields: serde_json::Map<_, _> = opened.fields["hr.employee"]
                .keys()
                .map(|name| (name.clone(), serde_json::json!({})))
                .collect();
            let args = erp_orm::ir_default::json_to_value(&serde_json::json!({
                "domain": [["name", "=", "Other"]],
                "specification": fields,
            }));
            let people = env.records("hr.employee").unwrap();
            let listed = people
                .web_call(&mut tx, "web_search_read", &args)
                .await
                .unwrap();
            let listed = erp_fields::convert::value_to_json(&listed).unwrap();
            assert_eq!(listed["length"], 1, "{listed}");
            assert_eq!(listed["records"][0]["active"], true, "{listed}");
            tx.rollback().await.unwrap();
        }
    });
}
