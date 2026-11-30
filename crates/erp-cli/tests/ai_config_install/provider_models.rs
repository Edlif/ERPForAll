// SPDX-License-Identifier: MIT OR Apache-2.0
use super::native_http as http;
use super::*;
use erp_security::auth::{Auth, AuthConfig, HashPool};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

const PATH: &str = "/erp/ai/provider/models";

fn login(port: u16, database: &str, role: &str) -> (String, String) {
    let page = http::request(port, "GET", "/erp/login", &[], "");
    let prefs = http::cookie(&page, "prefs");
    let token = http::embedded(&page, "erp-login")["csrf"]
        .as_str()
        .unwrap()
        .to_owned();
    let form = format!(
        "db={database}&login=catalog-{role}&password=fixture-{role}-password&csrf_token={token}"
    );
    let ok = http::request(
        port,
        "POST",
        "/erp/login",
        &[
            ("content-type", "application/x-www-form-urlencoded"),
            ("cookie", &prefs),
        ],
        &form,
    );
    assert_eq!(ok.status, 303);
    (
        format!("{prefs}; {}", http::cookie(&ok, "session_id")),
        token,
    )
}

fn ask(port: u16, session: &(String, String), query: &Value, csrf: bool) -> http::Reply {
    let origin = format!("http://127.0.0.1:{port}");
    let mut headers: Vec<(&str, &str)> = vec![
        ("cookie", session.0.as_str()),
        ("origin", &origin),
        ("sec-fetch-site", "same-origin"),
        ("content-type", "application/json"),
    ];
    if csrf {
        headers.push(("x-csrf-token", &session.1));
    }
    http::request(port, "POST", PATH, &headers, &query.to_string())
}

async fn exchange(server: &TcpListener, path: &str, auth: &str, body: Value) {
    let (io, _) = server.accept().await.unwrap();
    let mut reader = BufReader::new(io);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line, format!("GET {path} HTTP/1.1\r\n"));
    let mut authorized = false;
    let mut version = false;
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        authorized |= line.trim().eq_ignore_ascii_case(auth);
        version |= line
            .trim()
            .eq_ignore_ascii_case("anthropic-version: 2023-06-01");
    }
    assert!(authorized);
    assert_eq!(version, auth.starts_with("x-api-key:"));
    let body = body.to_string();
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    reader
        .get_mut()
        .write_all(response.as_bytes())
        .await
        .unwrap();
}

#[test]
fn settings_models_authenticate_fetch_both_protocols_and_preserve_allowlist() {
    big(async {
        let db = TestDb::create().await.unwrap();
        let retail = super::retail::install(&db).await;
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", upstream.local_addr().unwrap());
        let mut setup = retail.installed.begin(SUPERUSER_ID).await.unwrap();
        let id: i64 = setup
            .query(
                "UPDATE ai_provider SET base_url=$1 WHERE name='local' RETURNING id",
                &[&endpoint],
            )
            .await
            .unwrap()[0]
            .get(0);
        setup.commit().await.unwrap();
        drop(setup);
        let auth = Arc::new(
            Auth::new(retail.orm.clone(), AuthConfig::DEFAULT, HashPool::global())
                .await
                .unwrap(),
        );
        let dir = tempfile::tempdir().unwrap();
        let listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listen.local_addr().unwrap().port();
        let cfg = Arc::new(
            erp_server::config::ServerConfig::load(&http::config(
                dir.path(),
                &db,
                port,
                "test-role",
                dir.path(),
            ))
            .unwrap(),
        );
        http::private(&dir.path().join("fixture-ai-key"), "synthetic-only");
        let table = format!(
            "[provider.local]\nkey_file='fixture-ai-key'\nbase_url='{endpoint}'\n[provider.claude]\nkey_file='fixture-ai-key'\nbase_url='{endpoint}'"
        );
        let creds =
            erp_addon_ai_base::config::Credentials::load(Some(&table.parse().unwrap()), dir.path())
                .unwrap();
        let app = Arc::new(
            erp_server::web::WebApp::new(cfg, auth)
                .unwrap()
                .with_assistant(Arc::new(erp_cli::assistant_turn::TextAssistant::new(creds))),
        );
        app.set_login_available(true);
        let serving = tokio::spawn(app.serve(listen));
        let database = db.name().to_owned();
        let browser = tokio::task::spawn_blocking(move || {
            let admin = login(port, &database, "base");
            let user = login(port, &database, "purchase");
            let saved = json!({"provider_id":id});
            assert_eq!(ask(port, &user, &saved, true).status, 403);
            assert_eq!(ask(port, &admin, &saved, false).status, 403);
            let wrong = ask(
                port,
                &admin,
                &json!({"name":"claude","family":"anthropic","base_url":format!("{endpoint}/other-path")}),
                true,
            );
            assert_eq!(wrong.status, 422);
            assert!(!wrong.body.contains("synthetic-only"));
            let ok = ask(port, &admin, &saved, true);
            assert_eq!(ok.status, 200, "{}", ok.body);
            assert_eq!(
                serde_json::from_str::<Value>(&ok.body).unwrap(),
                json!({"models":["local-a","local-b"],"allowed_models":["local-model"]})
            );
            let changed = json!({"name":"local","family":"anthropic","base_url":endpoint});
            assert_eq!(ask(port, &admin, &changed, true).status, 403);
            let draft = json!({"name":"claude","family":"anthropic","base_url":endpoint});
            let ok = ask(port, &admin, &draft, true);
            assert_eq!(ok.status, 200, "{}", ok.body);
            assert_eq!(
                serde_json::from_str::<Value>(&ok.body).unwrap(),
                json!({"models":["sonnet-a","sonnet-b"],"allowed_models":[]})
            );
            let invalid = ask(port, &admin, &draft, true);
            assert_eq!(invalid.status, 422);
            assert!(invalid.body.contains("invalid model cursor"));
        });
        let vendor = async {
            exchange(
                &upstream,
                "/v1/models",
                "authorization: bearer synthetic-only",
                json!({"data":[{"id":"local-b"},{"id":"local-a"}]}),
            )
            .await;
            exchange(
                &upstream,
                "/v1/models?limit=100",
                "x-api-key: synthetic-only",
                json!({"data":[{"id":"sonnet-b"}],"has_more":true,"last_id":"sonnet-b"}),
            )
            .await;
            exchange(
                &upstream,
                "/v1/models?limit=100&after_id=sonnet-b",
                "x-api-key: synthetic-only",
                json!({"data":[{"id":"sonnet-a"}],"has_more":false}),
            )
            .await;
            exchange(
                &upstream,
                "/v1/models?limit=100",
                "x-api-key: synthetic-only",
                json!({"data":[],"has_more":true}),
            )
            .await;
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            let (browser, ()) = tokio::join!(browser, vendor);
            browser.unwrap();
        })
        .await
        .unwrap();
        serving.abort();
        let _closed = serving.await;
        drop(retail);
        db.cleanup().await.unwrap();
    });
}
