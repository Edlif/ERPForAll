// SPDX-License-Identifier: MIT OR Apache-2.0
//! Current draft payments never change a posted aging cell.
#![allow(clippy::unwrap_used, clippy::panic, reason = "integration assertions")]

#[path = "../../erp-cli/tests/support/accounting.rs"]
mod accounting;

use accounting::*;
use erp_addon_reporting::{export, runtime};
use erp_modules::{InitOptions, ModuleName};
use erp_orm::BeginOptions;
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};
use erp_sdk::{Command, Context, Orm, SUPERUSER_ID, UserId};
use erp_testkit::TestDb;

const ADDON: &str = "account_reporting";

async fn installed() -> (TestDb, Orm) {
    let db = TestDb::builder().pool_size(8).create().await.unwrap();
    let sys = system(&db, None);
    let init = Box::pin(sys.initialize(InitOptions::new().with_skip_auto_install(true)))
        .await
        .unwrap();
    let installation = Box::pin(sys.button_immediate_install(
        &init.orm.env(SUPERUSER_ID, Context::new()),
        &[ModuleName::new(ADDON).unwrap()],
    ))
    .await
    .unwrap();
    (db, installation.orm)
}

async fn bank(tx: &mut Transaction, company: i64, clearing: i64) -> i64 {
    let cash = account(tx, company, "100002", "asset_cash").await;
    let env = tx.env().with_company(company).unwrap();
    let journal = env
        .records("account.journal")
        .unwrap()
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("name", text("Bank"))
                    .set_cell("code", text("BANK"))
                    .set_cell("type", text("bank"))
                    .set_cell("company_id", Cell::Id(company))
                    .set_cell("default_account_id", Cell::Id(cash)),
            ],
        )
        .await
        .unwrap()
        .ids()[0];
    tx.execute(
        "UPDATE account_payment_method_line SET payment_account_id = $2 WHERE journal_id = $1",
        &[&journal, &clearing],
    )
    .await
    .unwrap();
    tx.invalidate_all().await.unwrap();
    journal
}

fn amount(row: &Json, column: usize) -> Decimal {
    num(row["cells"][column]["value"].as_str().unwrap())
}

fn draft_rows(answer: &Json) -> Vec<&Json> {
    answer["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["id"].as_str().unwrap().contains("|group:currency_id~"))
        .collect()
}

async fn read(tx: &mut Transaction, options: &Json) -> Json {
    runtime::report_lines(&tx.env(), tx, options).await.unwrap()
}

#[test]
fn unposted_payments_have_a_separate_currency_total_and_a_scoped_drill() {
    big_stack(planning);
}

async fn planning() {
    let (db, orm) = installed().await;
    let date = d(2024, 2, 1);
    let (mut tx, r) = rupiah_books(&orm, &[(d(2024, 1, 1), "16000")]).await;
    let b = &r.books;
    let ar = xml_id(&mut tx, ADDON, "report_aged_receivable").await;
    let ap = xml_id(&mut tx, ADDON, "report_aged_payable").await;
    let idr = xml_id(&mut tx, "base", "IDR").await;
    let other = other_company(&mut tx, b.company).await;
    let second_bank = journal(&mut tx, other, "B2", "bank", None).await;
    let journal = bank(&mut tx, b.company, b.bank).await;
    let hidden = partner(&mut tx, "Restricted contact").await;
    let invoice = posted_invoice(&mut tx, b, "out_invoice", b.customer, "100000000", date).await;
    posted_invoice(&mut tx, b, "in_invoice", b.vendor, "5000000", date).await;
    let env = tx.env().with_company(b.company).unwrap();
    let vals = RawVals::new()
        .set_cell("date", Cell::Date(date))
        .set_cell("journal_id", Cell::Id(journal));
    let batch = env
        .records("account.batch.payment")
        .unwrap()
        .create(&mut tx, vec![vals.clone()])
        .await
        .unwrap()
        .ids()[0];
    let receipt = |value| {
        vals.clone()
            .set_cell("partner_id", Cell::Id(b.customer))
            .set_cell("amount", Cell::Decimal(num(value)))
    };
    let payments = env.records("account.payment").unwrap();
    let ids = payments
        .create(
            &mut tx,
            vec![
                receipt("10000000").set_cell("batch_payment_id", Cell::Id(batch)),
                receipt("20000000"),
                receipt("7.25").set_cell("currency_id", Cell::Id(r.usd)),
                receipt("81").set_cell("payment_type", text("outbound")),
                receipt("82").set_cell("partner_type", text("supplier")),
                receipt("83"),
                receipt("84"),
                receipt("2000000")
                    .set_cell("partner_type", text("supplier"))
                    .set_cell("payment_type", text("outbound"))
                    .set_cell("partner_id", Cell::Id(b.vendor)),
                receipt("86").set_cell("partner_id", Cell::Id(hidden)),
            ],
        )
        .await
        .unwrap()
        .ids();
    // A rejected import and a payment a record rule will hide. The other company
    // is accessible too, so the report must apply its own company constraint.
    tx.execute(
        "UPDATE account_payment SET state='rejected' WHERE id=$1",
        &[&ids[5]],
    )
    .await
    .unwrap();
    tx.env()
        .with_company(other)
        .unwrap()
        .records("account.payment")
        .unwrap()
        .create(
            &mut tx,
            vec![receipt("85").set_cell("journal_id", Cell::Id(second_bank))],
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let admin = xml_id(&mut tx, "base", "group_system").await;
    user(&mut tx, "planning.admin", b.company, &[admin]).await;
    let reader = xml_id(&mut tx, "account", "group_account_readonly").await;
    let viewer = user(&mut tx, "planning.viewer", b.company, &[reader]).await;
    let staff = user(&mut tx, "planning.staff", b.company, &[]).await;
    tx.env()
        .records("res.users")
        .unwrap()
        .browse([viewer])
        .unwrap()
        .write(
            &mut tx,
            RawVals::new().set_commands("company_ids", vec![Command::link(rec(other))]),
        )
        .await
        .unwrap();
    let model = xml_id(&mut tx, "account", "model_account_payment").await;
    let contact = xml_id(&mut tx, "base", "model_res_partner").await;
    tx.env()
        .records("ir.access")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("name", text("Limited payment visibility"))
                    .set_cell("model_id", Cell::Id(model))
                    .set_cell("operation", text("r"))
                    .set_cell("domain", text(&format!("[('id', '!=', {})]", ids[6]))),
                RawVals::new()
                    .set_cell("name", text("Limited contact visibility"))
                    .set_cell("model_id", Cell::Id(contact))
                    .set_cell("operation", text("r"))
                    .set_cell("domain", text(&format!("[('id', '!=', {hidden})]"))),
            ],
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let policy = policy_orm(&db, &orm).await;
    let viewer = UserId::new(viewer).unwrap();
    let mut tx = policy
        .begin_opts(BeginOptions::new(viewer).read_only("reporting.report.erp_report_lines"))
        .await
        .unwrap();
    let env = tx.env();
    let original = json!({"companies":[b.company], "report":ar, "unfold_all":true});
    let plain = read(&mut tx, &original).await;
    let mut options = original.clone();
    options["provider"] = json!({"draft_payments":true, "interval_days":30});
    let response = runtime::report_options(&env, &mut tx, ar, &options)
        .await
        .unwrap();
    assert_eq!(response["filters"]["draft_payments"], true);
    let options = &response["options"];
    let plan = read(&mut tx, options).await;
    assert_eq!(read(&mut tx, options).await["lines"], plan["lines"]);
    let column = plain["options"]["columns"].as_array().unwrap().len();
    assert_eq!(options["columns"][column]["label"], "draft_payments");
    // Every existing cell, including the overdue invoice and all subtotals, stays identical.
    for (i, line) in plain["lines"].as_array().unwrap().iter().enumerate() {
        let mut posted = plan["lines"][i].clone();
        assert_eq!(
            posted["cells"].as_array_mut().unwrap().pop().unwrap()["kind"],
            "empty"
        );
        assert_eq!(&posted, line);
    }
    assert_eq!(amount(&plan["lines"][0], column - 1), num("100000000"));
    let drafts = draft_rows(&plan);
    assert_eq!(drafts.len(), 4);
    for (currency, expected) in [(idr, "30000000"), (r.usd, "7.25")] {
        let rows: Vec<_> = drafts
            .iter()
            .filter(|row| row["cells"][column]["currency"] == currency)
            .collect();
        assert_eq!(rows.len(), 2);
        assert!(rows[0]["name"].as_str().unwrap().contains("unallocated"));
        for row in rows {
            assert_eq!(amount(row, column), num(expected));
            assert_eq!(row["cells"][column - 1]["kind"], "empty");
        }
    }
    let find = |currency| {
        drafts
            .iter()
            .find(|r| r["kind"] == "detail" && r["cells"][column]["currency"] == currency)
            .unwrap()["id"]
            .as_str()
            .unwrap()
    };
    let key = find(idr);
    let cell = json!({"cell":column});
    let hidden_key = format!("{}~{hidden}", key.rsplit_once('~').unwrap().0);
    assert!(
        runtime::report_drill(&env, &mut tx, options, &hidden_key, &cell)
            .await
            .is_err()
    );
    let drill = runtime::report_drill(&env, &mut tx, options, key, &cell)
        .await
        .unwrap();
    assert_eq!(drill["res_model"], "account.payment");
    let mut found = env
        .records("account.payment")
        .unwrap()
        .search(&mut tx, &Domain::from_json(&drill["domain"]).unwrap())
        .await
        .unwrap()
        .ids();
    found.sort_unstable();
    assert_eq!(found, ids[..2]);
    assert!(
        runtime::report_drill(&env, &mut tx, options, key, &json!({"cell":column-1}))
            .await
            .is_err()
    );
    assert!(
        runtime::report_drill(&env, &mut tx, &original, key, &cell)
            .await
            .is_err()
    );
    let mut historical = options.clone();
    historical["date"] = json!({"preset":"custom", "to":"2024-02-29"});
    let previous = runtime::report_options(&env, &mut tx, ar, &historical)
        .await
        .unwrap();
    assert!(previous["filters"].get("draft_payments").is_none());
    assert_eq!(previous["options"]["columns"], plain["options"]["columns"]);
    assert!(draft_rows(&read(&mut tx, &historical).await).is_empty());
    assert!(
        runtime::report_drill(&env, &mut tx, &historical, key, &cell)
            .await
            .is_err()
    );
    let payable = json!({"companies":[b.company],"report":ap,"provider":{"draft_payments":true}});
    let bills = read(&mut tx, &payable).await;
    let to_pay = draft_rows(&bills);
    assert_eq!(to_pay.len(), 2);
    assert_eq!(amount(to_pay[1], column), num("2000000"));
    let action = runtime::report_drill(
        &env,
        &mut tx,
        &payable,
        to_pay[1]["id"].as_str().unwrap(),
        &cell,
    )
    .await
    .unwrap();
    assert_eq!(
        env.records("account.payment")
            .unwrap()
            .search(&mut tx, &Domain::from_json(&action["domain"]).unwrap())
            .await
            .unwrap()
            .ids(),
        [ids[7]]
    );
    let export_request = json!({"report": ar, "options":options, "format":"xlsx"}).to_string();
    let export = export::prepare(&mut tx, export_request.as_bytes())
        .await
        .unwrap();
    assert!(export.xlsx().unwrap().bytes.starts_with(b"PK"));
    let document = export.document().unwrap();
    for printed in [
        "Unposted drafts",
        "IDR total",
        "USD total",
        "100,000,000",
        "30,000,000",
        "7.25",
    ] {
        assert!(
            document
                .nodes()
                .iter()
                .any(|node| matches!(node, erp_sdk::report::Node::Text(t) if t.contains(printed))),
            "Missing {printed} in the PDF document"
        );
    }
    tx.commit().await.unwrap();

    let mut tx = policy.begin(UserId::new(staff).unwrap()).await.unwrap();
    assert!(
        runtime::report_lines(&tx.env(), &mut tx, options)
            .await
            .is_err()
    );
    assert!(
        runtime::report_drill(&tx.env(), &mut tx, options, key, &cell)
            .await
            .is_err()
    );
    assert!(
        export::prepare(&mut tx, export_request.as_bytes())
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();

    // Cancel a batch member and post an unallocated receipt. The invoice itself
    // is still open for the full amount until somebody reconciles it.
    let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
    try_call(
        &payments.browse([ids[0]]).unwrap(),
        &mut tx,
        "action_cancel",
    )
    .await
    .unwrap();
    try_call(&payments.browse([ids[1]]).unwrap(), &mut tx, "action_post")
        .await
        .unwrap();
    assert_eq!(
        decimal(&invoice, &mut tx, "amount_residual").await,
        num("100000000")
    );
    tx.commit().await.unwrap();
    let mut tx = policy.begin(viewer).await.unwrap();
    let refreshed = read(&mut tx, options).await;
    assert_eq!(draft_rows(&refreshed).len(), 2);
    assert_eq!(amount(draft_rows(&refreshed)[1], column), num("7.25"));
    assert!(
        runtime::report_drill(&tx.env(), &mut tx, options, key, &cell)
            .await
            .is_err()
    );
    let ordinary = read(&mut tx, &original).await;
    assert_eq!(
        refreshed["lines"][0]["cells"][column - 1],
        ordinary["lines"][0]["cells"][column - 1]
    );
    tx.rollback().await.unwrap();
    db.cleanup().await.unwrap();
}

#[test]
fn a_1_27_upgrade_keeps_site_labels_and_adds_one_planning_column_per_report() {
    big_stack(upgrade);
}

async fn upgrade() {
    let (db, orm) = installed().await;
    let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
    let total = xml_id(&mut tx, ADDON, "aged_ar_col_6").await;
    let columns = [
        xml_id(&mut tx, ADDON, "aged_ar_col_drafts").await,
        xml_id(&mut tx, ADDON, "aged_ap_col_drafts").await,
    ];
    tx.env()
        .records("reporting.report.column")
        .unwrap()
        .browse([total])
        .unwrap()
        .write(
            &mut tx,
            RawVals::new().set_cell("name", text("Local outstanding")),
        )
        .await
        .unwrap();
    // Present the preceding layout and artifact to the real upgrade pipeline.
    let previous_hash = format!("addon-v1:{:064}", 127);
    tx.execute("DELETE FROM ir_model_data WHERE module='account_reporting' AND model='reporting.report.column' AND res_id=ANY($1::int8[])", &[&columns.as_slice()]).await.unwrap();
    tx.execute(
        "DELETE FROM reporting_report_column WHERE id=ANY($1::int8[])",
        &[&columns.as_slice()],
    )
    .await
    .unwrap();
    tx.execute(
        "UPDATE ir_module_module SET latest_version='1.27.0' WHERE name='account_reporting'",
        &[],
    )
    .await
    .unwrap();
    tx.execute(
        "UPDATE installed_addon_identity SET content_hash=$1 WHERE name='account_reporting'",
        &[&previous_hash],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut previous = identities();
    let module = ModuleName::new(ADDON).unwrap();
    previous.insert(module.clone(), previous_hash);
    let target = system(&db, Some(previous));
    let upgraded =
        Box::pin(target.button_immediate_upgrade(&target.system_env(Context::new()), &[module]))
            .await
            .unwrap();
    assert!(upgraded.post_commit.is_clean());
    let mut tx = upgraded.orm.begin(SUPERUSER_ID).await.unwrap();
    let company = main_company(&mut tx).await;
    let env = tx.env().with_company(company).unwrap();
    for kind in ["receivable", "payable"] {
        let report = xml_id(&mut tx, ADDON, &format!("report_aged_{kind}")).await;
        let options = json!({"provider":{"draft_payments":true}});
        let response = runtime::report_options(&env, &mut tx, report, &options)
            .await
            .unwrap();
        let cols = response["options"]["columns"].as_array().unwrap();
        assert_eq!(
            cols.iter()
                .filter(|c| c["label"] == "draft_payments")
                .count(),
            1
        );
        if kind == "receivable" {
            assert!(
                cols.iter()
                    .any(|c| c["label"] == "total" && c["name"] == "Local outstanding")
            );
        }
    }
    tx.rollback().await.unwrap();
    db.cleanup().await.unwrap();
}
