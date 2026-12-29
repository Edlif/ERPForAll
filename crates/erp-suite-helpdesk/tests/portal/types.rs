// SPDX-License-Identifier: MIT OR Apache-2.0
//! Ticket types: managers keep the list, agents classify with it, and routing ignores it.
use super::employees::{World, browse, employee, found, world};
use super::*;
use erp_addon_web::metadata_test_support::test_get_views;
use erp_orm::WebReadGroup;
use erp_sdk::prelude::Domain;
use serde_json::json;

async fn manager(w: &World) -> i64 {
    let mut tx = erp_testkit::begin_audited_fixture(&w.orm, SUPERUSER_ID)
        .await
        .unwrap();
    let company = xid(&mut tx, "base", "main_company").await;
    let group = xid(&mut tx, "helpdesk", "group_helpdesk_manager").await;
    let (manager, _) = employee(&mut tx, "manager", &[company], group).await;
    tx.commit().await.unwrap();
    manager
}

pub(super) fn kind(name: &str, sequence: i32) -> RawVals {
    RawVals::new()
        .set_cell("name", Cell::Str(name.into()))
        .set_cell("sequence", Cell::Int(sequence))
}

async fn set(
    tx: &mut Transaction,
    model: &str,
    id: i64,
    field: &'static str,
    value: Cell,
) -> erp_fields::Result<()> {
    let record = browse(tx, model, id);
    tx.savepoint(async move |tx| {
        record
            .write(tx, RawVals::new().set_cell(field, value))
            .await
    })
    .await
}

async fn load(tx: &mut Transaction, fields: &[&str], row: &[String]) -> Json {
    let tickets = tx.env().records("helpdesk.ticket").unwrap();
    let args = [
        ("fields", Value::list(fields.iter().map(|f| Value::str(*f)))),
        (
            "data",
            Value::list([Value::list(row.iter().map(|cell| Value::str(&**cell)))]),
        ),
    ];
    call_on(tx, tickets, "load", &args).await.unwrap()
}

#[test]
fn a_manager_maintains_the_ticket_types_that_agents_only_read() {
    common::run(|| async {
        let w = world().await;
        let manager = manager(&w).await;
        let mut tx = start(&w.orm, manager).await;
        assert!(found(&mut tx, "helpdesk.type").await.is_empty());
        let question = create(&mut tx, "helpdesk.type", kind("Question", 20)).await;
        let bug = create(&mut tx, "helpdesk.type", kind("Bug", 30)).await;
        assert_eq!(found(&mut tx, "helpdesk.type").await, [question, bug]);
        for (field, value) in [
            ("name", Cell::Str("Problem".into())),
            ("sequence", Cell::Int(10)),
        ] {
            set(&mut tx, "helpdesk.type", bug, field, value)
                .await
                .unwrap();
        }
        assert_eq!(found(&mut tx, "helpdesk.type").await, [bug, question]);
        let twice = set(
            &mut tx,
            "helpdesk.type",
            bug,
            "name",
            Cell::Str("Question".into()),
        )
        .await
        .unwrap_err();
        // The list hides archived types, so the refusal says where to look.
        assert!(
            twice.message().contains("already exists")
                && twice.message().contains("use the Archived filter"),
            "{twice:?}"
        );
        set(
            &mut tx,
            "helpdesk.type",
            question,
            "active",
            Cell::Bool(false),
        )
        .await
        .unwrap();
        assert_eq!(found(&mut tx, "helpdesk.type").await, [bug]);
        let kinds = |names: &[&'static str]| {
            names
                .iter()
                .map(|name| Value::list([Value::False, Value::str(*name)]))
                .collect::<Vec<_>>()
        };
        let env = tx.env();
        let limit = 32 * 1024 * 1024;
        test_get_views(
            &env,
            &mut tx,
            "helpdesk.type",
            kinds(&["list", "form", "search"]),
            limit,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = start(&w.orm, w.agent.0).await;
        assert_eq!(found(&mut tx, "helpdesk.type").await, [bug]);
        let types = tx.env().records("helpdesk.type").unwrap();
        let refused = tx
            .savepoint(async move |tx| types.create(tx, vec![kind("Mine", 1)]).await)
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Access);
        let refused = set(
            &mut tx,
            "helpdesk.type",
            bug,
            "name",
            Cell::Str("Mine".into()),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Access);
        let env = tx.env();
        let shown = test_get_views(
            &env,
            &mut tx,
            "helpdesk.ticket",
            kinds(&["search", "list", "form", "kanban", "pivot", "graph"]),
            limit,
        )
        .await
        .unwrap();
        let search = json!(shown.views[0].nodes);
        let search = search.as_array().unwrap();
        assert!(
            search
                .iter()
                .any(|node| node["kind"] == "search_field" && node["field"]["name"] == "type_id")
        );
        assert!(search.iter().any(|node| node["name"] == "by_type"
            && node["context"]["nodes"][1]["value"]["value"] == "type_id"));
    });
}

#[test]
fn an_agent_classifies_tickets_without_changing_who_handles_them() {
    common::run(|| async {
        let w = world().await;
        let manager = manager(&w).await;
        let mut tx = erp_testkit::begin_audited_fixture(&w.orm, SUPERUSER_ID)
            .await
            .unwrap();
        let question = create(&mut tx, "helpdesk.type", kind("Question", 10)).await;
        let problem = create(&mut tx, "helpdesk.type", kind("Problem", 20)).await;
        tx.execute(
            "INSERT INTO ir_model_data (module, name, model, res_id)
             VALUES ('earlier_desk', 'type_problem', 'helpdesk.type', $1)",
            &[&problem],
        )
        .await
        .unwrap();
        browse(&tx, "helpdesk.team", w.desk)
            .write(
                &mut tx,
                RawVals::new().set_commands(
                    "member_ids",
                    [Command::link(RecId::from_real(w.agent.0).unwrap())],
                ),
            )
            .await
            .unwrap();
        let tag = create(
            &mut tx,
            "helpdesk.tag",
            RawVals::new()
                .set_cell("name", Cell::Str("Printers".into()))
                .set_cell("team_id", Cell::Id(w.desk))
                .set_commands(
                    "agent_ids",
                    [Command::link(RecId::from_real(w.agent.0).unwrap())],
                ),
        )
        .await;
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = start(&w.orm, w.agent.0).await;
        let ticket = create(
            &mut tx,
            "helpdesk.ticket",
            RawVals::new()
                .set_cell("name", Cell::Str("The printer jams".into()))
                .set_cell("team_id", Cell::Id(w.desk))
                .set_commands("tag_ids", [Command::link(RecId::from_real(tag).unwrap())]),
        )
        .await;
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = start(&w.orm, w.agent.0).await;
        let row = browse(&tx, "helpdesk.ticket", ticket);
        assert_eq!(row.cell(&mut tx, "type_id").await.unwrap(), Cell::Null);
        for value in [Cell::Id(question), Cell::Null, Cell::Id(problem)] {
            set(&mut tx, "helpdesk.ticket", ticket, "type_id", value.clone())
                .await
                .unwrap();
            assert_eq!(row.cell(&mut tx, "type_id").await.unwrap(), value);
            assert_eq!(
                row.cell(&mut tx, "user_id").await.unwrap(),
                Cell::Id(w.agent.0)
            );
            assert_eq!(row.related(&mut tx, "tag_ids").await.unwrap().ids(), [tag]);
        }
        set(
            &mut tx,
            "helpdesk.ticket",
            ticket,
            "team_id",
            Cell::Id(w.support),
        )
        .await
        .unwrap();
        assert!(row.related(&mut tx, "tag_ids").await.unwrap().is_empty());
        assert_eq!(
            row.cell(&mut tx, "type_id").await.unwrap(),
            Cell::Id(problem)
        );

        // One import by the type's database ID, one by its external ID, one by its name, one
        // without a type.
        let team = w.desk.to_string();
        for (fields, value) in [
            (["name", "team_id/.id", "type_id/.id"], problem.to_string()),
            (
                ["name", "team_id/.id", "type_id/id"],
                "earlier_desk.type_problem".into(),
            ),
            (["name", "team_id/.id", "type_id"], "Question".into()),
            (["name", "team_id/.id", "type_id"], String::new()),
        ] {
            let answer = load(
                &mut tx,
                &fields,
                &["Imported".into(), team.clone(), value.clone()],
            )
            .await;
            assert_eq!(answer["messages"], json!([]), "{value}: {answer}");
        }
        let groups = tx
            .env()
            .records("helpdesk.ticket")
            .unwrap()
            .web_read_group(&mut tx, WebReadGroup::new(Domain::TRUE, ["type_id"]))
            .await
            .unwrap();
        let groups = erp_fields::convert::value_to_json(&groups).unwrap();
        let counts: Vec<_> = groups["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| (group["type_id"].clone(), group["__count"].clone()))
            .collect();
        assert_eq!(
            counts,
            [
                (json!([question, "Question"]), json!(1)),
                (json!([problem, "Problem"]), json!(3)),
                (json!(false), json!(1)),
            ]
        );
        tx.commit().await.unwrap();
        drop(tx);

        // The ticket's internal history names the type.
        let mut tx = start(&w.orm, manager).await;
        let history: Vec<String> = tx
            .query(
                "SELECT tracking::text FROM mail_message WHERE model='helpdesk.ticket' AND res_id=$1
                 AND tracking IS NOT NULL",
                &[&ticket],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
        assert!(
            history.iter().any(|entry| entry.contains("Problem")),
            "{history:?}"
        );
        drop(tx);

        // A type in use stays on its tickets: it can be archived, not deleted.
        let mut tx = start(&w.orm, manager).await;
        let used = browse(&tx, "helpdesk.type", problem);
        assert!(
            tx.savepoint(async move |tx| used.unlink(tx).await)
                .await
                .is_err()
        );
        set(
            &mut tx,
            "helpdesk.type",
            problem,
            "active",
            Cell::Bool(false),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = start(&w.orm, w.agent.0).await;
        let row = browse(&tx, "helpdesk.ticket", ticket);
        let kept = row.related(&mut tx, "type_id").await.unwrap();
        assert_eq!(
            kept.cell(&mut tx, "name").await.unwrap(),
            Cell::Str("Problem".into())
        );
        // An archived type is no longer offered by name, but old cases can still be given its
        // database or external ID.
        for (field, value, accepted) in [
            ("type_id", "Problem".to_owned(), false),
            ("type_id/.id", problem.to_string(), true),
            ("type_id/id", "earlier_desk.type_problem".to_owned(), true),
        ] {
            let answer = load(
                &mut tx,
                &["name", "team_id/.id", field],
                &["Old case".into(), team.clone(), value],
            )
            .await;
            assert_eq!(answer["messages"] == json!([]), accepted, "{answer}");
            if accepted {
                let imported = answer["ids"][0].as_i64().unwrap();
                let imported = browse(&tx, "helpdesk.ticket", imported);
                assert_eq!(
                    imported.cell(&mut tx, "type_id").await.unwrap(),
                    Cell::Id(problem),
                    "{field}"
                );
            }
        }
    });
}
