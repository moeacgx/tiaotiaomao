//! Tests of the remote MCP (`POST /mcp`) and of the rules both doors share: a key's permissions,
//! its expiry, the request-id replay rule, the call log, and the tools a key may see.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

use super::App;

struct Answer {
    status: StatusCode,
    text: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text)
            .unwrap_or_else(|_| panic!("not JSON ({}): {}", self.status, self.text))
    }
}

async fn raw(app: &App, request: Request<Body>) -> Answer {
    let response = app.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Answer {
        status,
        text: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

/// One JSON-RPC message at `/mcp`, as a client sends it
async fn mcp(app: &App, key: Option<&str>, message: Value) -> Answer {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(key) = key {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {}", key));
    }
    raw(app, builder.body(Body::from(message.to_string())).unwrap()).await
}

async fn tool(app: &App, key: &str, name: &str, args: Value) -> Value {
    let message = json!({
        "jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": { "name": name, "arguments": args }
    });
    let answer = mcp(app, Some(key), message).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.text);
    answer.json()["result"].clone()
}

fn text(result: &Value) -> String {
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// A key with exactly the permissions given; `expires_at` as given
fn key(app: &App, name: &str, permissions: &[&str], expires_at: Option<i64>) -> String {
    let permissions: Vec<String> = permissions.iter().map(|p| p.to_string()).collect();
    let mut core = crate::runtime::lock(&app.core);
    core.storage_mut()
        .create_api_key(name, &permissions, expires_at)
        .unwrap()
        .1
}

async fn api(
    app: &App,
    method: Method,
    path: &str,
    key: &str,
    headers: &[(&str, String)],
    body: Option<Value>,
) -> Answer {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {}", key));
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    let request = match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => builder.body(Body::empty()),
    }
    .unwrap();
    raw(app, request).await
}

fn url_body() -> Value {
    json!({ "name": "活动页", "link": "https://target.example/a", "entry_domain": "go.entry.com" })
}

async fn app_with_entry(name: &str) -> App {
    let app = App::new(name).await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    app
}

#[tokio::test]
async fn a_key_without_the_permission_is_refused_with_403() {
    let app = app_with_entry("mcp-perms").await;
    let reader = key(&app, "只读", &["urls:read"], None);

    let list = api(&app, Method::GET, "/api/v1/urls", &reader, &[], None).await;
    assert_eq!(list.status, StatusCode::OK);
    let made = api(
        &app,
        Method::POST,
        "/api/v1/urls",
        &reader,
        &[],
        Some(url_body()),
    )
    .await;
    assert_eq!(
        (made.status, made.json()["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );
    assert!(made.json()["error"]["message"]
        .as_str()
        .unwrap()
        .contains("urls:write"));
    let stats = api(
        &app,
        Method::GET,
        "/api/v1/urls/1/stats",
        &reader,
        &[],
        None,
    )
    .await;
    assert_eq!(stats.status, StatusCode::FORBIDDEN);
    let domains = api(&app, Method::GET, "/api/v1/domains", &reader, &[], None).await;
    assert_eq!(domains.status, StatusCode::FORBIDDEN);

    // the same rule behind `/mcp`: the tool answers with isError, not a JSON-RPC error
    let mut ask = url_body();
    ask["request_id"] = json!("perm-1");
    let refused = tool(&app, &reader, "create_url", ask).await;
    assert_eq!(refused["isError"], true);
    assert!(text(&refused).contains("403") && text(&refused).contains("urls:write"));

    let writer = key(&app, "可写", &["urls:read", "urls:write"], None);
    let allowed = tool(&app, &writer, "create_url", {
        let mut body = url_body();
        body["request_id"] = json!("w-1");
        body
    })
    .await;
    assert_eq!(allowed["isError"], false, "{}", text(&allowed));
}

#[tokio::test]
async fn editing_keeps_the_token_and_updates_both_channels() {
    let app = app_with_entry("mcp-edit-key").await;
    let token = key(&app, "旧名称", &["urls:write"], None);
    let mut write = url_body();
    write["request_id"] = json!("before-edit");
    let created = tool(&app, &token, "create_url", write.clone()).await;
    assert_eq!(created["isError"], false);
    let before = app.get("/admin/api/keys").await.json()[0].clone();
    let path = format!("/admin/api/keys/{}", before["id"]);
    let expiry = crate::stats::now_unix() + 3601;
    let saved = app
        .call(
            Method::PATCH,
            &path,
            json!({
                "name": "新名称", "permissions": ["urls:read"], "expires_at": expiry
            }),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK);
    assert!(!saved.text.contains(&token));
    let after = app.get("/admin/api/keys").await.json();
    assert_eq!(after.as_array().unwrap().len(), 1);
    assert!(before["last_used_at"].is_i64());
    for field in ["id", "prefix", "disabled", "created_at", "last_used_at"] {
        assert_eq!(after[0][field], before[field]);
    }
    let http = api(&app, Method::GET, "/api/v1/context", &token, &[], None).await;
    assert_eq!(http.status, StatusCode::OK);
    let context = tool(&app, &token, "tiaotiaomao_context", json!({})).await;
    let remote: Value = serde_json::from_str(&text(&context)).unwrap();
    for body in [http.json(), remote] {
        assert_eq!(body["key_name"], "新名称");
        assert_eq!(body["permissions"], json!(["urls:read"]));
        assert_eq!(body["expires_at"], expiry);
    }
    let retry = tool(&app, &token, "create_url", write).await;
    assert_eq!(retry["isError"], true);
    let cleared = app
        .call(Method::PATCH, &path, json!({"expires_at": null}))
        .await;
    assert_eq!(cleared.status, StatusCode::OK);
    let changed = app.get("/admin/api/keys").await.json();
    assert!(changed[0]["expires_at"].is_null());
    assert_eq!(changed[0]["permissions"], json!(["urls:read"]));
}

#[tokio::test]
async fn renaming_preserves_expiry_permissions_and_disabled_state() {
    let app = App::new("mcp-edit-inactive").await;
    let past = crate::stats::now_unix() - 1;
    let expired = key(&app, "过期", &["stats:read"], Some(past));
    let disabled = key(&app, "停用", &["urls:write"], None);
    let keys = app.get("/admin/api/keys").await.json();
    for (index, token) in [expired, disabled].iter().enumerate() {
        let path = format!("/admin/api/keys/{}", keys[index]["id"]);
        if index == 1 {
            let stopped = app
                .put(&format!("{path}/disabled"), json!({"disabled": true}))
                .await;
            assert_eq!(stopped.status, StatusCode::OK);
        }
        let saved = app
            .call(Method::PATCH, &path, json!({"name": "已改名"}))
            .await;
        assert_eq!(saved.status, StatusCode::OK);
        let invalid = app
            .call(
                Method::PATCH,
                &path,
                json!({"permissions": [], "expires_at": null}),
            )
            .await;
        assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
        let after = app.get("/admin/api/keys").await.json();
        assert_eq!(after[index]["name"], "已改名");
        assert_eq!(after[index]["disabled"], index == 1);
        assert_eq!(after[index]["expires_at"], keys[index]["expires_at"]);
        assert_eq!(after[index]["permissions"], keys[index]["permissions"]);
        let http = api(&app, Method::GET, "/api/v1/context", token, &[], None).await;
        assert_eq!(http.status, StatusCode::UNAUTHORIZED);
        let remote = mcp(&app, Some(token), json!({"id": 1, "method": "ping"})).await;
        assert_eq!(remote.status, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn an_expired_key_is_401_like_a_disabled_one() {
    let app = app_with_entry("mcp-expired").await;
    let past = crate::stats::now_unix() - 60;
    let expired = key(&app, "过期", &["urls:read"], Some(past));
    let answer = api(&app, Method::GET, "/api/v1/urls", &expired, &[], None).await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    assert_eq!(answer.json()["error"]["code"], "unauthorized");
    assert!(!answer.text.contains(&expired));

    let through_mcp = mcp(
        &app,
        Some(&expired),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
    )
    .await;
    assert_eq!(through_mcp.status, StatusCode::UNAUTHORIZED);

    let future = crate::stats::now_unix() + 3600;
    let alive = key(&app, "还没过期", &["urls:read"], Some(future));
    let answer = api(&app, Method::GET, "/api/v1/urls", &alive, &[], None).await;
    assert_eq!(answer.status, StatusCode::OK);
}

#[tokio::test]
async fn the_mcp_door_opens_only_with_a_key() {
    let app = app_with_entry("mcp-auth").await;
    let no_key = mcp(
        &app,
        None,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
    )
    .await;
    assert_eq!(no_key.status, StatusCode::UNAUTHORIZED);
    let session = raw(
        &app,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::COOKIE, &app.cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(session.status, StatusCode::UNAUTHORIZED);

    let key = key(&app, "客户端", &["urls:read"], None);
    let get = raw(
        &app,
        Request::builder()
            .method(Method::GET)
            .uri("/mcp")
            .header(header::AUTHORIZATION, format!("Bearer {}", key))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(get.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(get.json()["error"]["code"], "method_not_allowed");
}

#[tokio::test]
async fn the_handshake_and_the_tool_list_follow_the_key() {
    let app = app_with_entry("mcp-handshake").await;
    let reader = key(&app, "只读", &["urls:read", "stats:read"], None);

    // `Accept` is what a Streamable HTTP client sends; the answer is one JSON message
    let init = raw(
        &app,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::AUTHORIZATION, format!("Bearer {}", reader))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .body(Body::from(
                json!({
                    "jsonrpc": "2.0", "id": 0, "method": "initialize",
                    "params": { "protocolVersion": "2025-03-26", "capabilities": {},
                                "clientInfo": { "name": "test", "version": "0" } }
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(init.status, StatusCode::OK, "{}", init.text);
    assert_eq!(init.json()["result"]["serverInfo"]["name"], "tiaotiaomao");

    let note = mcp(
        &app,
        Some(&reader),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;
    assert_eq!(note.status, StatusCode::ACCEPTED);
    assert!(note.text.is_empty());

    let listed = mcp(
        &app,
        Some(&reader),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    let tools = listed.json()["result"]["tools"].as_array().unwrap().clone();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "tiaotiaomao_context",
            "list_urls",
            "get_url",
            "get_url_stats"
        ]
    );
    // every write tool in the full list requires request_id
    let writer = key(&app, "可写", &crate::storage::ALL_PERMISSIONS, None);
    let all = mcp(
        &app,
        Some(&writer),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    let all = all.json()["result"]["tools"].as_array().unwrap().clone();
    assert_eq!(all.len(), 9);
    for t in all.iter().filter(|t| {
        matches!(
            t["name"].as_str().unwrap(),
            "create_url" | "update_url" | "rotate_url" | "delete_url"
        )
    }) {
        assert!(
            t["inputSchema"]["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r == "request_id"),
            "{}",
            t["name"]
        );
    }

    // tiaotiaomao_context tells who the key is, and never shows the key
    let context = tool(&app, &reader, "tiaotiaomao_context", json!({})).await;
    assert_eq!(context["isError"], false);
    let body: Value = serde_json::from_str(&text(&context)).unwrap();
    assert_eq!(body["key_name"], "只读");
    assert_eq!(body["permissions"], json!(["urls:read", "stats:read"]));
    assert!(body["expires_at"].is_null());
    assert!(body.get("key").is_none() && !text(&context).contains(&reader));
}

#[tokio::test]
async fn a_write_needs_a_request_id_and_a_retry_is_not_run_twice() {
    let app = app_with_entry("mcp-replay").await;
    let writer = key(&app, "可写", &crate::storage::ALL_PERMISSIONS, None);

    let missing = tool(&app, &writer, "create_url", url_body()).await;
    assert_eq!(missing["isError"], true);
    assert!(text(&missing).contains("request_id"));

    let ask = |id: &str| {
        let mut body = url_body();
        body["request_id"] = json!(id);
        body
    };
    let first = tool(&app, &writer, "create_url", ask("op-1")).await;
    assert_eq!(first["isError"], false, "{}", text(&first));
    let again = tool(&app, &writer, "create_url", ask("op-1")).await;
    assert_eq!(again["isError"], false, "{}", text(&again));
    assert_eq!(text(&first), text(&again));
    let list = api(&app, Method::GET, "/api/v1/urls", &writer, &[], None).await;
    assert_eq!(list.json()["total"], 1);
    let id = list.json()["items"][0]["id"].as_i64().unwrap();

    // the same id with another ask is a conflict, not a second write
    let mut other = url_body();
    other["link"] = json!("https://target.example/b");
    other["request_id"] = json!("op-1");
    let conflict = tool(&app, &writer, "create_url", other).await;
    assert_eq!(conflict["isError"], true);
    assert!(text(&conflict).contains("request_id 已用于另一个操作"));
    let list = api(&app, Method::GET, "/api/v1/urls", &writer, &[], None).await;
    assert_eq!(list.json()["total"], 1);

    // a refused write did nothing, so a corrected retry may keep the id
    let mut bad = url_body();
    bad["link"] = json!("ftp://nope.example");
    bad["request_id"] = json!("op-2");
    let refused = tool(&app, &writer, "create_url", bad).await;
    assert_eq!(refused["isError"], true);
    let fixed = tool(&app, &writer, "create_url", ask("op-2")).await;
    assert_eq!(fixed["isError"], false, "{}", text(&fixed));

    // the HTTP door has the same rule under a header
    let headers = [("idempotency-key", "http-1".to_string())];
    let one = api(
        &app,
        Method::POST,
        "/api/v1/urls",
        &writer,
        &headers,
        Some(url_body()),
    )
    .await;
    assert_eq!(one.status, StatusCode::CREATED);
    let two = api(
        &app,
        Method::POST,
        "/api/v1/urls",
        &writer,
        &headers,
        Some(url_body()),
    )
    .await;
    assert_eq!(two.status, StatusCode::CREATED);
    assert_eq!(one.text, two.text);
    let other_body = json!({ "link": "https://target.example/z" });
    let clash = api(
        &app,
        Method::POST,
        "/api/v1/urls",
        &writer,
        &headers,
        Some(other_body),
    )
    .await;
    assert_eq!(
        (clash.status, clash.json()["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("conflict"))
    );
    let too_long = [("idempotency-key", "x".repeat(65))];
    let long = api(
        &app,
        Method::POST,
        "/api/v1/urls",
        &writer,
        &too_long,
        Some(url_body()),
    )
    .await;
    assert_eq!(long.status, StatusCode::UNPROCESSABLE_ENTITY);

    // delete, rotate and update stay keyed to the same short link
    let rotated = tool(
        &app,
        &writer,
        "rotate_url",
        json!({ "id": id, "link": "https://target.example/c", "request_id": "op-3" }),
    )
    .await;
    assert_eq!(rotated["isError"], false, "{}", text(&rotated));
}

#[tokio::test]
async fn the_call_log_keeps_metadata_only() {
    let app = app_with_entry("mcp-calls").await;
    let writer = key(&app, "可写", &crate::storage::ALL_PERMISSIONS, None);
    let link = "https://target.example/secret-path";
    let made = tool(
        &app,
        &writer,
        "create_url",
        json!({ "name": "活动页", "link": link, "entry_domain": "go.entry.com", "request_id": "log-1" }),
    )
    .await;
    assert_eq!(made["isError"], false, "{}", text(&made));
    let id = serde_json::from_str::<Value>(&text(&made)).unwrap()["id"]
        .as_i64()
        .unwrap();
    tool(&app, &writer, "list_urls", json!({})).await;
    tool(&app, &writer, "get_url", json!({ "id": 999 })).await;
    let refused = tool(&app, &writer, "create_url", url_body()).await;
    assert_eq!(refused["isError"], true);

    let page = app.get("/admin/api/calls?page_size=50").await;
    assert_eq!(page.status, StatusCode::OK);
    let body = page.json();
    assert_eq!(body["total"], 4);
    let items = body["items"].as_array().unwrap();
    let by_op = |op: &str| {
        items
            .iter()
            .find(|i| i["operation"] == op && i["ok"] == true)
            .unwrap_or_else(|| panic!("a successful {} is not in the log", op))
            .clone()
    };
    let created = by_op("create_url");
    assert_eq!(created["channel"], "mcp");
    assert_eq!(created["ok"], true);
    assert_eq!(created["url_id"], id);
    assert_eq!(created["request_id"], "log-1");
    assert_eq!(created["key_name"], "可写");
    assert!(created["duration_ms"].is_i64());
    let listed = by_op("list_urls");
    assert_eq!(listed["ok"], true);
    assert!(listed["url_id"].is_null());
    let failed = items
        .iter()
        .find(|i| i["operation"] == "get_url" && i["ok"] == false)
        .unwrap();
    assert!(failed["error"].as_str().unwrap().contains("不存在"));
    // the missing request_id never reached the API, but it is in the log too
    let refused = items
        .iter()
        .find(|i| i["operation"] == "create_url" && i["ok"] == false)
        .unwrap();
    assert!(refused["error"].as_str().unwrap().contains("request_id"));

    // no key, no link, no request body
    assert!(!page.text.contains(&writer));
    assert!(!page.text.contains("secret-path"));

    // the API door is logged as `api`
    let read = api(&app, Method::GET, "/api/v1/urls", &writer, &[], None).await;
    assert_eq!(read.status, StatusCode::OK);
    let page = app.get("/admin/api/calls?channel=api").await.json();
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["operation"], "GET /api/v1/urls");
    assert_eq!(page["items"][0]["channel"], "api");

    // the filters narrow it down
    let failed_only = app.get("/admin/api/calls?result=fail").await.json();
    assert_eq!(failed_only["total"], 2);
    let bad_channel = app.get("/admin/api/calls?channel=smtp").await;
    assert_eq!(bad_channel.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_page_shows_the_four_tabs_the_address_and_the_exposed_rules() {
    let app = App::new("mcp-page").await;
    let page = app.get("/admin/integrations").await;
    assert_eq!(page.status, StatusCode::OK);
    for text in [
        "MCP 接入",
        "工具参考",
        "调用密钥",
        "调用记录",
        "TIAOTIAOMAO_MCP_KEY",
        "tiaotiaomao_context",
        "bearer_token_env_var",
        "request_id",
    ] {
        assert!(page.text.contains(text), "{} is missing", text);
    }
    // the address comes from the request's Host, not from anything the page guesses
    assert!(page.text.contains("http://localhost/mcp"), "{}", page.text);
    let via_host = raw(
        &app,
        Request::builder()
            .method(Method::GET)
            .uri("/admin/integrations")
            .header(header::HOST, "short.example.com")
            .header(header::COOKIE, &app.cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(via_host.status, StatusCode::OK);
    assert!(via_host.text.contains("https://short.example.com/mcp"));
}

#[tokio::test]
async fn an_old_key_migrated_to_full_permissions_still_works() {
    // a database written by `#27`: no permissions, no expiry column
    let dir = std::env::temp_dir().join(format!("tiaotiaomao-legacy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("legacy.db");
    let _ = std::fs::remove_file(&path);
    let plain = "mh_legacy0000000000000000000000000";
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE api_keys (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                prefix TEXT NOT NULL,
                key_hash TEXT NOT NULL UNIQUE,
                created_at INTEGER NOT NULL,
                last_used_at INTEGER,
                disabled INTEGER NOT NULL DEFAULT 0 CHECK(disabled IN (0, 1))
            );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO api_keys (name, prefix, key_hash, created_at, disabled)
             VALUES ('旧的', 'mh_legac', ?1, 1, 0)",
            [crate::storage::hash_key(plain)],
        )
        .unwrap();
    }
    let mut storage = crate::storage::Storage::open(&path).unwrap();
    let keys = storage.list_api_keys().unwrap();
    let old = keys.iter().find(|k| k.prefix == "mh_legac").unwrap();
    assert_eq!(old.permissions.len(), 4);
    assert!(old.expires_at.is_none());
    assert!(storage.verify_api_key(plain).unwrap().is_some());
    drop(storage);
    let _ = std::fs::remove_dir_all(&dir);
}
