// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use erp_addon_base::attachments::{StageRequest, Uploader};
use erp_orm::{GenerationAttachment, UserId};
use erp_sdk::blob::{AttachmentLimits, AttachmentRuntime, MemoryStore};
use std::sync::Arc;

async fn person(tx: &mut Transaction, name: &str, group: i64, company: i64) -> i64 {
    create(
        tx,
        "res.users",
        RawVals::new()
            .set_cell("name", Cell::Str(name.into()))
            .set_cell("login", Cell::Str(name.into()))
            .set_cell("company_id", Cell::Id(company))
            .set_commands(
                "company_ids",
                [Command::link(RecId::from_real(company).unwrap())],
            )
            .set_commands(
                "group_ids",
                [Command::link(RecId::from_real(group).unwrap())],
            ),
    )
    .await
    .int()
    .unwrap()
}
async fn stage(orm: &Orm, uid: i64, company: i64, bytes: &[u8]) -> String {
    let env = orm.env(
        UserId::new(uid).unwrap(),
        Context::new().with_company_id(company),
    );
    Uploader::new(orm)
        .stage(
            &env,
            &mut std::io::Cursor::new(bytes),
            StageRequest::named("receipt.txt"),
        )
        .await
        .unwrap()
        .id
        .as_str()
        .to_owned()
}
async fn bind(tx: &mut Transaction, id: i64, token: &str) -> erp_fields::Result<i64> {
    tx.env()
        .records("hr.expense.history.receipt")?
        .browse([id])?
        .call(tx, "restore_upload", (token.to_owned(),))
        .await
}
#[test]
fn a_staged_receipt_survives_rollback_and_streams_only_to_its_owner() {
    run(|| async {
        let (db, installed) = installed(&["hr_expense"], true).await;
        let mut admin = installed.begin(SUPERUSER_ID).await.unwrap();
        let company = external(&mut admin, "base", "main_company").await;
        ensure_admin(&mut admin, company).await;
        let internal = external(&mut admin, "base", "group_user").await;
        let importer = external(&mut admin, "hr_expense", "group_history_importer").await;
        let operator = person(&mut admin, "history-operator", importer, company).await;
        let owner = person(&mut admin, "receipt-owner", internal, company).await;
        let outsider = person(&mut admin, "second-employee", internal, company).await;
        let employee = external(&mut admin, "hr", "hr_demo_emp_nadia").await;
        admin
            .env()
            .records("hr.employee")
            .unwrap()
            .browse([employee])
            .unwrap()
            .write(
                &mut admin,
                RawVals::new().set_cell("user_id", Cell::Id(owner)),
            )
            .await
            .unwrap();
        let currency = external(&mut admin, "base", "USD").await;
        let bytes = vec![b'x'; 2 * 1024 * 1024 + 3];
        let digest: String = admin
            .query("SELECT encode(sha256($1::bytea),'hex')", &[&&bytes[..]])
            .await
            .unwrap()[0]
            .get(0);
        admin.commit().await.unwrap();
        drop(admin);
        let policy = ui_orm(&db, &installed).await;
        let registry = policy.registry().clone();
        let runtime = Arc::new(AttachmentRuntime::single(
            "main",
            Arc::new(MemoryStore::new()),
            AttachmentLimits::default(),
        ));
        let orm = policy
            .rebuild(registry.clone())
            .generation_attachment(GenerationAttachment::new(registry, runtime))
            .build()
            .unwrap();
        let begin = |uid| {
            orm.begin_with(
                UserId::new(uid).unwrap(),
                Context::new().with_company_id(company),
            )
        };
        let token = stage(&orm, operator, company, &bytes).await;
        let other_token = stage(&orm, outsider, company, &bytes).await;
        let mut tx = begin(operator).await.unwrap();
        let original = json!({"source_system":"previous","source_key":"travel","name":"Travel report","company_id":company,
            "employee_id":employee,"company_currency_id":currency,"date":"2026-05-01","paid_by":"employee","state":"draft","amount_company":"0",
            "receipts":[{"key":"scan","name":"large.txt","mimetype":"text/plain","size":bytes.len(),"sha256":digest},
            {"key":"mismatch","name":"other.txt","mimetype":"text/plain","size":1,"sha256":digest}]});
        let hid = restore(&mut tx, &original).await.unwrap();
        let result=tx.query("SELECT source_key,id::bigint FROM hr_expense_history_receipt WHERE report_id=$1 ORDER BY source_key",&[&hid]).await.unwrap();
        let (wrong, receipt) = (result[0].get(1), result[1].get(1));
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = begin(operator).await.unwrap();
        assert!(bind(&mut tx, receipt, &other_token).await.is_err());
        assert!(
            bind(&mut tx, wrong, &token)
                .await
                .unwrap_err()
                .to_string()
                .contains("size or SHA-256")
        );
        // Prove failed binding rolled the attachment and staging token back even if the caller commits.
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = begin(operator).await.unwrap();
        assert_eq!(
            tx.query(
                "SELECT count(*) FROM ir_attachment WHERE res_model='hr.expense.history.receipt'",
                &[]
            )
            .await
            .unwrap()[0]
                .get::<_, i64>(0),
            0
        );
        bind(&mut tx, receipt, &token).await.unwrap();
        tx.rollback().await.unwrap();
        drop(tx);
        let mut tx = begin(operator).await.unwrap();
        let file = bind(&mut tx, receipt, &token).await.unwrap();
        let mut competing = begin(operator).await.unwrap();
        assert_eq!(
            bind(&mut competing, receipt, &token)
                .await
                .unwrap_err()
                .kind(),
            erp_fields::ErrorKind::Lock
        );
        competing.rollback().await.unwrap();
        drop(competing);
        assert_eq!(bind(&mut tx, receipt, &token).await.unwrap(), file);
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = begin(operator).await.unwrap();
        assert_eq!(bind(&mut tx, receipt, &token).await.unwrap(), file);
        let f = tx
            .env()
            .records("ir.attachment")
            .unwrap()
            .browse([file])
            .unwrap();
        assert!(
            f.write(&mut tx, RawVals::new().set_cell("res_id", Cell::Id(wrong)))
                .await
                .is_err()
        );
        assert!(f.unlink(&mut tx).await.is_err());
        let share = f
            .call::<_, String>(&mut tx, "erp_share_content", (true, 60_i64))
            .await
            .unwrap_err();
        assert!(share.to_string().contains("unavailable for modification"));
        assert_eq!(
            tx.query(
                "SELECT count(*) FROM ir_attachment WHERE res_model='hr.expense.history.receipt'",
                &[]
            )
            .await
            .unwrap()[0]
                .get::<_, i64>(0),
            1
        );
        drop(tx);
        let mut tx = begin(owner).await.unwrap();
        let r = tx
            .env()
            .records("hr.expense.history.receipt")
            .unwrap()
            .browse([receipt])
            .unwrap();
        let action: Value = r.call(&mut tx, "action_download", ()).await.unwrap();
        let Value::Map(action) = action else {
            panic!("download action")
        };
        assert_eq!(
            action.get("url"),
            Some(&Value::str(format!("/erp/content/{file}?download=true")))
        );
        let content = erp_addon_base::attachments::open(&mut tx, file)
            .await
            .unwrap()
            .read_to_vec(bytes.len() as u64)
            .await
            .unwrap();
        assert_eq!(content, bytes);
        drop(tx);
        let mut tx = begin(outsider).await.unwrap();
        assert!(
            erp_addon_base::attachments::open(&mut tx, file)
                .await
                .is_err()
        );
        assert!(
            tx.env()
                .records("hr.expense.history.receipt")
                .unwrap()
                .browse([receipt])
                .unwrap()
                .call::<_, Value>(&mut tx, "action_download", ())
                .await
                .is_err()
        );
    })
}
