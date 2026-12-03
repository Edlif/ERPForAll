// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

async fn listed(tx: &mut Transaction, id: i64) -> bool {
    let page = call(tx, "portal_index", &[("before_id", 0.into())])
        .await
        .unwrap();
    page["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["id"] == id)
}

pub(super) async fn check(
    orm: &Orm,
    header: &Json,
    manager: i64,
    other_manager: i64,
    customer: i64,
    outsiders: [i64; 2],
) {
    let mut source = header.clone();
    source["key"] = "old-archive".into();
    source["reference"] = "ARCHIVE-10".into();
    source["active"] = false.into();
    source["portal_named_only"] = true.into();
    let original = [("original", Value::Str(source.to_string().into()))];
    let mut tx = start(orm, manager).await;
    let id = call(&mut tx, "restore_closed_history", &original)
        .await
        .unwrap()
        .as_i64()
        .unwrap();
    assert_eq!(
        call(&mut tx, "restore_closed_history", &original)
            .await
            .unwrap(),
        id
    );
    let model = tx.env().records("helpdesk.ticket").unwrap();
    let by_id = erp_sdk::Domain::field("id").unwrap().eq(id);
    assert!(model.search(&mut tx, &by_id).await.unwrap().is_empty());
    assert_eq!(
        model
            .search_with(
                &mut tx,
                &by_id,
                &erp_orm::SearchOptions::new().active_test(false)
            )
            .await
            .unwrap()
            .ids(),
        &[id]
    );
    assert_eq!(
        model
            .browse([id])
            .unwrap()
            .cell(&mut tx, "active")
            .await
            .unwrap(),
        Cell::Bool(false)
    );
    let grant = create(
        &mut tx,
        "helpdesk.portal.ticket.grant",
        RawVals::new()
            .set_cell("ticket_id", Cell::Id(id))
            .set_cell(
                "contact_id",
                Cell::Id(header["partner_id"].as_i64().unwrap()),
            )
            .set_cell("listed", Cell::Bool(true))
            .set_cell("can_reply", Cell::Bool(true))
            .set_cell("can_reopen", Cell::Bool(true))
            .set_cell("can_rate", Cell::Bool(true)),
    )
    .await;
    tx.commit().await.unwrap();
    drop(tx);

    let arg = [("ticket_id", Value::Int(id))];
    let mut tx = start(orm, customer).await;
    assert!(!listed(&mut tx, id).await);
    let detail = call(&mut tx, "portal_detail", &arg).await.unwrap();
    for key in ["can_reply", "can_rate", "can_reopen"] {
        assert_eq!(detail[key], false);
    }
    assert_eq!(
        call(&mut tx, "portal_reopen", &arg)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::Access
    );
    assert_eq!(
        call(
            &mut tx,
            "portal_rate",
            &[arg[0].clone(), ("stars", 5.into())]
        )
        .await
        .unwrap_err()
        .kind(),
        ErrorKind::Access
    );
    drop(tx);
    for outsider in outsiders {
        let mut tx = start(orm, outsider).await;
        assert!(!listed(&mut tx, id).await);
        assert_eq!(
            call(&mut tx, "portal_detail", &arg)
                .await
                .unwrap_err()
                .kind(),
            ErrorKind::Access
        );
    }
    let mut tx = start(orm, other_manager).await;
    let foreign = tx.env().records("helpdesk.ticket").unwrap();
    assert!(
        foreign
            .search_with(
                &mut tx,
                &by_id,
                &erp_orm::SearchOptions::new().active_test(false)
            )
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        foreign
            .browse([id])
            .unwrap()
            .check_access(&mut tx, Operation::Read)
            .await
            .is_err()
    );
    drop(tx);

    let mut tx = start(orm, manager).await;
    let ticket = tx
        .env()
        .records("helpdesk.ticket")
        .unwrap()
        .browse([id])
        .unwrap();
    ticket.action_unarchive(&mut tx).await.unwrap();
    tx.commit().await.unwrap();
    drop(tx);
    let mut tx = start(orm, customer).await;
    assert!(listed(&mut tx, id).await);
    assert_eq!(
        call(&mut tx, "portal_detail", &arg).await.unwrap()["can_reopen"],
        true
    );
    drop(tx);
    let mut tx = start(orm, manager).await;
    let ticket = tx
        .env()
        .records("helpdesk.ticket")
        .unwrap()
        .browse([id])
        .unwrap();
    ticket.action_archive(&mut tx).await.unwrap();
    ticket.action_archive(&mut tx).await.unwrap();
    let effects:i64=tx.query("SELECT (SELECT count(*) FROM mail_message WHERE model='helpdesk.ticket' AND res_id=$1)+(SELECT count(*) FROM helpdesk_update WHERE ticket_id=$1)+(SELECT count(*) FROM helpdesk_sla_cycle WHERE ticket_id=$1)",&[&id]).await.unwrap()[0].get(0);
    assert_eq!(effects, 0);
    tx.env()
        .records("helpdesk.portal.ticket.grant")
        .unwrap()
        .browse([grant])
        .unwrap()
        .unlink(&mut tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    drop(tx);
    let mut tx = start(orm, customer).await;
    assert_eq!(
        call(&mut tx, "portal_detail", &arg)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::Access
    );
}
