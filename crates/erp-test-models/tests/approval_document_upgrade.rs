// SPDX-License-Identifier: MIT OR Apache-2.0
//! Preserve existing technical request and signature records while opening their schema
//! to business-document requests during the normal base schema step.
#![allow(clippy::unwrap_used, reason = "integration test")]

mod users_support;

use erp_sdk::Transaction;
use users_support::{harness, user_types_and_admin};

async fn required(tx: &mut Transaction, table: &str, column: &str) -> bool {
    tx.query(
        "SELECT attnotnull FROM pg_attribute WHERE attrelid=to_regclass($1) AND attname=$2 AND NOT attisdropped",
        &[&table, &column],
    )
    .await
    .unwrap()[0]
        .get(0)
}

#[tokio::test]
async fn technical_signatures_survive_document_approval_schema_upgrade() {
    let h = harness().await;
    let mut tx = h.begin().await.unwrap();
    let author = user_types_and_admin(&mut tx).await.admin;

    // Recreate the pre-business-document required fields and insert an actually signed receipt.
    tx.batch(
        "ALTER TABLE ir_approval_request ALTER COLUMN requester_id SET NOT NULL,
               ALTER COLUMN revision_id SET NOT NULL, ALTER COLUMN request_key SET NOT NULL,
               ALTER COLUMN binding SET NOT NULL, ALTER COLUMN expires_at SET NOT NULL;
              ALTER TABLE ir_approval_decision ALTER COLUMN decided_at SET NOT NULL",
    )
    .await
    .unwrap();
    let policy: i64 = tx
        .query(
            "INSERT INTO ir_approval_policy(name,active,principal_kind,effect,outcome)
         VALUES('Technical change',true,'user','write','approve') RETURNING id",
            &[],
        )
        .await
        .unwrap()[0]
        .get(0);
    let receipt: i64 = tx.query(
        "INSERT INTO ir_approval_request(
           requester_id,decider_id,request_key,binding,payload,target_model,target_method,
           revision_id,companies,excluded,current_step,state,expires_at)
         VALUES($1,$2,'old-key','binding','digest','res.partner','write',$3,'[]','[]',1,'approved',now())
         RETURNING id",
        &[&author, &erp_sdk::SUPERUSER_ID.get(), &policy],
    ).await.unwrap()[0].get(0);
    tx.execute(
        "INSERT INTO ir_approval_decision(request_id,position,reviewer_id,approved,decided_at)
         VALUES($1,1,$2,true,'2026-01-02 03:04:05+00')",
        &[&receipt, &erp_sdk::SUPERUSER_ID.get()],
    )
    .await
    .unwrap();

    tx.init_models(&[]).await.unwrap();
    for field in [
        "revision_id",
        "requester_id",
        "request_key",
        "binding",
        "expires_at",
    ] {
        assert!(
            !required(&mut tx, "ir_approval_request", field).await,
            "{field}"
        );
    }
    assert!(!required(&mut tx, "ir_approval_decision", "decided_at").await);
    let row = tx.query(
        "SELECT r.revision_id,r.payload,d.reviewer_id,d.approved,d.decided_at='2026-01-02 03:04:05+00'::timestamptz
         FROM ir_approval_request r JOIN ir_approval_decision d ON d.request_id=r.id
         WHERE r.id=$1 AND r.document_id IS NULL AND r.state='approved'",
        &[&receipt],
    ).await.unwrap();
    assert_eq!(row.len(), 1);
    assert_eq!(row[0].get::<_, i64>(0), policy);
    assert_eq!(row[0].get::<_, &str>(1), "digest");
    assert_eq!(row[0].get::<_, i64>(2), erp_sdk::SUPERUSER_ID.get());
    assert!(row[0].get::<_, bool>(3));
    assert!(row[0].get::<_, bool>(4));
    let projection = tx.query(
        "SELECT v.policy_name,v.is_document,v.payload_sha256,s.state,s.reason,s.decider_name IS NOT NULL
           FROM approval_request_view v JOIN approval_request_stage s ON s.request_id=v.id WHERE v.id=$1",
        &[&receipt],
    ).await.unwrap();
    assert_eq!(projection.len(), 1);
    assert_eq!(projection[0].get::<_, &str>(0), "Technical change");
    assert!(!projection[0].get::<_, bool>(1));
    assert_eq!(projection[0].get::<_, &str>(2), "digest");
    assert_eq!(projection[0].get::<_, &str>(3), "approved");
    assert_eq!(projection[0].get::<_, Option<String>>(4), None);
    assert!(projection[0].get::<_, bool>(5));
    // An unbound request cannot be misclassified as a business document by a NULL CHECK.
    assert!(
        tx.savepoint(async |tx| {
            tx.execute(
                "UPDATE ir_approval_request SET revision_id=NULL WHERE id=$1",
                &[&receipt],
            )
            .await
        })
        .await
        .is_err()
    );
    tx.rollback().await.unwrap();
    h.cleanup().await.unwrap();
}
