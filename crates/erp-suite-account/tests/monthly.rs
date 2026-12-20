// SPDX-License-Identifier: MIT OR Apache-2.0
//! Monthly document storage requires an offline owner migration.
#![allow(clippy::unwrap_used, clippy::panic, reason = "integration assertions")]
#[path = "../../erp-cli/tests/support/accounting.rs"]
mod accounting;

use erp_sdk::SUPERUSER_ID;

#[test]
fn ordinary_sync_preserves_public_keys_and_adopts_only_migrated_tables() {
    accounting::big_stack(check_storage);
}

async fn check_storage() {
    let (db, orm) = accounting::install().await;
    let client = db.client().await.unwrap();
    let models =
        ["account.move", "account.move.line"].map(|name| orm.registry().model(name).unwrap().id);
    let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
    tx.init_models(&models).await.unwrap();
    tx.commit().await.unwrap();
    let keys = client
        .query(
            "SELECT FROM pg_constraint WHERE conrelid IN ('public.account_move'::regclass,
                 'public.account_move_line'::regclass) AND contype='p'
                 AND pg_get_constraintdef(oid)='PRIMARY KEY (id)'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(keys.len(), 2);
    client
        .batch_execute(include_str!("../../erp-orm/src/partition/monthly.sql"))
        .await
        .unwrap();
    // Convert only the document. Force sync to rebuild its line reference.
    client
        .batch_execute(
            "SELECT erp_keys.convert('account_move','date',
                 '{full_reversal_of_id,state}','{account_move_full_reversal}');
             DO $$ DECLARE fk name;
             BEGIN
                 SELECT c.conname INTO STRICT fk FROM pg_constraint c
                 JOIN pg_attribute a ON a.attrelid=c.conrelid AND a.attnum=c.conkey[1]
                 WHERE c.conrelid='public.account_move_line'::regclass AND a.attname='move_id'
                   AND c.contype='f' AND c.confrelid='erp_keys.account_move'::regclass;
                 EXECUTE format('ALTER TABLE public.account_move_line DROP CONSTRAINT %I',fk);
             END $$;",
        )
        .await
        .unwrap();
    for _ in 0..2 {
        let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
        tx.init_models(&models).await.unwrap();
        tx.commit().await.unwrap();
        client
            .query_one(
                "SELECT c.oid FROM pg_constraint c
                 JOIN pg_attribute a ON a.attrelid=c.conrelid AND a.attnum=c.conkey[1]
                 WHERE c.conrelid='public.account_move_line'::regclass AND a.attname='move_id'
                   AND c.contype='f' AND c.confrelid='erp_keys.account_move'::regclass
                   AND c.convalidated AND pg_get_partkeydef(c.conrelid) IS NULL",
                &[],
            )
            .await
            .unwrap();
    }
}
