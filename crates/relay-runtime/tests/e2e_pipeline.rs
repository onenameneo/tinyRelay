use chrono::Utc;
use plist::{Dictionary, Value as PlistValue};
use relay_core::{PayloadPolicy, Platform, ProviderKind, Rule, RuleConditions};
use relay_runtime::{ChannelSaveInput, RelayRuntime};
use relay_storage::{CredentialStore, RelayStorage, SessionMemoryCredentialStore};
use rusqlite::Connection;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn write_plist(app: &str, title: &str, body: Option<&str>) -> Vec<u8> {
    let mut req = Dictionary::new();
    req.insert("titl".to_string(), PlistValue::String(title.to_string()));
    if let Some(b) = body {
        req.insert("body".to_string(), PlistValue::String(b.to_string()));
    }
    let mut root = Dictionary::new();
    root.insert("app".to_string(), PlistValue::String(app.to_string()));
    root.insert("req".to_string(), PlistValue::Dictionary(req));
    let mut buf = Vec::new();
    PlistValue::Dictionary(root).to_writer_binary(&mut buf).unwrap();
    buf
}

#[tokio::test]
async fn end_to_end_synthetic_macos_db_to_mock_webhook() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code": 0})))
        .expect(1)
        .mount(&server)
        .await;

    let dir = TempDir::new().unwrap();
    let usernoted_db = dir.path().join("usernoted.db");
    let conn = Connection::open(&usernoted_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE record (
            rec_id INTEGER PRIMARY KEY,
            data BLOB NOT NULL,
            request_date REAL,
            delivered_date REAL
        );",
    )
    .unwrap();
    // Baseline row (must NOT flood)
    conn.execute(
        "INSERT INTO record (rec_id, data, request_date, delivered_date) VALUES (1, ?1, 786000000.0, 786000000.5)",
        rusqlite::params![write_plist("com.example.agent", "Historical", Some("old"))],
    )
    .unwrap();

    let creds = Arc::new(SessionMemoryCredentialStore::new());
    let key = creds.get_or_create_master_key().unwrap();
    let storage = Arc::new(RelayStorage::open(dir.path().join("relay.db"), key).unwrap());
    let runtime = Arc::new(RelayRuntime::open_for_tests(
        storage.clone(),
        creds,
        Some(usernoted_db),
    ));

    runtime
        .set_app_allowed("com.example.agent", Platform::Macos, "Coding Agent", true)
        .unwrap();
    let ch = runtime
        .save_channel(ChannelSaveInput {
            id: Some("ch-e2e".to_string()),
            provider_kind: ProviderKind::Lark,
            label: "E2E Lark".to_string(),
            enabled: true,
            webhook_url: Some(format!("{}/hook", server.uri())),
            signing_secret: Some("test-signing-secret".to_string()),
            auth_header_name: None,
            auth_header_value: None,
            allow_insecure_loopback: true,
            custom_headers: BTreeMap::new(),
            rate_limit_per_min: None,
        })
        .unwrap();
    runtime
        .save_rule(&Rule {
            id: "r-e2e".to_string(),
            name: "E2E Rule".to_string(),
            enabled: true,
            priority: 100,
            app_ids: vec!["com.example.agent".to_string()],
            conditions: RuleConditions::default(),
            channel_ids: vec![ch.id],
            payload_policy: PayloadPolicy::RedactedBody,
        })
        .unwrap();

    runtime.start().await.unwrap();
    // Wait briefly so collector initializes baseline cursor on rec_id=1
    tokio::time::sleep(Duration::from_millis(200)).await;

    // Insert 1 allowed notification and 1 blocked notification
    conn.execute(
        "INSERT INTO record (rec_id, data, request_date, delivered_date) VALUES (2, ?1, 786000100.0, 786000100.5)",
        rusqlite::params![write_plist("com.example.agent", "Build passed", Some("OTP: 998877"))],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO record (rec_id, data, request_date, delivered_date) VALUES (3, ?1, 786000101.0, 786000101.5)",
        rusqlite::params![write_plist("com.blocked.app", "Should ignore", Some("secret"))],
    )
    .unwrap();

    // Poll until dispatcher finishes delivery (macOS default poll interval is 3s)
    let deadline = Utc::now() + chrono::Duration::seconds(8);
    loop {
        let hist = runtime.list_delivery_history(10).unwrap();
        if !hist.is_empty() {
            assert_eq!(hist.len(), 1);
            assert_eq!(hist[0].app_id, "com.example.agent");
            break;
        }
        assert!(Utc::now() < deadline, "timed out waiting for e2e delivery");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    runtime.shutdown().await;
}
