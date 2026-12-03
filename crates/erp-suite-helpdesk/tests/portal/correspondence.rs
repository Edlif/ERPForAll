// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

async fn restore(
    tx: &mut Transaction,
    ticket: i64,
    messages: &Json,
) -> erp_fields::Result<Vec<i64>> {
    tx.env()
        .records("helpdesk.ticket")?
        .browse([ticket])?
        .call(tx, "restore_public_text", (messages.to_string(),))
        .await
}

pub(super) async fn check(
    orm: &Orm,
    ticket: i64,
    manager: i64,
    agent: i64,
    customer: i64,
    outsider: i64,
    contact: i64,
) {
    let mut messages: Vec<Json> = (0..52)
        .map(|index| {
            serde_json::json!({
                "source_key": format!("public-{index}"),"author":"Original public author",
                "author_partner_id":contact,
                "occurred_at":format!("2021-06-02 10:{:02}:00",51-index),
                "body":format!("Original message {index}")
            })
        })
        .collect();
    let address = "https://manual.example.test/returns";
    let prefix = format!("📦 {address} ");
    let link_start = prefix.encode_utf16().count();
    messages[0]["body"] = format!("{prefix}{address}").into();
    messages[0]["literal_links"] = serde_json::json!([[link_start, link_start + address.len()]]);
    let batch = Json::Array(messages.clone());
    let mut tx = start(orm, agent).await;
    assert!(restore(&mut tx, ticket, &batch).await.is_err());
    drop(tx);
    let mut tx = start(orm, manager).await;
    let locked = restore(&mut tx, ticket, &batch).await.unwrap();
    let mut other = start(orm, manager).await;
    assert!(restore(&mut other, ticket, &batch).await.is_err());
    drop(other);
    tx.rollback().await.unwrap();
    drop(tx);
    let mut tx = start(orm, manager).await;
    let ids = restore(&mut tx, ticket, &batch).await.unwrap();
    assert_eq!(ids.len(), locked.len());
    assert_eq!(restore(&mut tx, ticket, &batch).await.unwrap(), ids);
    let mut omitted = messages[0].clone();
    omitted.as_object_mut().unwrap().remove("literal_links");
    assert!(
        restore(&mut tx, ticket, &serde_json::json!([omitted]))
            .await
            .is_err()
    );
    for (body, ranges) in [
        (
            format!("📦{address}"),
            serde_json::json!([[1, address.len() + 2]]),
        ),
        (
            address.to_owned(),
            serde_json::json!([[0, address.len()], [0, address.len()]]),
        ),
        (
            address.to_owned(),
            serde_json::json!([[0, address.len() + 1]]),
        ),
        (
            "https://user@example.test/private".to_owned(),
            serde_json::json!([[0, 33]]),
        ),
        (
            "http://example.test".to_owned(),
            serde_json::json!([[0, 19]]),
        ),
    ] {
        let mut invalid = messages[0].clone();
        invalid["source_key"] = "invalid-original-link".into();
        invalid["body"] = body.into();
        invalid["literal_links"] = ranges;
        assert!(
            restore(&mut tx, ticket, &serde_json::json!([invalid]))
                .await
                .is_err()
        );
    }
    let mut unknown = messages[0].clone();
    unknown["parent_private_note"] = "private evidence".into();
    assert!(
        restore(&mut tx, ticket, &serde_json::json!([unknown]))
            .await
            .is_err()
    );
    let mut conflict = messages[0].clone();
    conflict["author"] = "Changed public author".into();
    let mut pending = messages[0].clone();
    pending["source_key"] = "should-roll-back".into();
    assert!(
        restore(&mut tx, ticket, &serde_json::json!([pending, conflict]))
            .await
            .is_err()
    );
    let count: i64 = tx
        .query(
            "SELECT count(*) FROM helpdesk_update WHERE ticket_id=$1",
            &[&ticket],
        )
        .await
        .unwrap()[0]
        .get(0);
    assert_eq!(count, 52);
    let side_effects:i64=tx.query("SELECT (SELECT count(*) FROM mail_message WHERE model='helpdesk.ticket' AND res_id=$1)+(SELECT count(*) FROM helpdesk_sla_cycle WHERE ticket_id=$1)",&[&ticket]).await.unwrap()[0].get(0);
    assert_eq!(side_effects, 0);
    tx.commit().await.unwrap();
    drop(tx);
    let mut tx = start(orm, customer).await;
    let detail = call(&mut tx, "portal_detail", &[("ticket_id", ticket.into())])
        .await
        .unwrap();
    let first = detail["events"].as_array().unwrap();
    assert_eq!(first.len(), 50);
    for (i, msg) in first.iter().enumerate() {
        assert_eq!(msg["id"], ids[i]);
        assert_eq!(msg["body"], messages[i]["body"]);
        assert_eq!(msg.get("literal_links"), messages[i].get("literal_links"));
        assert_eq!(msg["at"], messages[i]["occurred_at"]);
        assert_eq!(msg["author"], "Original public author");
        assert!(msg.get("source_key").is_none());
        assert!(msg.get("author_partner_id").is_none());
    }
    let page = call(
        &mut tx,
        "public_history",
        &[("ticket_id", ticket.into()), ("before_id", ids[49].into())],
    )
    .await
    .unwrap();
    let next = page["events"].as_array().unwrap();
    assert_eq!(next.len(), 2);
    assert_eq!(next[0]["id"], ids[50]);
    assert_eq!(next[1]["id"], ids[51]);
    assert!(restore(&mut tx, ticket, &batch).await.is_err());
    drop(tx);
    let mut tx = start(orm, outsider).await;
    assert!(
        call(
            &mut tx,
            "public_history",
            &[("ticket_id", ticket.into()), ("before_id", ids[49].into())]
        )
        .await
        .is_err()
    );
    drop(tx);
    let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
    let event = tx
        .env()
        .records("helpdesk.update")
        .unwrap()
        .browse([ids[0]])
        .unwrap();
    assert!(
        event
            .write(
                &mut tx,
                RawVals::new().set_cell("body", Cell::Str("Different".into()))
            )
            .await
            .is_err()
    );
    assert!(event.unlink(&mut tx).await.is_err());
}
