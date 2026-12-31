// SPDX-License-Identifier: MIT OR Apache-2.0
//! Owner self-service over the browser's JSON-2 route, with real cookie and
//! bearer authentication. No key material belongs in the response or assertions.
use super::*;
use serde_json::{Value as Json, json};

const LIST: &str = "/erp/json/2/res.users/erp_rpc_keys";
const REVOKE: &str = "/erp/json/2/res.users/erp_revoke_rpc_key";

impl Fixture {
    async fn preferences(&self, cookie: &str, path: &str, args: Json, status: StatusCode) -> Json {
        let (response, body) = self
            .send(
                self.post(path, 171)
                    .header("cookie", cookie)
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::from(args.to_string()))
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status(), status);
        assert!(!String::from_utf8_lossy(&body).contains(self.key.expose()));
        serde_json::from_slice(&body).unwrap()
    }

    async fn unavailable(&self, cookie: &str, id: i64) {
        let refusal = self
            .preferences(cookie, REVOKE, json!({"key_id":id}), StatusCode::FORBIDDEN)
            .await;
        assert_eq!(refusal["message"], "RPC key is unavailable.");
    }
}

#[tokio::test]
async fn only_the_owners_browser_can_list_and_revoke_an_rpc_key() {
    let f = fixture().await;
    // This fixture has new programmatic issuance disabled. The subject must
    // still be able to remove a lost device, even if an admin issued its key.
    let page = f
        .preferences(&f.session, LIST, json!({}), StatusCode::OK)
        .await;
    assert_eq!(page.as_object().unwrap().len(), 6);
    assert_eq!(page["uid"], f.owner_uid);
    assert_eq!(page["login"], "key-user");
    let mut tx = f.h.begin().await.unwrap();
    let db: String = tx
        .query("SELECT current_database()::text", &[])
        .await
        .unwrap()[0]
        .get(0);
    tx.rollback().await.unwrap();
    assert_eq!(page["db"], db);
    assert!(page["expires_at"].as_str().unwrap().ends_with('Z'));
    assert!(page["next"].is_null());
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let item = &page["items"][0];
    assert_eq!(item.as_object().unwrap().len(), 6);
    assert_eq!(item["id"], f.key_id);
    assert_eq!(item["name"], "HTTP integration");
    assert!(item["created_at"].as_str().unwrap().ends_with('Z'));
    assert!(item["expires_at"].as_str().unwrap().ends_with('Z'));
    assert!(item.get("last_used_at").is_some_and(Json::is_null));
    assert_eq!(item["expired"], false);

    let other = f
        .preferences(&f.other_session, LIST, json!({}), StatusCode::OK)
        .await;
    assert_eq!(other["items"], json!([]));
    assert_ne!(other["uid"], page["uid"]);
    assert_eq!(other["login"], "other-user");
    assert_eq!(other["db"], page["db"]);
    f.unavailable(&f.other_session, f.key_id).await;
    f.unavailable(&f.session, 0).await;
    let remove = json!({"key_id": f.key_id});
    // A key cannot manage devices, even alongside the owner's session cookie.
    for (path, args) in [(LIST, json!({})), (REVOKE, remove.clone())] {
        let (response, _) = f
            .send(
                f.post(path, 172)
                    .header("authorization", format!("Bearer {}", f.key.expose()))
                    .header("cookie", &f.session)
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::from(args.to_string()))
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(f.key_count().await, 1);
    assert_eq!(
        f.preferences(&f.session, REVOKE, remove, StatusCode::OK)
            .await,
        true
    );
    f.unavailable(&f.session, f.key_id).await;
    assert_eq!(f.key_count().await, 0);
    let (response, _) = f.send(f.bearer(173).body(Body::from(BODY)).unwrap()).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let (client, connection) =
        f.h.db()
            .config()
            .connect(erp_testkit::tokio_postgres::NoTls)
            .await
            .unwrap();
    tokio::spawn(connection);
    let events = client
        .query(
            "SELECT e->'cause'->>'kind', (e->>'owner')::bigint
           FROM erp_event.ir_audit_entry a, jsonb_array_elements(a.events) e
          WHERE e->>'event'='api_key.revoked' AND (e->>'key_id')::bigint=$1",
            &[&f.key_id],
        )
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].get::<_, String>(0), "owner");
    assert_eq!(events[0].get::<_, i64>(1), f.owner_uid);
}

#[tokio::test]
async fn rpc_preferences_exclude_intake_restricted_agent_service_mcp_and_legacy_credentials() {
    let intake = erp_orm::IntakeAccess::new(erp_orm::IntakeDefinition {
        fields: [("res.partner".into(), vec!["name".into()])].into(),
        origin: None,
        per_minute: None,
    })
    .unwrap();
    let f = fixture_with_intake(Some(intake)).await;
    // Keep the same owner throughout. Removing just the intake marker leaves
    // a bounded user key. The other cases represent separate key audiences.
    for change in [
        None,
        Some("UPDATE res_users_apikeys SET intake_policy=NULL WHERE id=$1"),
        Some(
            "UPDATE res_users_apikeys SET models=NULL,methods=NULL,kind='agent',capabilities='none' WHERE id=$1",
        ),
        Some("UPDATE res_users_apikeys SET kind='service' WHERE id=$1"),
        Some("UPDATE res_users_apikeys SET kind='agent',scope='mcp' WHERE id=$1"),
        Some(
            "UPDATE res_users_apikeys SET kind='user',scope='rpc',capabilities='subject',digest=NULL,legacy_hash='fixture' WHERE id=$1",
        ),
    ] {
        if let Some(sql) = change {
            let mut tx = f.h.begin().await.unwrap();
            assert_eq!(tx.execute(sql, &[&f.key_id]).await.unwrap(), 1);
            tx.commit().await.unwrap();
        }
        let page = f
            .preferences(&f.session, LIST, json!({}), StatusCode::OK)
            .await;
        assert_eq!(page["items"], json!([]));
        f.unavailable(&f.session, f.key_id).await;
        assert_eq!(f.key_count().await, 1);
    }
}

#[tokio::test]
async fn rpc_key_cursor_keeps_expired_and_persistent_devices_distinct() {
    let f = fixture().await;
    let mut tx = f.h.begin().await.unwrap();
    tx.execute(
        "UPDATE res_users_apikeys SET expiration_date=NULL WHERE id=$1",
        &[&f.key_id],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO res_users_apikeys
            (name,user_id,created_by,kind,scope,digest,digest_kid,prefix,read_only,capabilities,expiration_date,create_date)
         SELECT name,user_id,created_by,kind,scope,sha256(('old'||g)::text::bytea),digest_kid,prefix,
                read_only,capabilities,now() AT TIME ZONE 'utc' - interval '1 hour',create_date
           FROM res_users_apikeys, generate_series(1,50) g WHERE id=$1",
        &[&f.key_id],
    ).await.unwrap();
    tx.commit().await.unwrap();
    let page = f
        .preferences(&f.session, LIST, json!({}), StatusCode::OK)
        .await;
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 50);
    assert!(items.iter().all(|item| item["expired"] == true));
    assert_eq!(page["next"], items.last().unwrap()["id"]);
    let end = f
        .preferences(
            &f.session,
            LIST,
            json!({"before":page["next"]}),
            StatusCode::OK,
        )
        .await;
    assert!(end["next"].is_null());
    assert_eq!(end["items"].as_array().unwrap().len(), 1);
    assert_eq!(end["items"][0]["id"], f.key_id);
    assert!(end["items"][0]["expires_at"].is_null());
    assert_eq!(end["items"][0]["expired"], false);
    assert_eq!(
        f.preferences(
            &f.session,
            REVOKE,
            json!({"key_id":page["next"]}),
            StatusCode::OK
        )
        .await,
        true
    );
    f.preferences(
        &f.session,
        LIST,
        json!({"before":-1}),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
}
