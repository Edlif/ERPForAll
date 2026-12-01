// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use erp_sdk::{Records, Transaction, Value};
use serde_json::{Value as Json, json};

async fn button(tx: &mut Transaction, rec: &Records, name: &'static str) -> erp_sdk::Result<Json> {
    let result = rec.call::<(), Value>(tx, name, ()).await?;
    match result {
        Value::Json(v) => Ok(v.as_ref().clone()),
        _ => Err(erp_sdk::Error::invariant("Expected window action.")),
    }
}
fn record(tx: &Transaction, action: &Json) -> Records {
    tx.env()
        .records(action["res_model"].as_str().unwrap())
        .unwrap()
        .browse([action["res_id"].as_i64().unwrap()])
        .unwrap()
}

#[tokio::test]
async fn native_assistant_wizards_publish_the_reviewed_revision_and_preserve_company_acl() {
    let h = Harness::builder([&erp_addon_base::ADDON, &erp_addon_ai_base::ADDON])
        .policy(erp_testkit::FieldPolicy::new().member(7, ["base.group_system"]))
        .build()
        .await
        .unwrap();
    let company = seed_company(&h, "Wizard owner").await;
    for uid in [7, 8] {
        seed_user(&h, uid, company).await;
    }
    let begin = |uid| {
        h.orm().begin_with(
            erp_sdk::UserId::new(uid).unwrap(),
            erp_sdk::Context::new().with_company_id(company),
        )
    };
    let mut tx = begin(7).await.unwrap();
    let payload = |label: &str| {
        json!({"key":"schema_review_fixture","name":label,"description":"Inspect product schema","target":"describe_model","model":"res.partner"}).to_string()
    };
    let wizard = tx
        .env()
        .records("ai.capability.import.wizard")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("kind", Cell::Str("tool".into()))
                    .set_cell("filename", Cell::Str("tool.json".into()))
                    .set_cell(
                        "upload",
                        Cell::Bytes(payload("Review products").into_bytes().into()),
                    ),
            ],
        )
        .await
        .unwrap();
    let preview = button(&mut tx, &wizard, "action_preview").await.unwrap();
    assert_eq!(preview["target"], "new");
    let review = record(&tx, &preview);
    let saved = button(&mut tx, &review, "action_confirm").await.unwrap();
    let capability = record(&tx, &saved);
    let first = button(&mut tx, &capability, "action_open_publish")
        .await
        .unwrap();
    let stale = record(&tx, &first).ids()[0];
    let id = capability.ids()[0];
    let service = tx.env().records("ai.capability").unwrap();
    service
        .call::<_, Value>(
            &mut tx,
            "save_draft",
            ("tool".to_owned(), payload("Changed products")),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let mut tx = begin(7).await.unwrap();
    let review = tx
        .env()
        .records("ai.capability.review.wizard")
        .unwrap()
        .browse([stale])
        .unwrap();
    assert_eq!(
        button(&mut tx, &review, "action_confirm")
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::Validation
    );
    tx.rollback().await.unwrap();

    let mut tx = begin(7).await.unwrap();
    let capability = tx
        .env()
        .records("ai.capability")
        .unwrap()
        .browse([id])
        .unwrap();
    let published = button(&mut tx, &capability, "action_open_publish")
        .await
        .unwrap();
    let review = record(&tx, &published);
    let result = button(&mut tx, &review, "action_confirm").await.unwrap();
    assert_eq!(record(&tx, &result).ids(), [id]);
    let configuration = button(&mut tx, &capability, "action_open_configure")
        .await
        .unwrap();
    let form = record(&tx, &configuration);
    form.write(
        &mut tx,
        RawVals::new().set_cell("override_mode", Cell::Str("enabled".into())),
    )
    .await
    .unwrap();
    assert_eq!(
        button(&mut tx, &form, "action_apply").await.unwrap()["type"],
        "ir.actions.act_window_close"
    );
    let history = button(&mut tx, &capability, "action_open_history")
        .await
        .unwrap();
    assert_eq!(
        history["domain"],
        json!([["capability_id", "=", id], ["company_id", "=", company]])
    );
    tx.commit().await.unwrap();

    let mut other = begin(8).await.unwrap();
    let selected = other
        .env()
        .records("ai.capability")
        .unwrap()
        .browse([id])
        .unwrap();
    assert_eq!(
        button(&mut other, &selected, "action_open_history")
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::Access
    );
    other.rollback().await.unwrap();
    h.cleanup().await.unwrap();
}
