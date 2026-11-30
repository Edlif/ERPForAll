// SPDX-License-Identifier: MIT OR Apache-2.0
use super::history_turn::exchange;
use super::retail::Retail;
use super::tool_http::{ask, configure, serve, tool, tool_result};
use super::*;
use serde_json::{Value, json};
use tokio::net::TcpListener;

const ACTION: &str = "sale.order.consolidated_sales_summary";
const QUESTION: &str = "Berapa sales Desember 2026 dari seluruh perusahaan?";

async fn transactions(retail: &Retail) -> [i64; 3] {
    let mut tx = retail.installed.begin(SUPERUSER_ID).await.unwrap();
    let env = tx.env();
    let companies = env.records("res.company").unwrap();
    let currency = companies
        .browse([retail.company])
        .unwrap()
        .cell(&mut tx, "currency_id")
        .await
        .unwrap();
    let mut ids = vec![];
    for company in ["Assigned B", "Empty C", "Unassigned D"] {
        let id = companies
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str(company.into()))
                        .set_cell("currency_id", currency.clone()),
                ],
            )
            .await
            .unwrap()
            .ids()[0];
        ids.push(id);
    }
    let [second, empty, foreign]: [i64; 3] = ids.try_into().unwrap();
    let seller = retail.users[1].get();
    env.records("res.users")
        .unwrap()
        .browse([seller])
        .unwrap()
        .write(
            &mut tx,
            RawVals::new()
                .set_cell("tz", Cell::Str("Asia/Jakarta".into()))
                .set_commands(
                    "company_ids",
                    [Command::Set(
                        [retail.company, second, empty]
                            .into_iter()
                            .map(|v| RecId::from_real(v).unwrap())
                            .collect(),
                    )],
                ),
        )
        .await
        .unwrap();
    let partner = env
        .records("res.partner")
        .unwrap()
        .create(
            &mut tx,
            vec![RawVals::new().set_cell("name", Cell::Str("Group test".into()))],
        )
        .await
        .unwrap()
        .ids()[0];
    let in_period = "2026-12-09 12:00:00";
    for (i, (company, owner, iso, state, timestamp, amount)) in [
        (
            retail.company,
            seller,
            "IDR",
            "sale",
            "2026-11-30 17:00:00",
            "1200.01",
        ),
        (
            second,
            seller,
            "IDR",
            "sale",
            "2026-12-31 16:59:59",
            "2400.04",
        ),
        (second, 0, "USD", "sale", in_period, "1.25"),
        (
            retail.company,
            seller,
            "IDR",
            "sale",
            "2026-11-30 16:59:59",
            "70000",
        ),
        (
            second,
            seller,
            "IDR",
            "sale",
            "2026-12-31 17:00:00",
            "80000",
        ),
        (second, seller, "USD", "draft", in_period, "90000"),
        (
            second,
            retail.users[0].get(),
            "IDR",
            "sale",
            in_period,
            "100000",
        ),
        (foreign, seller, "IDR", "sale", in_period, "110000"),
    ]
    .into_iter()
    .enumerate()
    {
        let scoped = env.with_context([(
            "allowed_company_ids",
            erp_sdk::Value::list([erp_sdk::Value::Int(company)]),
        )]);
        let id = scoped
            .records("sale.order")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str(format!("GROUP-{i}").into()))
                        .set_cell("partner_id", Cell::Id(partner)),
                ],
            )
            .await
            .unwrap()
            .ids()[0];
        // Materialize the create-time currency compute before seeding a historical order.
        tx.flush().await.unwrap();
        tx.execute("UPDATE sale_order SET state=$1,user_id=NULLIF($2::bigint,0),currency_id=(SELECT id FROM res_currency WHERE name=$3),date_order=$4::text::timestamp,amount_total=$5::text::numeric WHERE id=$6",
            &[&state,&owner,&iso,&timestamp,&amount,&id]).await.unwrap();
    }
    tx.commit().await.unwrap();
    [second, empty, foreign]
}

async fn answer(provider: &TcpListener, eligible: bool) -> Option<Value> {
    exchange(
        provider,
        tool(
            "discover",
            "find_actions",
            json!({"query":"consolidated_sales_summary","after":""}),
        ),
        "tool_calls",
    )
    .await;
    let found = exchange(
        provider,
        tool(
            "read",
            "run_action",
            json!({"name":ACTION,
        "arguments_json":r#"{"from_date":"2026-12-01","through_date":"2026-12-31"}"#}),
        ),
        "tool_calls",
    )
    .await;
    let actions = tool_result(&found, "discover");
    if !eligible {
        assert_eq!(actions["actions"], json!([]));
        return None;
    }
    assert_eq!(actions["actions"][0]["name"], ACTION);
    let last = exchange(
        provider,
        json!({"role":"assistant","content":"Three confirmed orders in two currencies."}),
        "stop",
    )
    .await;
    let result = tool_result(&last, "read");
    assert_eq!(result["status"], "completed");
    Some(result["result"].clone())
}

#[test]
fn consolidated_sales_chat_obeys_company_and_personal_rules_and_separates_currencies() {
    big(async {
        let db = TestDb::create().await.unwrap();
        let retail = super::retail::install(&db).await;
        let provider = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", provider.local_addr().unwrap());
        configure(&retail, &endpoint).await;
        let [second, empty, foreign] = transactions(&retail).await;
        let (port, _dir, serving) = serve(&db, &retail, &endpoint).await;
        let mut prior = None;
        for (group, question, eligible) in [
            ("sales_team", QUESTION, true),
            (
                "sales_team",
                "What about sales in my active company?",
                false,
            ),
            ("purchase", QUESTION, false),
        ] {
            let dbname = db.name().to_string();
            let company = retail.company;
            let session = if group == "sales_team" { prior } else { None };
            let browser = tokio::task::spawn_blocking(move || {
                ask(port, &dbname, company, group, question, session)
            });
            let (result, http) = tokio::join!(answer(&provider, eligible), browser);
            let http = http.unwrap();
            assert_eq!(http.status, 200, "{}", http.body);
            let reply: Value = serde_json::from_str(&http.body).unwrap();
            if let Some(report) = result {
                prior = Some(reply["session_id"].as_i64().unwrap());
                assert_eq!(reply["operations"][0]["name"], ACTION);
                assert_eq!(report["timezone"], "Asia/Jakarta");
                assert_eq!(report["company_count"], 3);
                assert_eq!(report["order_count"], 3);
                assert_eq!(
                    report["totals_by_currency"],
                    json!([
                    {"currency":"IDR","order_count":2,"amount_total":"3600.05"},
                    {"currency":"USD","order_count":1,"amount_total":"1.25"}])
                );
                let breakdown = report["companies"].as_array().unwrap();
                assert_eq!(
                    breakdown.iter().find(|v| v["id"] == second).unwrap()["order_count"],
                    2
                );
                assert_eq!(
                    breakdown.iter().find(|v| v["id"] == empty).unwrap()["totals_by_currency"],
                    json!([])
                );
                assert!(breakdown.iter().all(|v| v["id"] != foreign));
            } else {
                assert!(reply["operations"].is_null());
            }
        }
        let mut tx = retail.orm.begin(retail.users[1]).await.unwrap();
        let orders = tx.env().records("sale.order").unwrap();
        for (a, b) in [
            ("2026-12-35", "2026-12-31"),
            ("2027-01-15", "2026-12-31"),
            ("2026-12-01oops", "2026-12-31"),
        ] {
            let e = orders
                .call::<_, erp_sdk::Value>(
                    &mut tx,
                    "consolidated_sales_summary",
                    (a.to_owned(), b.to_owned()),
                )
                .await
                .unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Validation);
        }
        let billed = tx
            .query("SELECT DISTINCT company_id FROM ai_usage", &[])
            .await
            .unwrap();
        assert_eq!(billed.len(), 1);
        assert_eq!(billed[0].get::<_, i64>(0), retail.company);
        tx.rollback().await.unwrap();
        drop(tx);
        serving.abort();
        let _cancelled = serving.await;
        drop(retail);
        db.cleanup().await.unwrap();
    });
}
