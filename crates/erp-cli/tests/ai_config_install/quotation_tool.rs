// SPDX-License-Identifier: MIT OR Apache-2.0
use super::history_turn::exchange;
use super::retail::Retail;
use super::tool_http::{ask, configure, serve, tool, tool_result};
use super::*;
use erp_fields::Date;
use serde_json::{Value, json};
use tokio::net::TcpListener;

const ACTION: &str = "sale.order.quotation_expiry_summary";

async fn setup(retail: &Retail) -> Date {
    let mut tx = retail.installed.begin(SUPERUSER_ID).await.unwrap();
    let today = Date::context_today("America/New_York").unwrap();
    let seller = retail.users[1].get();
    tx.execute(
        "UPDATE res_users SET tz='America/New_York' WHERE id=$1",
        &[&seller],
    )
    .await
    .unwrap();
    let env = tx.env();
    let companies = env.records("res.company").unwrap();
    let currency = companies
        .browse([retail.company])
        .unwrap()
        .cell(&mut tx, "currency_id")
        .await
        .unwrap();
    let foreign = companies
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("name", Cell::Str("Foreign Sales".into()))
                    .set_cell("currency_id", currency),
            ],
        )
        .await
        .unwrap()
        .ids()[0];
    let partner = env
        .records("res.partner")
        .unwrap()
        .create(
            &mut tx,
            vec![RawVals::new().set_cell("name", Cell::Str("Expiry customer".into()))],
        )
        .await
        .unwrap()
        .ids()[0];
    for (ix, (company, owner, offset, state)) in [
        (retail.company, seller, 0, "draft"),
        (retail.company, seller, 7, "sent"),
        (retail.company, retail.users[0].get(), 0, "draft"),
        (foreign, seller, 0, "draft"),
        (retail.company, 0, 0, "draft"),
        (retail.company, seller, -1, "draft"),
        (retail.company, seller, 8, "draft"),
        (retail.company, seller, 0, "sale"),
    ]
    .into_iter()
    .enumerate()
    {
        let orders = env
            .with_context([(
                "allowed_company_ids",
                erp_sdk::Value::list([erp_sdk::Value::Int(company)]),
            )])
            .records("sale.order")
            .unwrap();
        let id = orders
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str(format!("DEADLINE-{ix}").into()))
                        .set_cell("partner_id", Cell::Id(partner))
                        .set_cell(
                            "validity_date",
                            Cell::Date(Date::from_days(today.days() + offset)),
                        ),
                ],
            )
            .await
            .unwrap()
            .ids()[0];
        tx.execute(
            "UPDATE sale_order SET state=$1, user_id=NULLIF($3::bigint, 0) WHERE id=$2",
            &[&state, &id, &owner],
        )
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    today
}

async fn answer(provider: &TcpListener, today: Date, eligible: bool) {
    let initial = exchange(
        provider,
        tool(
            "discover",
            "find_actions",
            json!({"query":"quotation_expiry","after":""}),
        ),
        "tool_calls",
    )
    .await;
    assert!(
        initial["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|spec| spec["function"]["name"] != ACTION)
    );
    let system = initial["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "system")
        .unwrap();
    assert_eq!(
        system["content"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["text"]
                .as_str()
                .is_some_and(|text| text.contains("quotation_expiry"))),
        eligible,
        "Only users who can read Sales should receive its guidance"
    );
    let discovered = exchange(
        provider,
        tool(
            "read",
            "run_action",
            json!({"name":ACTION,"arguments_json":"{\"days_ahead\":7,\"only_mine\":true}"}),
        ),
        "tool_calls",
    )
    .await;
    let offers = tool_result(&discovered, "discover");
    let offers = offers["actions"].as_array().unwrap();
    if !eligible {
        assert!(offers.is_empty(), "Purchase should receive no Sales offers");
        return;
    }
    assert_eq!(offers.len(), 1, "{offers:?}");
    assert_eq!(offers[0]["name"], ACTION);
    assert_eq!(offers[0]["annotations"]["readOnlyHint"], true);
    assert_eq!(
        offers[0]["inputSchema"]["properties"]["days_ahead"]["type"],
        "integer"
    );
    assert_eq!(
        offers[0]["inputSchema"]["properties"]["only_mine"]["type"],
        "boolean"
    );
    let completed = exchange(
        provider,
        json!({"role":"assistant","content":"Two quotations expire in this period."}),
        "stop",
    )
    .await;
    let result = tool_result(&completed, "read");
    assert_eq!(result["name"], ACTION);
    let end = Date::from_days(today.days() + 7).to_string();
    assert_eq!(
        result["result"],
        json!({"from_date":today.to_string(),"through_date":end,"by_deadline":[{"date":today.to_string(),"count":1},{"date":end,"count":1}]})
    );
}

#[test]
fn chat_discovers_and_executes_an_installed_quotation_tool_as_the_salesperson() {
    big(async {
        let db = TestDb::create().await.unwrap();
        let retail = super::retail::install(&db).await;
        let provider = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", provider.local_addr().unwrap());
        configure(&retail, &endpoint).await;
        let today = setup(&retail).await;
        let (port, _dir, serving) = serve(&db, &retail, &endpoint).await;
        let company = retail.company;
        for (group, eligible) in [("sales_team", true), ("purchase", false)] {
            let database = db.name().to_owned();
            let browser = tokio::task::spawn_blocking(move || {
                ask(
                    port,
                    &database,
                    company,
                    group,
                    "How many quotations assigned to me expire from today through seven days from now?",
                    None,
                )
            });
            let (_, response) = tokio::join!(answer(&provider, today, eligible), browser);
            let response = response.unwrap();
            assert_eq!(response.status, 200, "{}", response.body);
            let reply: Value = serde_json::from_str(&response.body).unwrap();
            let (text, trips) = if eligible {
                ("Two quotations expire in this period.", 3)
            } else {
                ("This ERP action is unavailable in this company.", 2)
            };
            assert!(reply["session_id"].as_i64().is_some_and(|id| id > 0));
            assert_eq!(reply["text"], text);
            assert_eq!(reply["usage"]["tool_calls"], 2);
            assert_eq!(reply["usage"]["round_trips"], trips);
        }

        let mut tx = retail
            .orm
            .begin_with(
                retail.users[1],
                Context::from_pairs([(
                    "allowed_company_ids",
                    erp_sdk::Value::list([erp_sdk::Value::Int(company)]),
                )]),
            )
            .await
            .unwrap();
        let audit = tx
            .query(
                "SELECT COUNT(*) FROM erp_event.ir_audit_entry WHERE outcome='read_ok'
             AND model='sale.order' AND method='quotation_expiry_summary'",
                &[],
            )
            .await
            .unwrap();
        assert_eq!(
            audit[0].get::<_, i64>(0),
            1,
            "Only the authorized chat should have executed the report"
        );
        let orders = tx.env().records("sale.order").unwrap();
        for days in [-1_i64, 31] {
            let refused = orders
                .call::<_, erp_sdk::Value>(&mut tx, "quotation_expiry_summary", (days, true))
                .await
                .unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::Validation);
        }
        let team = orders
            .call::<_, erp_sdk::Value>(&mut tx, "quotation_expiry_summary", (0_i64, false))
            .await
            .unwrap();
        assert_eq!(
            erp_fields::convert::value_to_json(&team).unwrap()["by_deadline"],
            json!([{"date":today.to_string(),"count":2}])
        );
        tx.rollback().await.unwrap();
        drop(tx);

        let mut tx = retail.orm.begin(retail.users[0]).await.unwrap();
        let orders = tx.env().records("sale.order").unwrap();
        let denied = orders
            .call::<_, erp_sdk::Value>(&mut tx, "quotation_expiry_summary", (7_i64, false))
            .await
            .unwrap_err();
        assert_eq!(denied.kind(), ErrorKind::Access);
        tx.rollback().await.unwrap();
        drop(tx);
        serving.abort();
        let _cancelled = serving.await;
        drop(retail);
        db.cleanup().await.unwrap();
    });
}
