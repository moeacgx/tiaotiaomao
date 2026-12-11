use std::collections::VecDeque;

use super::*;
use crate::admin::domain_access::CheckError;

fn route(domain: &str) -> String {
    format!("/admin/api/domains/{domain}/access")
}

#[tokio::test]
async fn domain_access_without_cloudflare_reports_failures_and_allows_retry() {
    let mut app = App::with_settings("manual-access").await;
    let attempts = Mutex::new(VecDeque::from([
        Err(CheckError("dns", "未获得解析结果".into())),
        Err(CheckError("https", "未收到 HTTPS 响应".into())),
        Err(CheckError("origin", "未能确认回源".into())),
        Ok(()),
        Ok(()),
        Ok(()),
        Err(CheckError("origin", "未能确认回源".into())),
    ]));
    let mut state = AppState::new(
        app.core.clone(),
        AdminAuth::new(None),
        Arc::new(PublicConfig::default()),
        app.sessions.clone(),
    );
    state.domain_probe = state
        .domain_probe
        .with_fake(Arc::new(move |host, public, _| {
            if host.ends_with(".entry.example") {
                assert_eq!(host, "go.entry.example");
            } else {
                let (prefix, root) = host.split_once('.').unwrap();
                assert!(matches!(root, "mid.example" | "out.example"));
                assert!((3..=8).contains(&prefix.len()));
                assert!(prefix.bytes().all(|b| b.is_ascii_lowercase()));
            }
            assert_eq!(public.scheme, "https");
            attempts.lock().unwrap().pop_front().unwrap()
        }));
    app.router = create_admin_router(state);

    app.add_domain("entry.example", "entry", Some("go")).await;
    app.add_domain("mid.example", "transit", None).await;
    app.add_domain("out.example", "exit", None).await;
    assert!(app
        .core
        .lock()
        .unwrap()
        .storage()
        .pending_legacy_domains()
        .unwrap()
        .is_empty());
    let page = app.get("/admin/domains").await.text;
    for word in [
        "待验证",
        "go.entry.example",
        "设置 DNS 解析",
        "宝塔或 Nginx",
        "通配解析",
    ] {
        assert!(page.contains(word));
    }
    assert!(!page.contains("Cloudflare 自动接入"));

    let endpoint = route("entry.example");
    let body = json!({"method": "manual"});
    let unauthorized = app
        .send(
            Method::POST,
            &endpoint,
            Some(("application/json", body.to_string())),
            false,
        )
        .await;
    assert_eq!(unauthorized.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        app.post(&route("missing.example"), body.clone())
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.post(&endpoint, json!({"method": "cloudflare"}))
            .await
            .status,
        StatusCode::BAD_REQUEST
    );

    for stage in ["dns", "https", "origin", "available"] {
        let result = app.post(&endpoint, body.clone()).await.json();
        assert_eq!(result["stage"], stage, "{result}");
        assert_eq!(result["pooled"], stage == "available");
    }
    assert!(app
        .get("/admin/domains")
        .await
        .text
        .contains("data-pooled=\"true\""));
    for domain in ["mid.example", "out.example"] {
        assert_eq!(
            app.post(&route(domain), body.clone()).await.json()["pooled"],
            true
        );
    }
    assert_eq!(app.post(&endpoint, body).await.json()["pooled"], false);
    assert!(app.cf.state().calls.is_empty());
}

#[tokio::test]
async fn domain_access_cloudflare_is_opt_in_and_rechecks_origin() {
    let mut app = App::with_settings("optional-cloudflare").await;
    let mut state = AppState::new(
        app.core.clone(),
        AdminAuth::new(None),
        Arc::new(PublicConfig::default()),
        app.sessions.clone(),
    );
    let attempts = Mutex::new(VecDeque::from([
        Err(CheckError("origin", "未能确认回源".into())),
        Ok(()),
    ]));
    state.domain_probe = state.domain_probe.with_fake(Arc::new(move |_, _, _| {
        attempts.lock().unwrap().pop_front().unwrap()
    }));
    app.router = create_admin_router(state);
    app.add_domain("mid.example", "transit", None).await;
    app.put(CF_SETTINGS, cf_body(&app, "mock-token")).await;
    let page = app.get("/admin/domains").await.text;
    assert!(page.contains("Cloudflare 自动接入"));
    assert!(page.contains("value=\"manual\" checked"));
    assert_eq!(crate::runtime::cloudflare_pass(&app.core).pooled, 0);
    assert!(app.cf.state().calls.is_empty());

    app.cf.add_zone("mid.example", "active");
    let body = json!({"method": "cloudflare"});
    let failed = app.post(&route("mid.example"), body.clone()).await.json();
    assert_eq!(failed["stage"], "origin");
    assert_eq!(failed["pooled"], false);
    let passed = app.post(&route("mid.example"), body).await.json();
    assert_eq!(passed["stage"], "available");
    assert_eq!(passed["pooled"], true);
    assert_eq!(app.cf.state().records.len(), 2);

    app.put(
        "/admin/api/plugins/cloudflare/enabled",
        json!({"enabled": false}),
    )
    .await;
    assert!(!app
        .get("/admin/domains")
        .await
        .text
        .contains("Cloudflare 自动接入"));
}

#[test]
fn domain_access_discards_older_and_deleted_attempts() {
    let mut storage = Storage::in_memory().unwrap();
    let record =
        crate::admin::validate::new_domain_record("mid.example", "transit", None, None).unwrap();
    storage.register_domain_for_access(record.clone()).unwrap();
    storage
        .begin_domain_access("mid.example", "manual", "first")
        .unwrap();
    storage
        .begin_domain_access("mid.example", "cloudflare", "second")
        .unwrap();
    assert!(!storage
        .finish_domain_access("mid.example", "first", true)
        .unwrap());
    assert!(storage
        .finish_domain_access("mid.example", "second", true)
        .unwrap());
    storage
        .begin_domain_access("mid.example", "manual", "before-delete")
        .unwrap();
    storage.delete_domains(&["mid.example".into()]).unwrap();
    storage.register_domain_for_access(record).unwrap();
    assert!(!storage
        .finish_domain_access("mid.example", "before-delete", true)
        .unwrap());
    assert!(!storage.get_domain("mid.example").unwrap().pooled);
}
