// SPDX-License-Identifier: MIT OR Apache-2.0
use super::history_turn::exchange;
use super::native_http as http;
use super::retail::Retail;
use super::*;
use erp_fields::Date;
use erp_security::auth::{Auth, AuthConfig, HashPool};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const ACTION: &str = "sale.order.quotation_expiry_summary";

fn tool(id: &str, name: &str, args: Value) -> Value {
    json!({"role":"assistant","tool_calls":[{"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
}

fn tool_result(request: &Value, id: &str) -> Value {
    let message = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "tool" && message["tool_call_id"] == id)
        .unwrap();
    let content: Value = serde_json::from_str(message["content"].as_str().unwrap()).unwrap();
    assert_eq!(content["is_error"], false, "{content}");
    content["data"]["value"].clone()
}

async fn setup(retail: &Retail, endpoint: &str) -> Date {
    let mut tx = retail.installed.begin(SUPERUSER_ID).await.unwrap();
    tx.execute(
        "UPDATE ai_provider SET active=true,base_url=$1 WHERE name='local'",
        &[&endpoint],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO ai_budget(name,company_id,provider_id,model,period,token_limit,cost_limit,input_rate,output_rate)
         SELECT 'Company',$1,id,'local-model','day',100000,100000,1000,2000 FROM ai_provider WHERE name='local'",
        &[&retail.company],
    ).await.unwrap();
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

fn ask(port: u16, database: &str, company: i64, group: &str) -> http::Reply {
    let login = http::request(port, "GET", "/erp/login", &[], "");
    let prefs = http::cookie(&login, "prefs");
    let csrf = http::embedded(&login, "erp-login")["csrf"]
        .as_str()
        .unwrap()
        .to_owned();
    let form = format!(
        "db={database}&login=catalog-{group}&password=fixture-{group}-password&csrf_token={csrf}"
    );
    let logged = http::request(
        port,
        "POST",
        "/erp/login",
        &[
            ("content-type", "application/x-www-form-urlencoded"),
            ("cookie", &prefs),
        ],
        &form,
    );
    assert_eq!(logged.status, 303, "{}", logged.body);
    let cookies = format!("{prefs}; {}", http::cookie(&logged, "session_id"));
    let headers = [
        ("cookie", cookies.as_str()),
        ("x-csrf-token", csrf.as_str()),
        ("origin", &format!("http://127.0.0.1:{port}")),
        ("sec-fetch-site", "same-origin"),
        ("content-type", "application/json"),
    ];
    let request = if group == "sales_team" {
        "a38d9641-0a59-48f1-9048-4283c4a3c882"
    } else {
        "e7ce3765-f730-48a0-b75e-6a811fc0c9d0"
    };
    let body = json!({
        "company_id": company,
        "request_id": request,
        "message": "How many quotations assigned to me expire from today through seven days from now?"
    }).to_string();
    http::request(port, "POST", "/erp/ai/assistant/turn", &headers, &body)
}

#[test]
fn chat_discovers_and_executes_an_installed_quotation_tool_as_the_salesperson() {
    big(async {
        let db = TestDb::create().await.unwrap();
        let retail = super::retail::install(&db).await;
        let provider = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", provider.local_addr().unwrap());
        let today = setup(&retail, &endpoint).await;
        assert!(
            retail
                .orm
                .check_audit_store()
                .await
                .unwrap()
                .allows_writes()
        );
        let auth = Arc::new(
            Auth::new(retail.orm.clone(), AuthConfig::DEFAULT, HashPool::global())
                .await
                .unwrap(),
        );
        let listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listen.local_addr().unwrap().port();
        let dir = tempfile::tempdir().unwrap();
        let config = http::config(dir.path(), &db, port, "test-role", dir.path());
        let cfg = Arc::new(erp_server::config::ServerConfig::load(&config).unwrap());
        http::private(&dir.path().join("fixture-key"), "synthetic-only");
        let table = format!("[provider.local]\nkey_file='fixture-key'\nbase_url='{endpoint}'");
        let credentials =
            erp_addon_ai_base::config::Credentials::load(Some(&table.parse().unwrap()), dir.path())
                .unwrap();
        let rpc = erp_rpc::RpcService::new(
            retail.orm.clone(),
            super::aggregate_turn::Host,
            erp_rpc::RpcConfig::builder()
                .read_audit_policy(erp_rpc::ReadAuditPolicy::all_users())
                .build()
                .unwrap(),
        )
        .attempt_gate(erp_cli::approval_rpc::ApprovalGate);
        let app = Arc::new(
            erp_server::web::WebApp::new(cfg, auth)
                .unwrap()
                .with_rpc(Arc::new(rpc))
                .with_assistant(Arc::new(erp_cli::assistant_turn::TextAssistant::new(
                    credentials,
                ))),
        );
        app.set_login_available(true);
        let serving = tokio::spawn(app.serve(listen));

        let company = retail.company;
        for (group, eligible) in [("sales_team", true), ("purchase", false)] {
            let database = db.name().to_owned();
            let browser = tokio::task::spawn_blocking(move || ask(port, &database, company, group));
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
