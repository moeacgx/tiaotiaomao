use super::*;
use crate::plugins::cloudflare::SourceIpDetector;
use crate::plugins::ENV_SOURCE_IP;

const DETECT: &str = "/admin/api/plugins/cloudflare/detect-source-ip";

/// 模拟出口地址服务，只监听回环地址，测试退出时停止。
async fn mock_ip_service(
    app: &mut App,
    status: StatusCode,
    body: &'static str,
    delay: Duration,
    timeout: Duration,
) -> tokio::task::AbortHandle {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/ip", listener.local_addr().unwrap());
    let router = Router::new().route(
        "/ip",
        axum::routing::get(move |headers: HeaderMap| async move {
            for name in [
                "authorization",
                "cookie",
                "cf-connecting-ip",
                "x-forwarded-for",
            ] {
                assert!(!headers.contains_key(name), "不应向检测服务发送 {name}");
            }
            tokio::time::sleep(delay).await;
            (status, body)
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let mut state = AppState::new(
        app.core.clone(),
        AdminAuth::new(None),
        Arc::new(PublicConfig::default()),
        app.sessions.clone(),
    );
    state.source_ip_detector = SourceIpDetector::for_test(url, timeout);
    state.domain_probe = state.domain_probe.with_fake(Arc::new(|_, _, _| Ok(())));
    app.router = create_admin_router(state);
    server.abort_handle()
}

#[tokio::test]
async fn cloudflare_origin_ip_auto_detect_only_when_no_valid_setting_exists() {
    let app = App::with_settings("origin-ip-unset").await;
    let page = app.get("/admin/cloudflare").await.text;
    assert!(page.contains("data-plugin-origin-auto=\"true\""));
    assert!(page.contains("data-plugin-origin-detect"));
    assert!(page.contains("data-plugin-origin-edit"));
    assert!(page.contains("服务器的公网出口地址"));
    assert!(!app
        .get("/admin/monitor")
        .await
        .text
        .contains("data-plugin-origin-auto"));

    let app = App::with_env("origin-ip-env", &[(ENV_SOURCE_IP, "2606:4700::1111")]).await;
    let page = app.get("/admin/cloudflare").await.text;
    assert!(page.contains("data-plugin-origin-auto=\"false\""));
    assert!(page.contains("placeholder=\"2606:4700::1111\""));
    assert!(page.contains("data-plugin-origin-detect") && page.contains("data-plugin-origin-edit"));

    app.put(CF_SETTINGS, json!({"settings": {ENV_SOURCE_IP: "8.8.4.4"}}))
        .await;
    let page = app.get("/admin/cloudflare").await.text;
    assert!(page.contains("data-plugin-origin-auto=\"false\""));
    assert!(page.contains("value=\"8.8.4.4\""));

    crate::runtime::lock(&app.core)
        .set_plugin_setting("cloudflare", ENV_SOURCE_IP, Some("无效的旧配置"))
        .unwrap();
    let page = app.get("/admin/cloudflare").await.text;
    assert!(page.contains("data-plugin-origin-auto=\"false\""));
    assert!(page.contains("value=\"无效的旧配置\""));

    let app = App::with_env("origin-ip-invalid-env", &[(ENV_SOURCE_IP, "无效 IP")]).await;
    assert!(app
        .get("/admin/cloudflare")
        .await
        .text
        .contains("data-plugin-origin-auto=\"true\""));
}

#[tokio::test]
async fn cloudflare_origin_ip_detects_both_families_and_only_save_updates_dns_configuration() {
    for (ip, record_type, domain) in [
        ("8.8.4.4", "A", "origin-v4.example"),
        ("2606:4700::1111", "AAAA", "origin-v6.example"),
    ] {
        let mut app = App::with_env(
            domain,
            &[
                ("CLOUDFLARE_API_TOKEN", "mock-token"),
                ("CLOUDFLARE_ACCOUNT_ID", "mock-account"),
            ],
        )
        .await;
        assert_eq!(
            app.add_domain(domain, "transit", None).await.status,
            StatusCode::OK
        );
        app.cf.add_zone(domain, "active");
        let server = mock_ip_service(
            &mut app,
            StatusCode::OK,
            ip,
            Duration::ZERO,
            Duration::from_secs(2),
        )
        .await;
        let reply = app.post(DETECT, json!({})).await;
        server.abort();
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        assert_eq!(reply.json()["ip"], ip);
        assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
        let settings = app.get(CF_SETTINGS).await.json();
        assert_eq!(settings_field(&settings, ENV_SOURCE_IP)["source"], "unset");
        let add_route = "/admin/api/plugins/cloudflare/add";
        let before = app
            .post(add_route, json!({"domains": [domain]}))
            .await
            .json();
        assert_eq!(before[0]["status"], "config_error");
        assert!(app.cf.state().calls.is_empty());

        let saved = app
            .put(CF_SETTINGS, json!({"settings": {ENV_SOURCE_IP: ip}}))
            .await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
        let fields = app.get(CF_SETTINGS).await.json();
        assert_eq!(settings_field(&fields, ENV_SOURCE_IP)["display"], ip);
        assert!(app.cf.state().calls.is_empty());

        let after = app
            .post(add_route, json!({"domains": [domain]}))
            .await
            .json();
        assert_eq!(after[0]["pooled"], true, "{after}");
        let cf = app.cf.state();
        assert_eq!(cf.records.len(), 2);
        let names: Vec<&str> = cf
            .records
            .iter()
            .map(|(_, record)| {
                assert_eq!(record.record_type, record_type);
                assert_eq!(record.content, ip);
                assert!(record.proxied);
                record.name.as_str()
            })
            .collect();
        assert_eq!(names, [domain, &format!("*.{domain}")]);
    }
}

#[tokio::test]
async fn cloudflare_origin_ip_failure_preserves_configuration_and_checks_admin_access() {
    let mut app = App::with_env("origin-ip-failure", &[(ENV_SOURCE_IP, "8.8.4.4")]).await;
    for (status, body, delay, timeout) in [
        (
            StatusCode::BAD_GATEWAY,
            "1.1.1.1",
            Duration::ZERO,
            Duration::from_secs(2),
        ),
        (
            StatusCode::OK,
            "内网地址",
            Duration::ZERO,
            Duration::from_secs(2),
        ),
        (
            StatusCode::OK,
            "100.64.1.2",
            Duration::ZERO,
            Duration::from_secs(2),
        ),
        (
            StatusCode::OK,
            "1.1.1.1",
            Duration::from_secs(1),
            Duration::from_millis(50),
        ),
    ] {
        let server = mock_ip_service(&mut app, status, body, delay, timeout).await;
        assert_eq!(
            app.send(Method::POST, DETECT, None, false).await.status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            app.send(Method::POST, DETECT, None, true).await.status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            app.post(DETECT, json!({"url": "http://example.invalid/"}))
                .await
                .status,
            StatusCode::BAD_REQUEST
        );
        let reply = app.post(DETECT, json!({})).await;
        server.abort();
        assert_eq!(reply.status, StatusCode::BAD_GATEWAY, "{}", reply.text);
        assert!(reply.json()["error"]
            .as_str()
            .unwrap()
            .contains("重试或手动填写"));
        let settings = app.get(CF_SETTINGS).await.json();
        assert_eq!(
            settings_field(&settings, ENV_SOURCE_IP)["display"],
            "8.8.4.4"
        );
        assert_eq!(settings_field(&settings, ENV_SOURCE_IP)["source"], "env");
        assert!(app.cf.state().calls.is_empty());
    }
}
