//! Tests of the public `/api/v1`: only API keys open it, the rules are the admin's own, and a key
//! is kept as a hash.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

use super::App;

struct Answer {
    status: StatusCode,
    json: Value,
}

async fn send(
    app: &App,
    method: Method,
    path: &str,
    headers: &[(&str, String)],
    body: Option<&str>,
) -> Answer {
    let mut builder = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    let request = match body {
        Some(text) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(text.to_string())),
        None => builder.body(Body::empty()),
    }
    .unwrap();
    let response = app.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Answer {
        status,
        json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

async fn api(app: &App, method: Method, path: &str, key: &str, body: Option<Value>) -> Answer {
    let text = body.map(|b| b.to_string());
    let auth = [("authorization", format!("Bearer {}", key))];
    send(app, method, path, &auth, text.as_deref()).await
}

fn new_key(app: &App) -> String {
    let mut core = crate::runtime::lock(&app.core);
    core.storage_mut()
        .create_api_key(
            "test",
            &crate::storage::ALL_PERMISSIONS.map(String::from),
            None,
        )
        .unwrap()
        .1
}

async fn app_with_entry(name: &str) -> (App, String) {
    let app = App::new(name).await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let key = new_key(&app);
    (app, key)
}

fn url_body() -> Value {
    json!({ "name": "活动页", "link": "https://target.example/a", "entry_domain": "go.entry.com", "note": "春季" })
}

#[tokio::test]
async fn only_a_valid_key_opens_the_api() {
    let app = App::new("api-auth").await;
    let key = new_key(&app);
    let none = send(&app, Method::GET, "/api/v1/urls", &[], None).await;
    assert_eq!(none.status, StatusCode::UNAUTHORIZED);
    assert_eq!(none.json["error"]["code"], "unauthorized");
    let wrong = api(&app, Method::GET, "/api/v1/urls", "mh_wrong", None).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert!(!wrong.json.to_string().contains("mh_wrong"));
    // the admin session is not a key
    let cookie = [("cookie", app.cookie.clone())];
    let session = send(&app, Method::GET, "/api/v1/urls", &cookie, None).await;
    assert_eq!(session.status, StatusCode::UNAUTHORIZED);
    let bearer = api(&app, Method::GET, "/api/v1/urls", &key, None).await;
    assert_eq!(bearer.status, StatusCode::OK);
    let x_key = [("x-api-key", key.clone())];
    let by_header = send(&app, Method::GET, "/api/v1/urls", &x_key, None).await;
    assert_eq!(by_header.status, StatusCode::OK);
    // a bad key is refused before the body is read
    let bad = api(&app, Method::POST, "/api/v1/urls", "mh_wrong", None).await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn urls_can_be_listed_created_patched_rotated_and_deleted() {
    let (app, key) = app_with_entry("api-crud").await;
    let created = api(&app, Method::POST, "/api/v1/urls", &key, Some(url_body())).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
    let id = created.json["id"].as_i64().unwrap();
    let code = created.json["short_code"].as_str().unwrap().to_string();
    assert_eq!(
        created.json["short_url"],
        format!("https://go.entry.com/{}", code)
    );
    let path = format!("/api/v1/urls/{}", id);

    let list = api(&app, Method::GET, "/api/v1/urls", &key, None).await;
    assert_eq!(list.json["total"], 1);
    assert_eq!(list.json["items"][0]["id"], id);

    // PATCH changes only what it carries
    let patch = json!({ "note": "夏季", "transit_layers": 0 });
    let patched = api(&app, Method::PATCH, &path, &key, Some(patch)).await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.json);
    assert_eq!(patched.json["name"], "活动页");
    assert_eq!(patched.json["link"], "https://target.example/a");
    assert_eq!(patched.json["note"], "夏季");
    assert_eq!(patched.json["transit_layers"], 0);
    assert_eq!(patched.json["short_code"], code);

    // rotate: new target, same number and short code, the old target comes back
    let body = json!({ "link": "https://target.example/b" });
    let rotated = api(
        &app,
        Method::POST,
        &format!("{}/rotate", path),
        &key,
        Some(body),
    )
    .await;
    assert_eq!(rotated.status, StatusCode::OK, "{}", rotated.json);
    assert_eq!(rotated.json["link"], "https://target.example/b");
    assert_eq!(rotated.json["previous_link"], "https://target.example/a");
    assert_eq!(rotated.json["id"], id);
    assert_eq!(rotated.json["short_code"], code);
    assert_eq!(rotated.json["note"], "夏季");

    let stats = api(
        &app,
        Method::GET,
        &format!("{}/stats?days=3", path),
        &key,
        None,
    )
    .await;
    assert_eq!(stats.status, StatusCode::OK, "{}", stats.json);
    assert_eq!(stats.json["days"].as_array().unwrap().len(), 3);
    assert_eq!(stats.json["total"]["total"], 0);
    let bad_days = api(
        &app,
        Method::GET,
        &format!("{}/stats?days=0", path),
        &key,
        None,
    )
    .await;
    assert_eq!(bad_days.status, StatusCode::UNPROCESSABLE_ENTITY);

    let domains = api(&app, Method::GET, "/api/v1/domains", &key, None).await;
    assert_eq!(domains.json["items"][0]["root_domain"], "entry.com");

    let deleted = api(&app, Method::DELETE, &path, &key, None).await;
    assert_eq!(deleted.json["deleted"], true);
    let gone = api(&app, Method::GET, &path, &key, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    assert_eq!(gone.json["error"]["code"], "not_found");
}

#[tokio::test]
async fn errors_use_one_shape_and_the_admin_rules() {
    let (app, key) = app_with_entry("api-errors").await;
    let code = |a: &Answer| a.json["error"]["code"].as_str().unwrap_or("").to_string();

    let no_link = json!({ "name": "x", "entry_domain": "go.entry.com" });
    let a = api(&app, Method::POST, "/api/v1/urls", &key, Some(no_link)).await;
    assert_eq!(
        (a.status, code(&a).as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, "invalid")
    );
    let mut off_pool = url_body();
    off_pool["entry_domain"] = json!("no.entry.com");
    let a = api(&app, Method::POST, "/api/v1/urls", &key, Some(off_pool)).await;
    assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(a.json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("入口池"));

    let auth = [("authorization", format!("Bearer {}", key))];
    let a = send(&app, Method::POST, "/api/v1/urls", &auth, Some("{not json")).await;
    assert_eq!(
        (a.status, code(&a).as_str()),
        (StatusCode::BAD_REQUEST, "bad_json")
    );

    let a = api(&app, Method::GET, "/api/v1/urls/999", &key, None).await;
    assert_eq!(
        (a.status, code(&a).as_str()),
        (StatusCode::NOT_FOUND, "not_found")
    );
    let a = api(&app, Method::GET, "/api/v1/urls/abc", &key, None).await;
    assert_eq!(
        (a.status, code(&a).as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, "invalid")
    );
    let a = api(&app, Method::GET, "/api/v1/nothing", &key, None).await;
    assert_eq!(
        (a.status, code(&a).as_str()),
        (StatusCode::NOT_FOUND, "not_found")
    );

    // a refused rotate leaves the link alone
    let made = api(&app, Method::POST, "/api/v1/urls", &key, Some(url_body())).await;
    let path = format!("/api/v1/urls/{}", made.json["id"]);
    let bad = json!({ "link": "ftp://x.example" });
    let a = api(
        &app,
        Method::POST,
        &format!("{}/rotate", path),
        &key,
        Some(bad),
    )
    .await;
    assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY);
    let a = api(&app, Method::GET, &path, &key, None).await;
    assert_eq!(a.json["link"], "https://target.example/a");
}

#[tokio::test]
async fn keys_are_shown_once_and_can_be_disabled_and_deleted() {
    let app = App::new("api-keys").await;
    let unauth = app.send(Method::GET, "/admin/api/keys", None, false).await;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);

    let made = app
        .post("/admin/api/keys", json!({ "name": "Claude Code" }))
        .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text);
    let key = made.json()["key"].as_str().unwrap().to_string();
    let id = made.json()["id"].as_i64().unwrap();
    assert!(key.starts_with("mh_") && key.len() == 35);
    let empty_name = app.post("/admin/api/keys", json!({ "name": " " })).await;
    assert_eq!(empty_name.status, StatusCode::BAD_REQUEST);

    // the list and the page never carry the plain text
    let list = app.get("/admin/api/keys").await;
    assert!(!list.text.contains(&key) && !list.text.contains("key_hash"));
    let page = app.get("/admin/integrations").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.text.contains("API 与 MCP") && !page.text.contains(&key));
    assert!(page.text.contains(&format!("Claude Code · #{id}")));
    assert!(list.json()[0]["last_used_at"].is_null());

    let ok = api(&app, Method::GET, "/api/v1/urls", &key, None).await;
    assert_eq!(ok.status, StatusCode::OK);
    assert!(app.get("/admin/api/keys").await.json()[0]["last_used_at"].is_i64());

    let uri = format!("/admin/api/keys/{}/disabled", id);
    app.put(&uri, json!({ "disabled": true })).await;
    let refused = api(&app, Method::GET, "/api/v1/urls", &key, None).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    app.put(&uri, json!({ "disabled": false })).await;
    let again = api(&app, Method::GET, "/api/v1/urls", &key, None).await;
    assert_eq!(again.status, StatusCode::OK);

    let del = format!("/admin/api/keys/{}", id);
    assert_eq!(app.delete(&del, json!({})).await.status, StatusCode::OK);
    let gone = api(&app, Method::GET, "/api/v1/urls", &key, None).await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        app.delete(&del, json!({})).await.status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn urls_can_be_searched_and_paged() {
    let (app, key) = app_with_entry("api-list-filter").await;
    for (name, slug) in [
        ("春季活动", "spring"),
        ("夏季活动", "summer"),
        ("秋季活动", "autumn"),
    ] {
        let body = json!({
            "name": name,
            "link": format!("https://target.example/{slug}"),
            "entry_domain": "go.entry.com",
        });
        let created = api(&app, Method::POST, "/api/v1/urls", &key, Some(body)).await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
    }

    // q searches the target link as well as the name
    let one = api(&app, Method::GET, "/api/v1/urls?q=summer", &key, None).await;
    assert_eq!(one.status, StatusCode::OK);
    assert_eq!(one.json["total"], 1);
    assert_eq!(one.json["items"][0]["name"], "夏季活动");

    let all = api(
        &app,
        Method::GET,
        "/api/v1/urls?q=target.example",
        &key,
        None,
    )
    .await;
    assert_eq!(all.json["total"], 3);
    assert_eq!(all.json["page"], 1);
    assert_eq!(all.json["page_size"], 0);
    assert_eq!(all.json["items"].as_array().unwrap().len(), 3);

    // paging keeps `total` as the number of matches, not the number on this page
    let first = api(
        &app,
        Method::GET,
        "/api/v1/urls?page=1&page_size=2",
        &key,
        None,
    )
    .await;
    assert_eq!(first.json["total"], 3);
    assert_eq!(first.json["items"].as_array().unwrap().len(), 2);
    let second = api(
        &app,
        Method::GET,
        "/api/v1/urls?page=2&page_size=2",
        &key,
        None,
    )
    .await;
    assert_eq!(second.json["total"], 3);
    assert_eq!(second.json["items"].as_array().unwrap().len(), 1);
    let beyond = api(
        &app,
        Method::GET,
        "/api/v1/urls?page=9&page_size=2",
        &key,
        None,
    )
    .await;
    assert_eq!(beyond.json["total"], 3);
    assert_eq!(beyond.json["items"].as_array().unwrap().len(), 0);
}
