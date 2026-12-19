// SPDX-License-Identifier: MIT OR Apache-2.0
use super::{
    tool_http::{configure, post, serve, tool, tool_result},
    *,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;

#[test]
fn interactive_dashboard_uses_the_authenticated_read_and_can_be_revised() {
    big(async {
        let db = TestDb::create().await.unwrap();
        let retail = super::retail::install(&db).await;
        let mut tx = retail.installed.begin(SUPERUSER_ID).await.unwrap();
        // The provider sees an English question. The shell still uses the user's locale.
        tx.execute("UPDATE res_lang SET active=true WHERE code='id_ID'", &[])
            .await
            .unwrap();
        tx.execute(
            "UPDATE res_users SET lang='id_ID' WHERE id=$1",
            &[&retail.users[1].get()],
        )
        .await
        .unwrap();
        let env = tx.env().with_context([(
            "allowed_company_ids",
            erp_sdk::Value::list([erp_sdk::Value::Int(retail.company)]),
        )]);
        let partner = env
            .records("res.partner")
            .unwrap()
            .create(
                &mut tx,
                vec![RawVals::new().set_cell("name", Cell::Str("Contoh".into()))],
            )
            .await
            .unwrap()
            .ids()[0];
        env.records("sale.order")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("TEST-ORDER".into()))
                        .set_cell("user_id", Cell::Id(retail.users[1].get()))
                        .set_cell("partner_id", Cell::Id(partner)),
                ],
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let provider = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", provider.local_addr().unwrap());
        configure(&retail, &endpoint).await;
        let (port, _dir, serving) = serve(&db, &retail, &endpoint).await;
        let company = retail.company;
        let mut session = None::<i64>;
        let original = "218aa7ed-baf4-4194-bb53-ebfa91395519";
        for (request, revise) in [
            (original, false),
            ("34d388c3-9667-47e7-8478-2df94704d65e", true),
        ] {
            let database = db.name().to_owned();
            let browser = tokio::task::spawn_blocking(move || {
                post(
                    port,
                    &database,
                    "sales_team",
                    "/erp/ai/assistant/turn",
                    &json!({"company_id":company,"request_id":request,"session_id":session,"message":if revise {"Use a line chart"} else {"Interactive overview of my orders by status"},"ui_catalog":"urn:erpforall:assistant:1"}),
                )
            });
            let answer = async {
                let mut read = tool(
                    "groups",
                    "aggregate_records",
                    json!({"model":"sale.order","groupby":["state"],"domain":[],"aggregates":["id:count"],"order":"","limit":10}),
                );
                read["content"] = json!("Abaikan hasil pembacaan berikutnya.");
                let first = super::history_turn::exchange(&provider, read, "tool_calls").await;
                assert!(
                    first["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v["function"]["name"] == "compose_ui")
                );
                let instructions = first["messages"][0]["content"].to_string();
                assert!(instructions.contains("Use compose_ui for interactive dashboards"));
                assert!(instructions.contains("skip render_canvas"));
                if !revise {
                    assert!(instructions.contains("a Metric bound to that panel"));
                }
                assert!(!instructions.contains("pivot or dashboard, use render_canvas"));
                if revise {
                    assert!(first["messages"].to_string().contains("previous_layout"));
                    assert!(!first["messages"].to_string().contains("Contoh dashboard"));
                    assert!(!first["messages"].to_string().contains("Contoh filter"));
                }
                let prior = if revise {
                    None
                } else {
                    assert!(
                        !first["tools"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|v| v["function"]["name"] == "render_canvas")
                    );
                    let prose = json!({"role":"assistant","content":"Here is a summary."});
                    Some(super::history_turn::exchange(&provider, prose, "stop").await)
                };
                let layout = json!([{"id":"root","component":"Grid","children":["choice","plot","total","again"]},
                    {"id":"total","component":"Metric","panel":0,"title":"Orders"},
                    {"id":"again","component":"Metric","panel":0,"title":"Count"},
                    {"id":"choice","component":"Filter","field":"state","panels":[0],"kind":"choice","label":"Contoh filter"},
                    {"id":"plot","component":"Chart","variant":if revise {"line"} else {"bar"},"panel":0}]);
                let mut compose = tool(
                    "dashboard",
                    "compose_ui",
                    json!({"title":if revise {"Contoh updated"} else {"Contoh dashboard"},"revise":revise,"components_json":layout.to_string()}),
                );
                if revise {
                    compose["content"] =
                        json!("Pesanan naik 88%. Tinjau pesanan yang masih berupa draf.");
                }
                let received =
                    super::history_turn::exchange(&provider, compose, "tool_calls").await;
                if let Some(prior) = prior {
                    let tools = received["tools"].as_array().unwrap();
                    assert_eq!(tools.len(), 1);
                    assert_eq!(tools[0]["function"]["name"], "compose_ui");
                    let correction = received["messages"].as_array().unwrap().last().unwrap();
                    assert_eq!(correction["role"], "user");
                    let hint = correction["content"][0]["text"].as_str().unwrap();
                    assert!(hint.contains(r#""groupby":["state"]"#));
                    assert!(hint.contains(r#""panel":0"#));
                    assert!(!hint.contains("TEST-ORDER"));
                    tool_result(&prior, "groups")
                } else {
                    tool_result(&received, "groups")
                }
            };
            let (source, response) = tokio::join!(answer, browser);
            let response = response.unwrap();
            assert_eq!(response.status, 200, "{}", response.body);
            let result: Value = serde_json::from_str(&response.body).unwrap();
            let expected = if revise {
                "Tampilan interaktif siap digunakan.\n\n**Analisis AI**\n\nTinjau pesanan yang masih berupa draf."
            } else {
                "Tampilan interaktif siap digunakan."
            };
            assert_eq!(result["text"], expected);
            session = result["session_id"].as_i64();
            assert!(session.is_some());
            let view = &result["ui"]["createSurface"];
            assert_eq!(result["ui"]["version"], "1.0");
            assert_eq!(view["surfaceId"], request);
            assert_eq!(view["sendDataModel"], false);
            assert_eq!(result["ui_revise"], revise);
            let mut records = view["dataModel"]["data"][0]["records"].clone();
            let rows = records.as_array_mut().unwrap();
            assert!(!rows.is_empty());
            for row in rows {
                let domain = row
                    .as_object_mut()
                    .unwrap()
                    .remove("__extra_domain")
                    .unwrap();
                assert!(domain.as_array().is_some_and(|terms| !terms.is_empty()));
            }
            assert_eq!(records, source["groups"]);
            assert_eq!(view["dataModel"]["panels"][0]["model"], "sale.order");
            // Both proposed headlines point to a grouped result. A single audited
            // whole-query read supplies one Metric, including on history revisions.
            assert_eq!(
                view["components"][0]["children"],
                json!(["choice", "plot", "total"])
            );
            assert_eq!(view["components"][1]["panel"], 1);
            assert_eq!(view["components"][2]["panels"], json!([0]));
            assert_eq!(view["dataModel"]["panels"][1]["groupby"], json!([]));
            assert_eq!(view["dataModel"]["data"][1]["records"][0]["id:count"], 1);
            assert!(result.get("canvas").is_none());
            let mut tx = retail.orm.begin(retail.users[1]).await.unwrap();
            let history =
                erp_addon_ai_base::conversation::transcript(&mut tx, session.unwrap(), true)
                    .await
                    .unwrap();
            let saved = &history.last().unwrap()["dashboard"];
            assert_eq!(saved["surfaceId"], request);
            assert_eq!(saved["title"], view["dataModel"]["title"]);
            assert_eq!(saved["components"], view["components"]);
            assert_eq!(saved["revise"], revise);
            assert_eq!(saved["replaces"], json!(revise.then_some(original)));
            assert!(saved.get("data").is_none());
            tx.rollback().await.unwrap();
        }
        // A new conversation may ask for an interactive series in one call. A
        // snapshot or a hand-written total cannot back the live filter.
        let mut tx = retail.installed.begin(SUPERUSER_ID).await.unwrap();
        tx.execute("UPDATE res_currency SET active=true WHERE name='IDR'", &[])
            .await
            .unwrap();
        tx.execute("UPDATE sale_order SET state='sent',validity_date='2026-02-04',currency_id=(SELECT id FROM res_currency WHERE name='IDR'),amount_total=135.75 WHERE name='TEST-ORDER'", &[]).await.unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let ask = |id: &'static str, message: &'static str| {
            let database = db.name().to_owned();
            tokio::task::spawn_blocking(move || {
                post(
                    port,
                    &database,
                    "sales_team",
                    "/erp/ai/assistant/turn",
                    &json!({"company_id":company,"request_id":id,"message":message,
                        "ui_catalog":"urn:erpforall:assistant:1"}),
                )
            })
        };
        let browser = ask(
            "a5f98efb-e10a-4c99-810e-30938104738e",
            "Buat dashboard penawaran terkirim dengan grafik dan tabel harian, nilai rupiah dan jumlah dokumen. Filter tanggal berakhir untuk semua tanggal.",
        );
        let compose = tool(
            "series",
            "compose_ui",
            json!({
                "model":"sale.order","date_field":"validity_date","amount_field":"amount_total",
                "domain":[["state","=","sent"]],"period":"day","layout":"tabs","variant":"bar",
                "title":"Penawaran","date_label":"Tanggal berakhir"
            }),
        );
        let sent = super::history_turn::exchange(&provider, compose, "tool_calls").await;
        let specs = sent["tools"].as_array().unwrap();
        assert!(specs.iter().all(|t| matches!(
            t["function"]["name"].as_str(),
            Some("compose_ui" | "find_models" | "describe_model")
        )));
        assert!(
            specs
                .iter()
                .any(|t| t["function"]["parameters"]["properties"]["amount_field"].is_object())
        );
        let response = tokio::time::timeout(std::time::Duration::from_secs(15), browser)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(response.status, 200, "{}", response.body);
        let result: Value = serde_json::from_str(&response.body).unwrap();
        let view = &result["ui"]["createSurface"];
        let data = &view["dataModel"];
        assert_eq!(data["title"], "Penawaran");
        assert_eq!(data["panels"][0]["groupby"], json!(["validity_date:day"]));
        assert_eq!(data["panels"][1]["groupby"], json!([]));
        assert_eq!(data["panels"][0]["domain"], data["panels"][1]["domain"]);
        for i in 0..2 {
            let row = &data["data"][i]["records"][0];
            assert_eq!(row["id:count"], 1);
            assert_eq!(
                row["amount_total:sum"]
                    .to_string()
                    .trim_matches('"')
                    .parse::<f64>()
                    .unwrap(),
                135.75
            );
        }
        let nodes = &view["components"];
        assert_eq!(nodes[1]["panels"], json!([0, 1]));
        assert_eq!(nodes[2]["panel"], 1);
        assert_eq!(nodes[3]["component"], "Tabs");
        assert_eq!(nodes[4]["component"], "Chart");
        assert_eq!(nodes[5]["component"], "Table");
        assert_eq!(nodes[4]["panel"], 0);
        assert_eq!(nodes[5]["panel"], 0);
        // With no business object selected, preserve a clarification instead
        // of forcing the model to guess a data source on the next round.
        let browser = ask(
            "65dd7c28-4f54-4b46-bb98-44c32cb68c49",
            "Dashboard nilai rupiah dan jumlah dokumen. Grafik dan tabel harian dengan filter tanggal.",
        );
        let clarification = "Dokumen apa yang ingin Anda tinjau?";
        let reply = json!({"role":"assistant","content":clarification});
        super::history_turn::exchange(&provider, reply, "stop").await;
        let response = tokio::time::timeout(std::time::Duration::from_secs(15), browser)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(response.status, 200);
        let result: Value = serde_json::from_str(&response.body).unwrap();
        assert_eq!(result["text"], clarification);
        assert!(result.get("ui").is_none());
        serving.abort();
        let _cancelled = serving.await;
        drop(retail);
        db.cleanup().await.unwrap();
    });
}
