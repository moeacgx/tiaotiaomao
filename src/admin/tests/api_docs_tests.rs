//! Tests of the "API 对接" page and `GET /api/v1/openapi.json`: the document is public and
//! parses, it lists exactly the interfaces the page lists, and neither carries a real key.

use axum::http::{header, Method, StatusCode};
use serde_json::Value;

use super::App;

fn new_key(app: &App) -> String {
    let mut core = crate::runtime::lock(&app.core);
    core.storage_mut()
        .create_api_key(
            "docs",
            &crate::storage::ALL_PERMISSIONS.map(String::from),
            None,
        )
        .unwrap()
        .1
}

/// The `GET /path` pairs the page marks with `data-endpoint`
fn page_endpoints(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in html.split("data-endpoint=\"").skip(1) {
        if let Some(end) = part.find('"') {
            out.push(part[..end].to_string());
        }
    }
    out.sort();
    out
}

/// The path and method pairs of an OpenAPI document
fn document_endpoints(doc: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (path, item) in doc["paths"].as_object().expect("paths") {
        for method in item.as_object().expect("method map").keys() {
            out.push(format!("{} {}", method.to_uppercase(), path));
        }
    }
    out.sort();
    out
}

#[tokio::test]
async fn openapi_is_public_parses_and_lists_the_same_endpoints_as_the_page() {
    let app = App::new("api-docs-openapi").await;
    let key = new_key(&app);

    let open = app
        .send(Method::GET, "/api/v1/openapi.json", None, false)
        .await;
    assert_eq!(open.status, StatusCode::OK, "{}", open.text);
    let content_type = open
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.starts_with("application/json"),
        "{content_type}"
    );
    let doc: Value = serde_json::from_str(&open.text).expect("openapi.json parses");
    assert_eq!(doc["openapi"], "3.0.3");
    assert_eq!(doc["info"]["title"], "跳跳猫 TiaoTiaoMao 对外 API");
    assert!(doc["components"]["securitySchemes"]["bearerAuth"].is_object());
    assert!(doc["components"]["securitySchemes"]["apiKeyAuth"].is_object());
    assert!(doc["components"]["schemas"]["Url"].is_object());
    assert!(doc["components"]["schemas"]["Error"].is_object());
    let description = doc["info"]["description"].as_str().unwrap_or_default();
    assert!(description.contains("权限"));
    assert!(description.contains("幂等"));
    assert!(description.contains("编号"));

    // openapi.json itself needs no key, and no example carries one
    assert!(!open.text.contains(&key));
    assert!(!open.text.contains("mh_"));

    let page = app.send(Method::GET, "/admin/api", None, true).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_eq!(page_endpoints(&page.text), document_endpoints(&doc));
    assert!(!page.text.contains(&key));
}

#[tokio::test]
async fn the_page_needs_login_and_shows_the_four_main_tabs() {
    let app = App::new("api-docs-page").await;
    let anonymous = app.send(Method::GET, "/admin/api", None, false).await;
    assert!(anonymous.status.is_redirection(), "{}", anonymous.status);
    assert_eq!(
        anonymous
            .headers
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/admin/login")
    );

    let page = app.send(Method::GET, "/admin/api", None, true).await;
    assert_eq!(page.status, StatusCode::OK);
    for section in ["keys", "api", "mcp", "calls"] {
        assert!(page.text.contains(&format!("data-section=\"{section}\"")));
    }
    for guide in ["start", "reference", "scenarios", "try", "connect", "tools"] {
        assert!(page.text.contains(&format!("data-guide=\"{guide}\"")));
    }
    assert!(page.text.contains("/api/v1/openapi.json"));
    assert!(page.text.contains("请手动粘贴密钥"));
    assert!(page.text.contains("每把密钥同时支持 API 和 MCP"));
    let unified = app.send(Method::GET, "/admin/api-mcp", None, true).await;
    assert_eq!(unified.status, StatusCode::OK);
    for id in ["key-form", "key-plain", "calls-rows", "try-key"] {
        assert_eq!(unified.text.matches(&format!("id=\"{id}\"")).count(), 1);
    }
}

#[tokio::test]
async fn examples_use_a_placeholder_instead_of_a_real_key() {
    let app = App::new("api-docs-examples").await;
    let key = new_key(&app);
    let page = app.send(Method::GET, "/admin/api", None, true).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.text.contains(&key), "a real key leaked into the page");
    assert!(page.text.contains("mh_你的密钥"));
    assert!(page.text.contains("Authorization: Bearer mh_你的密钥"));
    assert!(page.text.contains("X-API-Key: mh_你的密钥"));
    // the three languages and their copy buttons are all there
    assert!(page.text.contains("复制 curl"));
    assert!(page.text.contains("复制 Python"));
    assert!(page.text.contains("复制 JavaScript"));
}
