// SPDX-License-Identifier: MIT OR Apache-2.0
//! Exercise the execution queue through an ordinary salesperson's installed access rules.
use super::*;
use erp_fields::{Date, convert::value_to_json};
use erp_orm::UserId;
use serde_json::Value as Json;

async fn open_queue(tx: &mut Transaction) -> erp_fields::Result<Json> {
    let result = tx
        .env()
        .records("erx.execution")?
        .call::<_, Value>(tx, "preview", ())
        .await?;
    Ok(value_to_json(&result).unwrap())
}

async fn overview(tx: &mut Transaction) -> erp_fields::Result<Json> {
    let value = tx
        .env()
        .records("erx.work")?
        .call::<_, Value>(tx, "erp_erx_work", ())
        .await?;
    value_to_json(&value)
}

async fn open_source(tx: &mut Transaction, key: &str) -> erp_fields::Result<Json> {
    let args = (key.to_owned(),);
    let value = tx
        .savepoint(async move |tx| {
            tx.env()
                .records("erx.work")?
                .call::<_, Value>(tx, "erp_erx_work_action", args)
                .await
        })
        .await?;
    value_to_json(&value)
}

async fn schedule(tx: &mut Transaction, order: i64, revision: &str) -> erp_fields::Result<Json> {
    let args = (order, revision.to_owned());
    let result = tx
        .savepoint(async move |tx| {
            tx.env()
                .records("erx.execution")?
                .call::<_, Value>(tx, "action_schedule", args)
                .await
        })
        .await?;
    Ok(value_to_json(&result).unwrap())
}

async fn quote(tx: &mut Transaction, w: &World, owner: i64, days: i32, sent: bool) -> i64 {
    let today = Date::context_today("UTC").unwrap();
    let vals = RawVals::new()
        .set_cell("user_id", Cell::Id(owner))
        .set_cell(
            "validity_date",
            Cell::Date(Date::from_days(today.days() + days)),
        );
    let r = order(tx, w, vals).await;
    if sent {
        act(tx, &r, "action_quotation_sent").await.unwrap();
    }
    r.ids()[0]
}

#[test]
fn erx_rechecks_quotation_scope_and_records_one_internal_follow_up_per_cycle() {
    run(async {
        let (db, system, base) = cloned_sale_system().await;
        assert!(base.registry().model("erx.execution").is_none());
        let loaded = Box::pin(system.button_immediate_install(
            &system.system_env(Context::new()),
            &[ModuleName::new("erx").unwrap()],
        ))
        .await
        .unwrap();
        assert!(loaded.post_commit.is_clean());
        let installed = loaded.orm;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let seller = user(&mut setup, "erx-seller", "group_sale_salesman").await;
        let peer = user(&mut setup, "erx-peer", "group_sale_salesman").await;
        let outside = user(&mut setup, "sales-only", "group_sale_salesman").await;
        let no_access = user(&mut setup, "no-erx", "group_sale_salesman").await;
        let work = xmlid(&mut setup, "erx", "group_work").await;
        setup
            .env()
            .records("res.users")
            .unwrap()
            .browse([outside])
            .unwrap()
            .write(
                &mut setup,
                RawVals::new().set_commands("group_ids", [Command::link(id(work))]),
            )
            .await
            .unwrap();
        let role = xmlid(&mut setup, "erx", "group_user").await;
        setup
            .env()
            .records("res.users")
            .unwrap()
            .browse([seller, peer])
            .unwrap()
            .write(
                &mut setup,
                RawVals::new().set_commands("group_ids", [Command::link(id(role))]),
            )
            .await
            .unwrap();
        let due = quote(&mut setup, &w, seller, 0, true).await;
        let later = quote(&mut setup, &w, seller, 6, true).await;
        for (owner, days, sent) in [
            (seller, 7, true),
            (seller, -1, true),
            (seller, 0, false),
            (peer, 0, true),
        ] {
            quote(&mut setup, &w, owner, days, sent).await;
        }
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let mut unauthorized = orm.begin(UserId::new(no_access).unwrap()).await.unwrap();
        assert_eq!(
            overview(&mut unauthorized).await.unwrap_err().kind(),
            ErrorKind::Access
        );
        unauthorized.rollback().await.unwrap();
        drop(unauthorized);
        let mut denied = orm.begin(UserId::new(outside).unwrap()).await.unwrap();
        assert!(
            denied
                .has_group(&denied.env(), "erx.group_work")
                .await
                .unwrap()
        );
        let standalone = overview(&mut denied).await.unwrap();
        assert_eq!(standalone["groups"], serde_json::json!([]));
        assert_eq!(
            open_queue(&mut denied).await.unwrap_err().kind(),
            ErrorKind::Access
        );
        denied.rollback().await.unwrap();
        drop(denied);

        let uid = UserId::new(seller).unwrap();
        let mut tx = orm.begin(uid).await.unwrap();
        let view = overview(&mut tx).await.unwrap();
        let groups = view["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0]["key"], "sale_expiring");
        assert_eq!(groups[0]["count"], 1);
        assert!(groups[0].get("ids").is_none());
        let source = open_source(&mut tx, "sale_expiring").await.unwrap();
        assert_eq!(source["res_model"], "sale.order");
        assert_eq!(source["domain"][0], serde_json::json!(["id", "in", [due]]));
        for invalid in ["res.users", "stock_ready", "sale.order.action_confirm"] {
            assert_eq!(
                open_source(&mut tx, invalid).await.unwrap_err().kind(),
                ErrorKind::Validation
            );
        }
        let queue = open_queue(&mut tx).await.unwrap();
        assert_eq!(queue["ready"], 2);
        let rows = queue["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["order_id"], due);
        assert_eq!(rows[0]["priority"], "today");
        assert_eq!(rows[1]["order_id"], later);
        let revision = rows[0]["source_revision"].as_str().unwrap();
        let stale = rows[1]["source_revision"].as_str().unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        let mut other = orm.begin(UserId::new(peer).unwrap()).await.unwrap();
        assert!(schedule(&mut other, due, revision).await.is_err());
        other.rollback().await.unwrap();
        drop(other);
        let mut tx = orm.begin(uid).await.unwrap();
        let orders = tx.env().records("sale.order").unwrap();
        act(&mut tx, &orders.browse([later]).unwrap(), "action_cancel")
            .await
            .unwrap();
        assert!(schedule(&mut tx, later, stale).await.is_err());
        let receipt = schedule(&mut tx, due, revision).await.unwrap();
        let activity = receipt["activity_ref"].as_i64().unwrap();
        let execution = receipt["execution_id"].as_i64().unwrap();
        assert_eq!(receipt["replayed"], false);
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = orm.begin(uid).await.unwrap();
        let replay = schedule(&mut tx, due, revision).await.unwrap();
        assert_eq!(replay["replayed"], true);
        assert_eq!(replay["execution_id"], execution);
        assert_eq!(replay["activity_ref"], activity);
        let queue = open_queue(&mut tx).await.unwrap();
        assert_eq!(queue["scheduled"], 1);
        assert_eq!(queue["ready"], 0);
        let task = tx
            .env()
            .records("mail.activity")
            .unwrap()
            .browse([activity])
            .unwrap();
        assert_eq!(
            task.cell(&mut tx, "user_id").await.unwrap(),
            Cell::Id(seller)
        );
        task.call::<_, ()>(&mut tx, "action_done", ())
            .await
            .unwrap();
        let refreshed = open_queue(&mut tx).await.unwrap();
        assert_eq!(refreshed["completed"], 1);
        let own_receipt = tx
            .env()
            .records("erx.execution")
            .unwrap()
            .browse([execution])
            .unwrap();
        assert_eq!(
            own_receipt.cell(&mut tx, "order_id").await.unwrap(),
            Cell::Id(due)
        );
        let count = tx
            .query(
                "SELECT count(*) FROM erx_execution WHERE order_id=$1",
                &[&due],
            )
            .await
            .unwrap();
        assert_eq!(count[0].get::<_, i64>(0), 1);
        tx.commit().await.unwrap();
        drop(tx);
        let mut changed = orm.begin(uid).await.unwrap();
        let order = changed
            .env()
            .records("sale.order")
            .unwrap()
            .browse([due])
            .unwrap();
        act(&mut changed, &order, "action_cancel").await.unwrap();
        assert_eq!(
            open_source(&mut changed, "sale_expiring")
                .await
                .unwrap_err()
                .kind(),
            ErrorKind::Validation
        );
        changed.rollback().await.unwrap();
        drop(changed);
        let mut edit = orm.begin(uid).await.unwrap();
        let log = edit
            .env()
            .records("erx.execution")
            .unwrap()
            .browse([execution])
            .unwrap();
        let change = RawVals::new().set_cell("name", Cell::Str("Altered".into()));
        assert_eq!(
            log.write(&mut edit, change).await.unwrap_err().kind(),
            ErrorKind::Access
        );
        edit.rollback().await.unwrap();
        drop(edit);
        let mut other = orm.begin(UserId::new(peer).unwrap()).await.unwrap();
        let log = other
            .env()
            .records("erx.execution")
            .unwrap()
            .browse([execution])
            .unwrap();
        assert!(log.cell(&mut other, "activity_ref").await.is_err());
        other.rollback().await.unwrap();
        drop(other);
        drop((base, orm, installed, system));
        db.cleanup().await.unwrap();
    });
}
