// SPDX-License-Identifier: MIT OR Apache-2.0
//! Monthly document storage requires an offline owner migration.
#![allow(clippy::unwrap_used, clippy::panic, reason = "integration assertions")]
#[path = "../../erp-cli/tests/support/accounting.rs"]
mod accounting;

use erp_sdk::SUPERUSER_ID;

// Deliberately invalid declarations local to this test binary.
erp_sdk::monthly_table!("account.account", "name");
erp_sdk::monthly_table!("res.company", "create_date");
erp_sdk::monthly_table!("res.company", "write_date");

#[test]
fn ordinary_sync_preserves_public_keys_and_adopts_only_migrated_tables() {
    accounting::big_stack(check_storage);
}

async fn check_storage() {
    let (db, orm) = accounting::install().await;
    let client = db.client().await.unwrap();
    let registry = orm.registry();
    assert!(erp_orm::monthly_migration_sql(registry, "missing.model").is_err());
    assert!(erp_orm::monthly_migration_sql(registry, "res.partner").is_err());
    assert!(
        erp_orm::monthly_migration_sql(registry, "account.account")
            .unwrap_err()
            .message()
            .contains("Invalid monthly storage fields")
    );
    assert!(
        erp_orm::monthly_migration_sql(registry, "res.company")
            .unwrap_err()
            .message()
            .contains("Conflicting partition")
    );
    let migration = erp_orm::monthly_migration_sql(registry, "account.move").unwrap();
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
    client.batch_execute(&migration).await.unwrap();
    client
        .batch_execute(
            "DO $$ DECLARE fk name;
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
    drop(tx);
    drop(client);
    drop(orm);
    db.cleanup().await.unwrap();
}
