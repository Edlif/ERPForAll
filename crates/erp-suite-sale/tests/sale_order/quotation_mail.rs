// SPDX-License-Identifier: MIT OR Apache-2.0
//! Send by Email on a quotation, up to the answer the dialog shows.
use std::sync::Arc;

use erp_addon_base::report_job::{PrintableReport, RenderedChunk, ReportBackend, install_backend};
use erp_orm::UserId;
use erp_sdk::report::DocTree;
use erp_sdk::{BoxFuture, Error, Result};

use super::*;

/// Lays every document out as the same bytes; the send uses nothing else of the report runtime.
struct Pages;

fn unused<T: Send + 'static>() -> BoxFuture<'static, Result<T>> {
    Box::pin(async { Err(Error::user("not part of this test")) })
}

impl ReportBackend for Pages {
    fn reports<'a>(
        &'a self,
        _tx: &'a mut Transaction,
        _model: &'a str,
    ) -> BoxFuture<'a, Result<Vec<PrintableReport>>> {
        unused()
    }
    fn check<'a>(
        &'a self,
        _tx: &'a mut Transaction,
        _report: &'a str,
        _model: &'a str,
        _ids: &'a [i64],
    ) -> BoxFuture<'a, Result<PrintableReport>> {
        unused()
    }
    fn download_url(&self, _report: &str, _ids: &[i64]) -> Result<String> {
        Err(Error::user("not part of this test"))
    }
    fn render<'a>(
        &'a self,
        _tx: &'a mut Transaction,
        _job: i64,
        _report: &'a str,
        _ids: &'a [i64],
    ) -> BoxFuture<'a, Result<RenderedChunk>> {
        unused()
    }
    fn layout(&self, _document: DocTree) -> BoxFuture<'_, Result<Vec<u8>>> {
        Box::pin(async { Ok(b"%PDF-1.7".to_vec()) })
    }
    fn merge<'a>(
        &'a self,
        _tx: &'a mut Transaction,
        _job: i64,
        _name: &'a str,
        _parts: &'a [i64],
    ) -> BoxFuture<'a, Result<i64>> {
        unused()
    }
}

#[test]
fn a_sent_quotation_answers_with_a_success_notice_the_dialog_accepts() {
    run(async {
        install_backend(Arc::new(Pages)).unwrap();
        let (db, installed) = cloned_sale().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        admin(&mut setup).await;
        let world = world(&mut setup).await;
        let quote = new_order(&mut setup, &world).await.int().unwrap();
        let seller = user(&mut setup, "seller", "group_sale_manager").await;
        setup.commit().await.unwrap();
        drop(setup);

        let orm = policy_orm(&db, &installed).await;
        let mut tx = orm.begin(UserId::new(seller).unwrap()).await.unwrap();
        let env = tx.env().with_company(world.company).unwrap();
        let quote = env.records("sale.order").unwrap().browse([quote]).unwrap();
        let Value::Json(dialog) = quote
            .call::<_, Value>(&mut tx, "action_prepare_quotation_email", ())
            .await
            .unwrap()
        else {
            panic!("expected quotation composer")
        };
        let dialog = env
            .records("sale.quotation.send")
            .unwrap()
            .browse([dialog["res_id"].as_i64().unwrap()])
            .unwrap();
        let body = text(&mut tx, &dialog, "body").await;
        let company = env
            .records("res.company")
            .unwrap()
            .browse([world.company])
            .unwrap();
        let company = text(&mut tx, &company, "name").await;
        assert!(
            body.contains(&format!("\n\nBest regards,\nseller\n{company}")),
            "{body}"
        );
        let recipient = RawVals::new().set_cell("email_to", Cell::Str("buyer@example.test".into()));
        dialog.write(&mut tx, recipient).await.unwrap();

        // The web client passes the button's answer to the normalizer as it is.
        let sent: Value = dialog.call(&mut tx, "action_send_mail", ()).await.unwrap();
        let Value::Json(answer) = &sent else {
            panic!("expected a notice")
        };
        assert_eq!(
            answer["source_record"],
            serde_json::json!({"res_model": "sale.order", "res_id": quote.int().unwrap()}),
            "the Assistant links the sent email to the quotation by this record"
        );
        let shown: Value = env
            .records("sale.quotation.send")
            .unwrap()
            .call(&mut tx, "erp_normalize_action_result", (1_u64, sent))
            .await
            .expect("the dialog accepts the answer of a sent quotation");
        let Value::Json(shown) = shown else {
            panic!("expected a web action envelope")
        };
        assert_eq!(
            shown["result"],
            serde_json::json!({
                "kind": "notification", "title": null, "level": "success", "then_close": true,
                "message": "Quotation queued for buyer@example.test.",
            })
        );
        assert_eq!(text(&mut tx, &quote, "state").await, "sent");
        let queued = tx
            .query("SELECT count(*) FROM mail_outgoing", &[])
            .await
            .unwrap()[0]
            .get::<_, i64>(0);
        assert_eq!(queued, 1);
        tx.rollback().await.unwrap();
    });
}
