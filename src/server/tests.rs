//! Integration tests: the whole application (admin + jump flow) is driven through HTTP with
//! Host headers, the way a browser walks it: entry -> transit layers -> exit -> target.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use tokio::sync::Mutex;
use tower::ServiceExt;

use super::*;
use crate::admin::Credentials;
use crate::core::Core;
use crate::plugins::cloudflare::testing::MockClient;
use crate::plugins::monitor::vendor::MockVendor;
use crate::plugins::{CloudflareConfig, CloudflarePlugin, DomainColor, MonitorPlugin, PluginHost};
use crate::storage::{RootDomainRecord, SwitchesRecord};

const TARGET: &str = "https://target.example/page";
const ENTRY_HOST: &str = "go.entry1.com";

struct Resp {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Resp {
    fn location(&self) -> &str {
        self.headers
            .get(header::LOCATION)
            .expect("缺少 Location")
            .to_str()
            .unwrap()
    }
}

/// The jump flow and the admin each hold their own connection, as in the real server, and both
/// point at one database file
struct App {
    router: Router,
    storage: Arc<Mutex<Storage>>,
    db_path: std::path::PathBuf,
}

impl Drop for App {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = self.db_path.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
}

static NEXT_DB: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn domain(name: &str, pool: DomainPool, prefix: Option<&str>, pooled: bool) -> RootDomainRecord {
    RootDomainRecord {
        root_domain: name.to_string(),
        pool,
        prefix: prefix.map(str::to_string),
        note: None,
        color: None,
        reason: None,
        pooled,
    }
}

/// One entry domain, `transit` transit domains and `exit` exit domains, all pooled
fn app_with_pools(transit: &[&str], exit: &[&str]) -> App {
    let db_path = std::env::temp_dir().join(format!(
        "tiaotiaomao-server-test-{}-{}.db",
        std::process::id(),
        NEXT_DB.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let mut storage = Storage::open(&db_path).unwrap();
    storage
        .add_domain(domain("entry1.com", DomainPool::Entry, Some("go"), true))
        .unwrap();
    for name in transit {
        storage
            .add_domain(domain(name, DomainPool::Transit, None, true))
            .unwrap();
    }
    for name in exit {
        storage
            .add_domain(domain(name, DomainPool::Exit, None, true))
            .unwrap();
    }
    let storage = Arc::new(Mutex::new(storage));
    let auth = AdminAuth::new(Some(
        Credentials::from_password("admin".to_string(), "test-password").unwrap(),
    ));
    // mock plugins: nothing here may reach the network
    let core: SharedCore = Arc::new(std::sync::Mutex::new(Core::with_storage(
        Storage::open(&db_path).unwrap(),
        PluginHost::with_plugins(
            MonitorPlugin::with_vendor(Box::new(MockVendor::new())),
            CloudflarePlugin::with_client(
                Box::new(MockClient::new()),
                CloudflareConfig {
                    api_token: "test-token".into(),
                    account_id: "acc".into(),
                    source_ip: "203.0.113.7".parse().unwrap(),
                },
            ),
        ),
    )));
    App {
        router: build_app(
            storage.clone(),
            core,
            auth,
            PublicConfig::default(),
            crate::admin::SqliteSessionStore::in_memory().unwrap(),
        ),
        storage,
        db_path,
    }
}

fn standard_app() -> App {
    app_with_pools(&["transit1.com", "transit2.com"], &["exit1.com"])
}

async fn send(app: &App, method: Method, host: &str, path: &str) -> Resp {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, host)
        .body(Body::empty())
        .unwrap();
    let response = app.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Resp {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

async fn get(app: &App, host: &str, path: &str) -> Resp {
    send(app, Method::GET, host, path).await
}

#[tokio::test]
async fn domain_check_returns_host_bound_proof_before_admission() {
    let app = standard_app();
    let host = "go.pending.example";
    let nonce = domain_check::nonce();
    let path = domain_check::path(&nonce);
    let response = send(&app, Method::HEAD, host, &path).await;
    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert!(response.body.is_empty());
    assert_eq!(
        response.headers[domain_check::PROOF_HEADER],
        domain_check::proof(host, &nonce).as_str()
    );
    let unknown = get(&app, host, "/missing").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert!(!unknown.headers.contains_key(domain_check::PROOF_HEADER));
}

/// Follow a `Location` of this server by hand: the browser would connect to the host in the URL
async fn follow(app: &App, location: &str) -> Resp {
    let (host, path) = split_location(location);
    get(app, &host, &path).await
}

fn split_location(location: &str) -> (String, String) {
    let rest = location.strip_prefix("https://").expect("不是 https 地址");
    let (host, path) = rest.split_once('/').expect("缺少路径");
    (host.to_string(), format!("/{}", path))
}

/// Create a URL through the admin API (login first) and return its short code
async fn create_url_via_admin(app: &App, body: serde_json::Value) -> String {
    let login = Request::builder()
        .method(Method::POST)
        .uri("/admin/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("username=admin&password=test-password"))
        .unwrap();
    let response = app.router.clone().oneshot(login).await.unwrap();
    assert!(response.status().is_redirection(), "登录应跳转");
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .expect("登录没有返回会话 cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let create = Request::builder()
        .method(Method::POST)
        .uri("/admin/api/urls")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.router.clone().oneshot(create).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let created: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let id = created["id"].as_i64().unwrap();

    let codes = app.storage.lock().await.list_short_codes(id).unwrap();
    assert_eq!(codes.len(), 1, "建网址时应当发一个短码");
    assert_eq!(codes[0].0, ENTRY_HOST);
    codes[0].1.clone()
}

fn url_body(overrides: serde_json::Value) -> serde_json::Value {
    let mut body = serde_json::json!({
        "name": "测试网址",
        "link": TARGET,
        "entry_domain": ENTRY_HOST,
        "transit_layers": 2,
        "exit_mode": "direct",
        "transit_page_override": "follow",
        "exit_page_override": "follow",
    });
    for (key, value) in overrides.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

async fn set_switches(app: &App, dispatch: bool, transit_page: bool, exit_page: bool) {
    app.storage
        .lock()
        .await
        .update_switches(SwitchesRecord {
            dispatch,
            transit_page,
            exit_page,
        })
        .unwrap();
}

fn root_of(host: &str) -> String {
    host.split_once('.').unwrap().1.to_string()
}

// ---------------------------------------------------------------------------
// The full chain, both page switch positions
// ---------------------------------------------------------------------------

#[tokio::test]
async fn full_chain_with_pages_on() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;

    // 入口：302 到第一层中转
    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(entry.status, StatusCode::FOUND);
    let (hop0_host, hop0_path) = split_location(entry.location());
    assert!(root_of(&hop0_host).starts_with("transit"), "{}", hop0_host);
    assert!(hop0_path.starts_with("/_hop/"));
    assert_eq!(entry.headers[header::CACHE_CONTROL], "no-store");

    // 第一层：0.5 秒页面，之后到第二层
    let hop0 = follow(&app, entry.location()).await;
    assert_eq!(hop0.status, StatusCode::OK);
    assert!(hop0.body.contains("正在转接"));
    assert!(hop0.body.contains("第 1 跳，共 3 跳"));
    assert!(hop0.body.contains("},500);"));
    let next = hop0.body.split("location.replace(\"").nth(1).unwrap();
    let hop1_url = next.split('"').next().unwrap().replace("\\u0026", "&");

    // 第二层：另一个中转根域名（够用时不重复）
    let (hop1_host, _) = split_location(&hop1_url);
    assert!(root_of(&hop1_host).starts_with("transit"));
    assert_ne!(root_of(&hop0_host), root_of(&hop1_host));
    let hop1 = follow(&app, &hop1_url).await;
    assert_eq!(hop1.status, StatusCode::OK);
    assert!(hop1.body.contains("正在转接"));
    assert!(hop1.body.contains("第 2 跳，共 3 跳"));
    let next = hop1.body.split("location.replace(\"").nth(1).unwrap();
    let exit_url = next.split('"').next().unwrap().to_string();

    // 出口：0.5 秒页面，之后到目标链接
    let (exit_host, _) = split_location(&exit_url);
    assert_eq!(root_of(&exit_host), "exit1.com");
    let exit = follow(&app, &exit_url).await;
    assert_eq!(exit.status, StatusCode::OK);
    assert!(exit.body.contains("即将到达"));
    assert!(exit.body.contains("第 3 跳，共 3 跳"));
    assert!(exit.body.contains("},500);"));
    assert!(exit
        .body
        .contains(&format!("location.replace(\"{}\")", TARGET)));
}

#[tokio::test]
async fn full_chain_with_pages_off() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    set_switches(&app, false, false, false).await;

    let entry = get(&app, &format!("{}:3102", ENTRY_HOST), &format!("/{}", code)).await;
    assert_eq!(entry.status, StatusCode::FOUND);

    // 两层中转和出口都立即 302，最后一跳是目标链接
    let hop0 = follow(&app, entry.location()).await;
    assert_eq!(hop0.status, StatusCode::FOUND);
    let hop1 = follow(&app, hop0.location()).await;
    assert_eq!(hop1.status, StatusCode::FOUND);
    let (exit_host, _) = split_location(hop1.location());
    assert_eq!(root_of(&exit_host), "exit1.com");
    let exit = follow(&app, hop1.location()).await;
    assert_eq!(exit.status, StatusCode::FOUND);
    assert_eq!(exit.location(), TARGET);
}

#[tokio::test]
async fn url_overrides_beat_the_global_switches() {
    let app = standard_app();
    // 全局：中转页面关、出口页面开。网址：中转强制开、出口强制关
    set_switches(&app, false, false, true).await;
    let code = create_url_via_admin(
        &app,
        url_body(serde_json::json!({
            "transit_page_override": "on",
            "exit_page_override": "off",
        })),
    )
    .await;

    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    let hop0 = follow(&app, entry.location()).await;
    assert_eq!(hop0.status, StatusCode::OK, "中转强制开，应当停 0.5 秒");
    assert!(hop0.body.contains("第 1 跳，共 2 跳"));
    let next = hop0.body.split("location.replace(\"").nth(1).unwrap();
    let hop1 = follow(&app, next.split('"').next().unwrap()).await;
    assert_eq!(hop1.status, StatusCode::OK);
    let next = hop1.body.split("location.replace(\"").nth(1).unwrap();
    let exit = follow(&app, next.split('"').next().unwrap()).await;
    assert_eq!(exit.status, StatusCode::FOUND, "出口强制关，应当立即跳");
    assert_eq!(exit.location(), TARGET);
}

#[tokio::test]
async fn the_two_page_switches_are_independent() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    // 中转页面开、出口页面关
    set_switches(&app, false, true, false).await;

    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    let hop0 = follow(&app, entry.location()).await;
    assert_eq!(hop0.status, StatusCode::OK);
    let next = hop0.body.split("location.replace(\"").nth(1).unwrap();
    let hop1 = follow(&app, next.split('"').next().unwrap()).await;
    let next = hop1.body.split("location.replace(\"").nth(1).unwrap();
    let exit = follow(&app, next.split('"').next().unwrap()).await;
    assert_eq!(exit.status, StatusCode::FOUND);
    assert_eq!(exit.location(), TARGET);

    // 只显示出口时，即使之前经过两次 302，页面也只有一跳。
    set_switches(&app, false, false, true).await;
    let exit = walk_to_exit(&app, &code).await;
    assert!(exit.body.contains("第 1 跳，共 1 跳"));
}

// ---------------------------------------------------------------------------
// Nested exit
// ---------------------------------------------------------------------------

async fn walk_to_exit(app: &App, code: &str) -> Resp {
    let mut current = get(app, ENTRY_HOST, &format!("/{}", code)).await;
    for _ in 0..6 {
        let (host, path) = if current.status == StatusCode::FOUND {
            split_location(current.location())
        } else {
            let next = current.body.split("location.replace(\"").nth(1);
            match next {
                Some(rest) => split_location(rest.split('"').next().unwrap()),
                None => return current,
            }
        };
        let reply = get(app, &host, &path).await;
        if host.ends_with("exit1.com") {
            return reply;
        }
        current = reply;
    }
    panic!("没有走到出口");
}

#[tokio::test]
async fn nested_exit_with_page_stays_then_nests_on_the_same_host() {
    let app = standard_app();
    let code =
        create_url_via_admin(&app, url_body(serde_json::json!({"exit_mode": "nested"}))).await;

    let exit = walk_to_exit(&app, &code).await;
    assert_eq!(exit.status, StatusCode::OK);
    assert!(exit.body.contains("即将到达"));
    assert!(exit.body.contains("第 3 跳，共 3 跳"));
    assert!(exit.body.contains("},500);"));
    assert!(exit.body.contains(&format!("f.src=\"{}\"", TARGET)));
    // 嵌套在这个页面里，不是跳走
    assert!(!exit.body.contains("location.replace"));
}

#[tokio::test]
async fn nested_exit_without_page_nests_at_once() {
    let app = standard_app();
    let code = create_url_via_admin(
        &app,
        url_body(serde_json::json!({"exit_mode": "nested", "exit_page_override": "off"})),
    )
    .await;

    let exit = walk_to_exit(&app, &code).await;
    assert_eq!(exit.status, StatusCode::OK);
    assert!(exit.body.contains(&format!("<iframe src=\"{}\"", TARGET)));
    assert!(!exit.body.contains("setTimeout"));
}

// ---------------------------------------------------------------------------
// Skipping layers
// ---------------------------------------------------------------------------

#[tokio::test]
async fn zero_transit_domains_skips_the_layers_and_goes_to_the_exit() {
    let app = app_with_pools(&[], &["exit1.com"]);
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    set_switches(&app, false, true, false).await;

    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(entry.status, StatusCode::FOUND);
    let (host, _) = split_location(entry.location());
    assert_eq!(root_of(&host), "exit1.com");
    let exit = follow(&app, entry.location()).await;
    assert_eq!(exit.status, StatusCode::FOUND);
    assert_eq!(exit.location(), TARGET);
}

#[tokio::test]
async fn no_schedulable_exit_opens_the_target_directly() {
    let app = app_with_pools(&["transit1.com"], &[]);
    let code = create_url_via_admin(&app, url_body(serde_json::json!({"transit_layers": 1}))).await;
    set_switches(&app, false, true, true).await;

    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    let hop0 = follow(&app, entry.location()).await;
    assert_eq!(hop0.status, StatusCode::OK);
    // 出口抽空：中转页之后直接是目标链接
    assert!(hop0.body.contains("第 1 跳，共 1 跳"));
    assert!(hop0
        .body
        .contains(&format!("location.replace(\"{}\")", TARGET)));
}

#[tokio::test]
async fn empty_pools_send_the_visitor_straight_to_the_target() {
    let app = app_with_pools(&[], &[]);
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;

    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(entry.status, StatusCode::FOUND);
    assert_eq!(entry.location(), TARGET);
}

#[tokio::test]
async fn zero_transit_layers_goes_entry_to_exit() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({"transit_layers": 0}))).await;

    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    let (host, _) = split_location(entry.location());
    assert_eq!(root_of(&host), "exit1.com");
}

#[tokio::test]
async fn dispatch_switch_decides_whether_red_domains_are_drawn() {
    let app = app_with_pools(&["transit1.com"], &["exit1.com"]);
    let code = create_url_via_admin(&app, url_body(serde_json::json!({"transit_layers": 1}))).await;
    {
        let mut storage = app.storage.lock().await;
        storage
            .update_domain_status("transit1.com", DomainColor::Red, "立即处理".to_string())
            .unwrap();
    }

    // 不调度：红色退出抽取，这一层跳过，直接到出口
    set_switches(&app, false, true, true).await;
    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    let (host, _) = split_location(entry.location());
    assert_eq!(root_of(&host), "exit1.com");

    // 允许参与调度：红色继续可抽
    set_switches(&app, true, true, true).await;
    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    let (host, _) = split_location(entry.location());
    assert_eq!(root_of(&host), "transit1.com");
}

#[tokio::test]
async fn every_visit_draws_a_new_chain_and_keeps_the_entry_host() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;

    let first = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    let second = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    // 每次访问有自己的令牌
    assert_ne!(first.location(), second.location());
    // 入口地址不变，两次都能进
    assert_eq!(first.status, StatusCode::FOUND);
    assert_eq!(second.status, StatusCode::FOUND);
}

// ---------------------------------------------------------------------------
// What is not a visit
// ---------------------------------------------------------------------------

#[tokio::test]
async fn unknown_short_code_gets_a_chinese_404() {
    let app = standard_app();
    let reply = get(&app, ENTRY_HOST, "/nosuchcode").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(reply.body.contains("链接不存在"));
    assert!(reply.headers[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .contains("text/html"));
}

#[tokio::test]
async fn host_outside_the_pools_gets_a_chinese_404() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;

    for host in ["unknown.example.org", "evil.entry1.com", "entry1.com"] {
        let reply = get(&app, host, &format!("/{}", code)).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", host);
        assert!(reply.body.contains("域名未接入"), "{}", host);
    }
}

#[tokio::test]
async fn entry_domain_that_is_not_pooled_yet_is_not_served() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    app.storage
        .lock()
        .await
        .update_domain_pooled("entry1.com", false)
        .unwrap();

    let reply = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(reply.body.contains("域名未接入"));
}

#[tokio::test]
async fn other_paths_get_a_chinese_404() {
    let app = standard_app();
    for path in ["/", "/a/b", "/favicon.ico/x"] {
        let reply = get(&app, ENTRY_HOST, path).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", path);
        assert!(!reply.body.is_empty(), "{}", path);
        assert!(reply.body.contains("页面不存在"), "{}", path);
    }
    // 中转域名直接访问也不是空白
    let reply = get(&app, "abc.transit1.com", "/").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(reply.body.contains("域名未接入"));
}

#[tokio::test]
async fn hop_only_answers_on_its_own_host_and_while_valid() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    let (host, path) = split_location(entry.location());

    // 换一个主机名，令牌不能用
    let other = get(&app, "abc.exit1.com", &path).await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
    assert!(other.body.contains("域名未接入"));

    // 令牌不存在或位置越界
    let token = path.split('/').nth(2).unwrap().to_string();
    let missing = get(&app, &host, "/_hop/doesnotexist/0").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert!(missing.body.contains("访问已过期"));
    let beyond = get(&app, &host, &format!("/_hop/{}/9", token)).await;
    assert_eq!(beyond.status, StatusCode::NOT_FOUND);
    let not_a_number = get(&app, &host, &format!("/_hop/{}/x", token)).await;
    assert_eq!(not_a_number.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn only_get_and_head_are_served() {
    let app = standard_app();
    let reply = send(&app, Method::POST, ENTRY_HOST, "/abc").await;
    assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
    assert!(reply.body.contains("不支持的请求方式"));

    let head = send(&app, Method::HEAD, ENTRY_HOST, "/abc").await;
    assert_eq!(head.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn target_that_is_not_a_web_link_is_refused() {
    let app = standard_app();
    // the admin refuses such a link (see the admin tests), so plant it in the database the way
    // old or hand-edited data would be there
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    {
        let mut storage = app.storage.lock().await;
        let mut url = storage.list_urls().unwrap().remove(0);
        url.link = "javascript:alert(1)".to_string();
        storage.update_url(url).unwrap();
    }

    let reply = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY);
    assert!(reply.body.contains("目标链接无效"));
}

#[tokio::test]
async fn admin_stays_reachable_on_any_host() {
    let app = standard_app();
    for host in [ENTRY_HOST, "abc.transit1.com", "localhost:3102"] {
        let reply = get(&app, host, "/admin/login").await;
        assert_eq!(reply.status, StatusCode::OK, "{}", host);
    }
    // 没登录不能改
    let reply = get(&app, ENTRY_HOST, "/admin/api/urls").await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn short_code_survives_deleting_the_transit_pool() {
    // 删除域名只删池里的记录，已经发出的短链仍然可用
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    app.storage
        .lock()
        .await
        .delete_domains(&["transit1.com".to_string(), "transit2.com".to_string()])
        .unwrap();

    let entry = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(entry.status, StatusCode::FOUND);
    let (host, _) = split_location(entry.location());
    assert_eq!(root_of(&host), "exit1.com");
}

#[test]
fn hop_urls_use_the_configured_scheme_and_port() {
    let config = PublicConfig {
        scheme: "http".to_string(),
        port: Some(3102),
    };
    assert_eq!(
        config.hop_url("a.transit1.com", "tok", 2),
        "http://a.transit1.com:3102/_hop/tok/2"
    );
    assert_eq!(
        PublicConfig::default().hop_url("a.transit1.com", "tok", 0),
        "https://a.transit1.com/_hop/tok/0"
    );
}

#[test]
fn public_urls_omit_only_the_schemes_default_port() {
    for (scheme, port, suffix) in [
        ("https", 443, ""),
        ("http", 80, ""),
        ("http", 443, ":443"),
        ("https", 80, ":80"),
        ("https", 8443, ":8443"),
    ] {
        let config = PublicConfig {
            scheme: scheme.to_string(),
            port: Some(port),
        };
        for host in ["go.example.com", "[2001:db8::443]"] {
            let origin = format!("{scheme}://{host}{suffix}");
            let path = "code/a%2Fb?x=%2f&y=:443#part:80";
            assert_eq!(config.entry_url(host, path), format!("{origin}/{path}"));
            assert_eq!(
                config.hop_url(host, "tok", 2),
                format!("{origin}/_hop/tok/2")
            );
        }
    }
}

#[tokio::test]
async fn previously_issued_address_with_default_port_still_opens() {
    let app = app_with_pools(&[], &[]);
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    for host in [ENTRY_HOST, "go.entry1.com:443"] {
        let entry = get(&app, host, &format!("/{code}")).await;
        assert_eq!(entry.status, StatusCode::FOUND);
        assert_eq!(entry.location(), TARGET);
    }
}

#[test]
fn request_host_drops_port_case_and_trailing_dot() {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, "Go.Entry1.com.:3102".parse().unwrap());
    assert_eq!(
        request_host(&headers, &"/x".parse().unwrap()).as_deref(),
        Some("go.entry1.com")
    );
    assert_eq!(
        request_host(&HeaderMap::new(), &"/x".parse().unwrap()),
        None
    );
}

// ---------------------------------------------------------------------------
// Visit statistics: what is counted, and that counting never stops a redirect
// ---------------------------------------------------------------------------

const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
const FIREFOX: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:121.0) Gecko/20100101 Firefox/121.0";

/// An entry request with the given extra headers
async fn visit_with(app: &App, path: &str, headers: &[(&str, &str)]) -> Resp {
    let mut builder = Request::builder()
        .extension(ConnectInfo(
            "104.16.0.0:5555".parse::<SocketAddr>().unwrap(),
        ))
        .method(Method::GET)
        .uri(path)
        .header(header::HOST, ENTRY_HOST);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = app
        .router
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Resp {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

async fn stats_now(app: &App) -> crate::storage::PeriodStats {
    app.storage
        .lock()
        .await
        .visit_stats(&DayRanges::now())
        .unwrap()
        .total
}

#[tokio::test]
async fn a_valid_entry_visit_counts_once_and_people_and_crawlers_count_apart() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    let path = format!("/{}", code);
    for _ in 0..3 {
        let reply = visit_with(&app, &path, &[("user-agent", BROWSER)]).await;
        assert_eq!(reply.status, StatusCode::FOUND);
    }
    for _ in 0..2 {
        visit_with(&app, &path, &[("user-agent", "curl/8.4.0")]).await;
    }
    // no User-Agent at all is a crawler too
    visit_with(&app, &path, &[]).await;
    visit_with(
        &app,
        &path,
        &[("user-agent", "Mozilla/5.0 (compatible; Googlebot/2.1)")],
    )
    .await;

    let total = stats_now(&app).await;
    assert_eq!((total.today.human, total.today.bot), (3, 4));
    assert_eq!(total.today.total(), 7);
    assert_eq!(total.last_7_days.total(), 7);
    assert_eq!(total.last_30_days.total(), 7);
    let stats = app
        .storage
        .lock()
        .await
        .visit_stats(&DayRanges::now())
        .unwrap();
    // counted per entry root domain
    assert_eq!(stats.by_entry["entry1.com"].today.total(), 7);
}

#[tokio::test]
async fn not_found_hops_unknown_hosts_and_admin_pages_are_not_counted() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;

    // unknown short code
    let missing = visit_with(&app, "/nosuchcode", &[("user-agent", BROWSER)]).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    // a host that is not in the pools
    let stranger = get(&app, "go.nowhere.com", &format!("/{}", code)).await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);
    // a path that is not a code
    get(&app, ENTRY_HOST, "/a/b/c").await;
    // the admin
    get(&app, ENTRY_HOST, "/admin/login").await;
    assert_eq!(stats_now(&app).await.last_30_days.total(), 0);

    // one real visit counts once; walking the chain adds nothing
    let entry = visit_with(&app, &format!("/{}", code), &[("user-agent", BROWSER)]).await;
    assert_eq!(entry.status, StatusCode::FOUND);
    let mut location = entry.location().to_string();
    for _ in 0..4 {
        let hop = follow(&app, &location).await;
        match hop
            .body
            .split("location.replace(\"")
            .nth(1)
            .map(|s| s.split('"').next().unwrap().replace("\\u0026", "&"))
        {
            Some(next) if next.starts_with("https://") && next.contains("/_hop/") => {
                location = next
            }
            _ => break,
        }
    }
    assert_eq!(stats_now(&app).await.today.total(), 1);
}

#[tokio::test]
async fn one_visitor_is_counted_once_a_day_however_often_they_come() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    let path = format!("/{}", code);
    let a = [
        ("user-agent", BROWSER),
        ("cf-connecting-ip", "198.51.100.1"),
    ];
    for _ in 0..3 {
        visit_with(&app, &path, &a).await;
    }
    let today = stats_now(&app).await.today;
    assert_eq!((today.human, today.visitors), (3, 1));

    // another address, then another User-Agent: each is a different visitor
    visit_with(
        &app,
        &path,
        &[
            ("user-agent", BROWSER),
            ("cf-connecting-ip", "198.51.100.2"),
        ],
    )
    .await;
    visit_with(
        &app,
        &path,
        &[
            ("user-agent", FIREFOX),
            ("cf-connecting-ip", "198.51.100.1"),
        ],
    )
    .await;
    let today = stats_now(&app).await.today;
    assert_eq!((today.human, today.visitors), (5, 3));

    // crawlers are visits but never visitors
    visit_with(
        &app,
        &path,
        &[
            ("user-agent", "curl/8.4.0"),
            ("cf-connecting-ip", "198.51.100.9"),
        ],
    )
    .await;
    let today = stats_now(&app).await.today;
    assert_eq!((today.bot, today.visitors), (1, 3));
}

#[tokio::test]
async fn the_visitor_comes_from_cf_connecting_ip_and_never_from_x_forwarded_for() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    let path = format!("/{}", code);
    // same Cloudflare address, a different forged X-Forwarded-For each time: one visitor
    for forged in ["203.0.113.1", "203.0.113.2", "203.0.113.3"] {
        visit_with(
            &app,
            &path,
            &[
                ("user-agent", BROWSER),
                ("cf-connecting-ip", "198.51.100.1"),
                ("x-forwarded-for", forged),
            ],
        )
        .await;
    }
    assert_eq!(stats_now(&app).await.today.visitors, 1);
    // different Cloudflare addresses behind one forged X-Forwarded-For: two visitors
    for real in ["198.51.100.5", "198.51.100.6"] {
        visit_with(
            &app,
            &path,
            &[
                ("user-agent", BROWSER),
                ("cf-connecting-ip", real),
                ("x-forwarded-for", "203.0.113.1"),
            ],
        )
        .await;
    }
    assert_eq!(stats_now(&app).await.today.visitors, 3);
}

#[tokio::test]
async fn a_failing_statistics_write_does_not_stop_the_redirect() {
    let app = standard_app();
    let code = create_url_via_admin(&app, url_body(serde_json::json!({}))).await;
    let path = format!("/{}", code);
    let before = visit_with(&app, &path, &[("user-agent", BROWSER)]).await;
    app.storage.lock().await.drop_visit_tables_for_test();
    let after = visit_with(&app, &path, &[("user-agent", BROWSER)]).await;
    assert_eq!(after.status, StatusCode::FOUND);
    assert_eq!(after.status, before.status);
    let (host, route) = split_location(after.location());
    assert!(root_of(&host).starts_with("transit"), "{}", host);
    assert!(route.starts_with("/_hop/"));
    // and the chain still opens
    assert_eq!(follow(&app, after.location()).await.status, StatusCode::OK);
}

// ============================================================================
// 多目标网址：自动挑可用、发布页、随机二级前缀
// ============================================================================

/// 本地假线路服务：`/ok` 回 200，`/missing` 回 404，`/bad` 回 502。
/// 返回地址前缀（`http://127.0.0.1:端口`）和停止开关。
fn mock_target_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let stop = running.clone();
    std::thread::spawn(move || {
        while stop.load(std::sync::atomic::Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    // Windows 上 accept 出来的套接字会继承监听套接字的非阻塞模式，
                    // 先改回阻塞，read 才能等请求到齐
                    let _ = stream.set_nonblocking(false);
                    // 读满请求头再回答：一次 read 可能只拿到半行，拿不到就当这条连接没请求
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                        if buf.len() > 8192 {
                            break;
                        }
                    }
                    if buf.is_empty() {
                        continue;
                    }
                    let request = String::from_utf8_lossy(&buf).to_string();
                    let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let (code, reason) = if path.starts_with("/ok") {
                        ("200", "OK")
                    } else if path.starts_with("/bad") {
                        ("502", "Bad Gateway")
                    } else {
                        ("404", "Not Found")
                    };
                    let body = "hello";
                    let response = format!(
                        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        code,
                        reason,
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                // 客户端中途复位的连接会让 accept 报一次错；那只是这一条连接，继续等
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
        }
    });
    (format!("http://{}", addr), running)
}

fn multi_url_body(link: &str, targets: &[(&str, bool)], target_mode: &str) -> serde_json::Value {
    serde_json::json!({
        "name": "多线路",
        "link": link,
        "entry_domain": ENTRY_HOST,
        "transit_layers": 0,
        "exit_mode": "direct",
        "target_mode": target_mode,
        "targets": targets.iter().map(|(link, enabled)| serde_json::json!({
            "link": link, "weight": 100, "enabled": enabled
        })).collect::<Vec<_>>(),
    })
}

#[tokio::test]
async fn auto_mode_takes_the_first_line_that_answers() {
    let (base, stop) = mock_target_server();
    // 只有入口，没有中转和出口：选中的目标直接成为跳转地址
    let app = app_with_pools(&[], &[]);
    let code = create_url_via_admin(
        &app,
        multi_url_body(
            &format!("{}/ok", base),
            &[
                (&format!("{}/missing", base), true),
                (&format!("{}/bad", base), true),
                (&format!("{}/ok", base), true),
            ],
            "auto",
        ),
    )
    .await;
    let reply = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(reply.status, StatusCode::FOUND);
    assert_eq!(reply.location(), format!("{}/ok", base));
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
}

#[tokio::test]
async fn auto_mode_falls_back_to_the_board_when_every_line_fails() {
    let (base, stop) = mock_target_server();
    let app = app_with_pools(&[], &[]);
    let code = create_url_via_admin(
        &app,
        multi_url_body(
            &format!("{}/missing", base),
            &[
                (&format!("{}/missing", base), true),
                (&format!("{}/bad", base), true),
            ],
            "auto",
        ),
    )
    .await;
    let reply = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("不可用"), "{}", reply.body);
    assert!(reply.body.contains("请选择一条线路打开"));
    // 兜底页也允许手选，操作只指向当前访问。
    assert!(reply.body.contains("/pick/"));
    assert!(!reply.body.contains(&format!("/{}/t/", code)));
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
}

#[tokio::test]
async fn board_lists_every_enabled_line_with_its_status() {
    let (base, stop) = mock_target_server();
    let app = app_with_pools(&[], &[]);
    let code = create_url_via_admin(
        &app,
        serde_json::json!({
            "name": "发布页站点",
            "link": format!("{}/ok", base),
            "entry_domain": ENTRY_HOST,
            "transit_layers": 0,
            "target_mode": "board",
            "targets": [
                {"link": format!("{}/ok", base), "weight": 100, "enabled": true},
                {"link": format!("{}/missing", base), "weight": 90, "enabled": true},
                {"link": format!("{}/bad", base), "weight": 80, "enabled": false}
            ],
        }),
    )
    .await;
    let reply = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(!reply.body.contains("发布页站点"));
    assert!(reply.body.contains("<title>选择线路</title>"));
    assert!(reply.body.contains("127.0.0.1"));
    assert!(!reply.body.contains(&base));
    assert!(reply.body.contains("可用"), "{}", reply.body);
    assert!(reply.body.contains("不可用"));
    // 停用的第三条不出现
    assert!(!reply.body.contains(&format!("{}/bad", base)));
    assert!(reply.body.contains("action=\"/_hop/"));
    assert!(reply.body.contains("1 / 2 条可用"));
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
}

#[tokio::test]
async fn a_line_on_the_board_is_counted_and_jumps_through_the_chain() {
    let (base, stop) = mock_target_server();
    let app = standard_app();
    set_switches(&app, false, false, false).await;
    let code = create_url_via_admin(
        &app,
        serde_json::json!({
            "name": "发布页站点",
            "link": format!("{}/ok", base),
            "entry_domain": ENTRY_HOST,
            "transit_layers": 2,
            "target_mode": "board",
            "targets": [{"link": format!("{}/ok", base), "weight": 100, "enabled": true}],
        }),
    )
    .await;
    let entry = visit_with(&app, &format!("/{}", code), &[("user-agent", BROWSER)]).await;
    let first = follow(&app, entry.location()).await;
    let second = follow(&app, first.location()).await;
    let (exit, path) = split_location(second.location());
    assert_eq!(root_of(&exit), "exit1.com");
    let board = get(&app, &exit, &path).await;
    // 发布页本身不计数
    assert_eq!(stats_now(&app).await.today.human, 0);
    let action = board
        .body
        .split_once("action=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    assert_eq!(
        send(&app, Method::POST, ENTRY_HOST, action).await.status,
        StatusCode::NOT_FOUND
    );
    let click = send(&app, Method::POST, &exit, action).await;
    assert_eq!(click.status, StatusCode::FOUND);
    assert_eq!(click.location(), format!("{}/ok", base));
    // 重试仍按原入口的访客计一次。
    assert_eq!(
        send(&app, Method::POST, &exit, action).await.location(),
        click.location()
    );
    assert_eq!(stats_now(&app).await.today.human, 1);
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
}

#[tokio::test]
async fn single_mode_keeps_the_first_target_and_ignores_later_ones() {
    let (base, stop) = mock_target_server();
    let app = app_with_pools(&[], &[]);
    let code = create_url_via_admin(
        &app,
        multi_url_body(
            &format!("{}/missing", base),
            &[
                (&format!("{}/missing", base), true),
                (&format!("{}/ok", base), true),
            ],
            "single",
        ),
    )
    .await;
    let reply = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(reply.status, StatusCode::FOUND);
    // 单网址不检测，第一条是什么就打开什么
    assert_eq!(reply.location(), format!("{}/missing", base));
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
}

#[tokio::test]
async fn prefix_mode_opens_the_chosen_lines_own_domain_with_a_prefix() {
    let app = app_with_pools(&[], &[]);
    let code = create_url_via_admin(
        &app,
        serde_json::json!({
            "name": "前缀",
            "link": "https://a.com/",
            "entry_domain": ENTRY_HOST,
            "transit_layers": 0,
            "target_mode": "single",
            "open_mode": "prefix",
            "prefix_length": 4,
            "targets": [
                {"link": "https://b.com/", "weight": 100, "enabled": true},
                {"link": "https://c.com/", "weight": 10, "enabled": true}
            ],
        }),
    )
    .await;
    let reply = get(&app, ENTRY_HOST, &format!("/{}", code)).await;
    assert_eq!(reply.status, StatusCode::FOUND);
    let location = reply.location().to_string();
    let host = location
        .strip_prefix("https://")
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let label = host
        .strip_suffix(".b.com")
        .expect("前缀加在第一条线路自己的域名前面");
    assert_eq!(label.len(), 4);
    assert!(label.chars().all(|c| c.is_ascii_lowercase()));
}

#[tokio::test]
async fn prefix_mode_is_refused_when_a_line_is_not_a_root_domain() {
    let app = app_with_pools(&[], &[]);
    let login = Request::builder()
        .method(Method::POST)
        .uri("/admin/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("username=admin&password=test-password"))
        .unwrap();
    let response = app.router.clone().oneshot(login).await.unwrap();
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let create = Request::builder()
        .method(Method::POST)
        .uri("/admin/api/urls")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .body(Body::from(
            serde_json::json!({
                "name": "前缀",
                "link": "https://a.com/",
                "entry_domain": ENTRY_HOST,
                "open_mode": "prefix",
                "targets": [
                    {"link": "https://a.com/", "enabled": true},
                    {"link": "https://sub.b.com/", "enabled": true}
                ],
            })
            .to_string(),
        ))
        .unwrap();
    let response = app.router.clone().oneshot(create).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("sub.b.com"), "{}", text);
}
