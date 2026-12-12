//! Admin backend tests: every page renders, and the key API calls create, read, update and
//! delete. The monitor vendor and the Cloudflare client are mocks; nothing leaves the process.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

use super::handlers::AppState;
use super::{create_admin_router, AdminAuth, Credentials, SqliteSessionStore};
use crate::core::Core;
use crate::plugins::cloudflare::testing::MockClient;
use crate::plugins::monitor::vendor::{MockVendor, VendorError};
use crate::plugins::monitor::ProvinceResult;
use crate::plugins::{CloudflareConfig, CloudflarePlugin, MonitorPlugin, PluginHost};
use crate::runtime::SharedCore;
use crate::server::PublicConfig;
use crate::storage::Storage;
use crate::update::testing::FakeSource;
use crate::update::Updater;

struct App {
    router: Router,
    cookie: String,
    cf: MockClient,
    certs: PathBuf,
    core: SharedCore,
    /// The "installed program" the built-in update replaces (a temp file, never the test binary)
    update_exe: PathBuf,
    update_dir: PathBuf,
    update_source: Arc<FakeSource>,
    /// 会话存储。同一个句柄可以再搭一个路由，模拟服务重启后换新进程。
    sessions: SqliteSessionStore,
}

mod account_tests;
mod api_docs_tests;
mod api_tests;
mod cloudflare_origin_ip_tests;
mod domain_access_tests;
mod mcp_tests;
mod update_tests;

impl Drop for App {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.certs);
        let _ = std::fs::remove_dir_all(&self.update_dir);
    }
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text)
            .unwrap_or_else(|_| panic!("not JSON ({}): {}", self.status, self.text))
    }
}

fn province(available: bool) -> ProvinceResult {
    if available {
        ProvinceResult::Available
    } else {
        ProvinceResult::Unavailable { failed_ratio: 1.0 }
    }
}

impl App {
    /// A logged-in app: in-memory storage, mock Cloudflare, mock monitor vendor
    async fn new(name: &str) -> App {
        let mut app = App::logged_out(name);
        app.login().await;
        app
    }

    /// 模拟一次服务重启：同一份数据、同一个会话库，重新搭一个路由
    fn restarted(&self) -> Router {
        let credentials = Credentials::from_password("admin".to_string(), "secret-pass").unwrap();
        let state = AppState::new(
            self.core.clone(),
            AdminAuth::new(Some(credentials)),
            Arc::new(PublicConfig::default()),
            self.sessions.clone(),
        )
        .without_boce_key_check();
        create_admin_router(state)
    }

    /// 登录一次，返回这次登录的 cookie（不覆盖 `self.cookie`）
    async fn fresh_login(&mut self) -> String {
        let response = self
            .send(
                Method::POST,
                "/admin/login",
                Some((
                    "application/x-www-form-urlencoded",
                    "username=admin&password=secret-pass".to_string(),
                )),
                false,
            )
            .await;
        assert_eq!(response.status, StatusCode::SEE_OTHER);
        response.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    async fn login(&mut self) {
        self.cookie = self.fresh_login().await;
    }

    fn logged_out(name: &str) -> App {
        App::build(name, PublicConfig::default())
    }

    async fn with_public(name: &str, public: PublicConfig) -> App {
        let mut app = App::build(name, public);
        app.login().await;
        app
    }

    fn build(name: &str, public: PublicConfig) -> App {
        App::build_with(name, public, |_, _| {})
    }

    /// `tweak` may change the fake release and the updater before the app starts
    fn build_with(
        name: &str,
        public: PublicConfig,
        tweak: impl FnOnce(&mut FakeSource, &mut Updater),
    ) -> App {
        let update_dir = std::env::temp_dir().join(format!(
            "tiaotiaomao-admin-update-{}-{}",
            std::process::id(),
            name
        ));
        let _ = std::fs::remove_dir_all(&update_dir);
        std::fs::create_dir_all(&update_dir).unwrap();
        let update_exe = update_dir.join(if cfg!(windows) {
            "tiaotiaomao.exe"
        } else {
            "tiaotiaomao"
        });
        std::fs::write(&update_exe, b"OLD PROGRAM").unwrap();
        let mut fake = FakeSource::new("v1.4.1");
        let asset = crate::update::ASSET_LINUX;
        let mut updater =
            Updater::for_test(Arc::new(FakeSource::new("v1.4.1")), &update_exe, asset);
        tweak(&mut fake, &mut updater);
        let update_source = Arc::new(fake);
        updater.source = update_source.clone();

        let certs = std::env::temp_dir().join(format!(
            "tiaotiaomao-admin-test-{}-{}",
            std::process::id(),
            name
        ));
        let _ = std::fs::remove_dir_all(&certs);
        let cf = MockClient::new();
        let plugin = CloudflarePlugin::with_client(
            Box::new(cf.clone()),
            CloudflareConfig {
                api_token: "test-token".into(),
                account_id: "acc".into(),
                source_ip: "203.0.113.7".parse().unwrap(),
            },
        );
        let mut vendor = MockVendor::new();
        let provinces = |flags: &[bool]| {
            Ok(flags
                .iter()
                .enumerate()
                .map(|(i, ok)| (format!("省{}", i), province(*ok)))
                .collect())
        };
        vendor.set_result("fine.com", provinces(&[true, true, true]));
        vendor.set_result("sick.com", provinces(&[false, false, false]));
        vendor.set_result("down.com", Err(VendorError::Timeout));

        let credentials = Credentials::from_password("admin".to_string(), "secret-pass").unwrap();
        // the core holds both mock plugins: the admin must use these instances, not its own
        let core: SharedCore = Arc::new(Mutex::new(Core::with_storage(
            Storage::in_memory().unwrap(),
            PluginHost::with_plugins(MonitorPlugin::with_vendor(Box::new(vendor)), plugin),
        )));
        let sessions = SqliteSessionStore::in_memory().unwrap();
        let mut state = AppState::new(
            core.clone(),
            AdminAuth::new(Some(credentials)),
            Arc::new(public),
            sessions.clone(),
        )
        .without_boce_key_check()
        .with_updater(updater);
        state.domain_probe = state.domain_probe.with_fake(Arc::new(|_, _, _| Ok(())));
        App {
            update_exe,
            update_dir,
            update_source,
            router: create_admin_router(state),
            cookie: String::new(),
            cf,
            certs,
            core,
            sessions,
        }
    }

    async fn send(
        &self,
        method: Method,
        uri: &str,
        body: Option<(&str, String)>,
        authed: bool,
    ) -> Reply {
        let mut builder = Request::builder().method(method).uri(uri);
        if authed {
            builder = builder.header(header::COOKIE, &self.cookie);
        }
        let request = match body {
            Some((content_type, text)) => builder
                .header(header::CONTENT_TYPE, content_type)
                .body(Body::from(text)),
            None => builder.body(Body::empty()),
        }
        .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            text: String::from_utf8_lossy(&bytes).to_string(),
        }
    }

    async fn get(&self, uri: &str) -> Reply {
        self.send(Method::GET, uri, None, true).await
    }

    async fn call(&self, method: Method, uri: &str, body: Value) -> Reply {
        self.send(
            method,
            uri,
            Some(("application/json", body.to_string())),
            true,
        )
        .await
    }

    async fn post(&self, uri: &str, body: Value) -> Reply {
        self.call(Method::POST, uri, body).await
    }

    async fn put(&self, uri: &str, body: Value) -> Reply {
        self.call(Method::PUT, uri, body).await
    }

    async fn delete(&self, uri: &str, body: Value) -> Reply {
        self.call(Method::DELETE, uri, body).await
    }

    async fn add_domain(&self, root: &str, pool: &str, prefix: Option<&str>) -> Reply {
        self.post(
            "/admin/api/domains",
            json!({ "root_domain": root, "pool": pool, "prefix": prefix, "note": null }),
        )
        .await
    }

    async fn new_url(&self, name: &str, entry: &str) -> Reply {
        self.post(
            "/admin/api/urls",
            json!({
                "name": name,
                "link": "https://target.example/page",
                "entry_domain": entry,
            }),
        )
        .await
    }
}

fn assert_chinese_error(reply: &Reply, status: StatusCode, needle: &str) {
    assert_eq!(reply.status, status, "{}", reply.text);
    let error = reply.json()["error"].as_str().unwrap().to_string();
    assert!(error.contains(needle), "「{}」里没有「{}」", error, needle);
}

// ---------------------------------------------------------------------------
// Entry, login, pages
// ---------------------------------------------------------------------------

const PAGES: [(&str, &str); 9] = [
    ("/admin/dashboard", "概览"),
    ("/admin/domains", "域名池"),
    ("/admin/urls", "短链"),
    ("/admin/urls/new", "新建短链"),
    ("/admin/categories", "分类"),
    ("/admin/stats", "浏览统计"),
    ("/admin/switches", "全局开关"),
    ("/admin/monitor", "拨测监测"),
    ("/admin/cloudflare", "Cloudflare"),
];

#[tokio::test]
async fn admin_root_goes_to_login_or_overview() {
    let app = App::logged_out("root");
    for uri in ["/admin", "/admin/"] {
        let reply = app.send(Method::GET, uri, None, false).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.headers[header::LOCATION], "/admin/login");
    }

    let app = App::new("root-in").await;
    let reply = app.get("/admin").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.headers[header::LOCATION], "/admin/dashboard");
    // the login page of a logged-in admin goes straight to the overview
    let reply = app.get("/admin/login").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.headers[header::LOCATION], "/admin/dashboard");
}

#[tokio::test]
async fn pages_send_visitors_who_are_not_logged_in_to_the_login_page() {
    let app = App::logged_out("redirect");
    let mut uris: Vec<&str> = PAGES.iter().map(|(u, _)| *u).collect();
    uris.extend(["/admin/urls/1/edit", "/admin/categories/1"]);
    for uri in uris {
        let reply = app.send(Method::GET, uri, None, false).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", uri);
        assert_eq!(reply.headers[header::LOCATION], "/admin/login", "{}", uri);
    }
}

#[tokio::test]
async fn login_page_and_wrong_password_are_chinese() {
    let app = App::logged_out("login");
    let page = app.send(Method::GET, "/admin/login", None, false).await;
    assert_eq!(page.status, StatusCode::OK);
    for word in ["用户名", "密码", "登录", "跳跳猫", "TiaoTiaoMao"] {
        assert!(page.text.contains(word), "登录页缺少「{}」", word);
    }

    let reply = app
        .send(
            Method::POST,
            "/admin/login",
            Some((
                "application/x-www-form-urlencoded",
                "username=admin&password=nope".to_string(),
            )),
            false,
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert!(reply.text.contains("用户名或密码错误"));
    assert!(reply.headers.get(header::SET_COOKIE).is_none() || !reply.text.contains("概览"));
}

#[tokio::test]
async fn logout_ends_the_session() {
    let app = App::new("logout").await;
    let reply = app.send(Method::POST, "/admin/logout", None, true).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.headers[header::LOCATION], "/admin/login");
    let reply = app.get("/admin/dashboard").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
}

/// 重启（内置更新也会重启）之后，同一张 cookie 仍然能进后台
#[tokio::test]
async fn login_survives_a_restart() {
    let app = App::new("restart-session").await;
    assert_eq!(app.sessions.count().unwrap(), 1, "登录要在库里留下一条会话");

    let request = Request::builder()
        .method(Method::GET)
        .uri("/admin/dashboard")
        .header(header::COOKIE, &app.cookie)
        .body(Body::empty())
        .unwrap();
    let response = app.restarted().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

/// 退出登录要真的删掉库里那一行，不只是清 cookie
#[tokio::test]
async fn logout_deletes_the_stored_session() {
    let app = App::new("logout-row").await;
    assert_eq!(app.sessions.count().unwrap(), 1);

    let reply = app.send(Method::POST, "/admin/logout", None, true).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(app.sessions.count().unwrap(), 0);
}

/// 同一账号在多处登录各自一条会话，退出其中一处不影响另一处
#[tokio::test]
async fn two_logins_are_independent() {
    let mut app = App::logged_out("two-logins");
    let first = app.fresh_login().await;
    let second = app.fresh_login().await;
    assert_ne!(first, second, "每次登录都是一张新的会话");
    assert_eq!(app.sessions.count().unwrap(), 2);

    // 第一处退出登录
    let request = Request::builder()
        .method(Method::POST)
        .uri("/admin/logout")
        .header(header::COOKIE, &first)
        .body(Body::empty())
        .unwrap();
    let response = app.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(app.sessions.count().unwrap(), 1, "只删掉退出的那一张");

    // 第二处不受影响
    let request = Request::builder()
        .method(Method::GET)
        .uri("/admin/dashboard")
        .header(header::COOKIE, &second)
        .body(Body::empty())
        .unwrap();
    let response = app.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn every_page_renders_in_chinese_without_external_resources() {
    let app = App::new("pages").await;
    // some data so the tables render rows as well as empty states
    app.add_domain("entry.com", "entry", Some("go")).await;
    app.add_domain("mid.com", "transit", None).await;
    app.add_domain("out.com", "exit", None).await;
    let created = app.new_url("演示", "go.entry.com").await.json();
    let url_id = created["id"].as_i64().unwrap();
    let cat = app
        .post("/admin/api/categories", json!({ "name": "测试分类" }))
        .await
        .json();
    let cat_id = cat["id"].as_i64().unwrap();

    let mut pages: Vec<(String, String)> = PAGES
        .iter()
        .map(|(u, t)| (u.to_string(), t.to_string()))
        .collect();
    pages.push((format!("/admin/urls/{}/edit", url_id), "保存修改".into()));
    pages.push((format!("/admin/categories/{}", cat_id), "测试分类".into()));
    pages.push((format!("/admin/urls?category={}", cat_id), "短链".into()));

    // words that would show a page that was left in English
    let english = [
        "Dashboard",
        "Login",
        "Logout",
        "Username",
        "Password",
        "Delete",
        "Submit",
        "Save",
        "Domain Pools",
        "Categories",
        "Switches",
        "Admin",
        "Cancel",
    ];
    for (uri, expect) in pages {
        let reply = app.get(&uri).await;
        assert_eq!(reply.status, StatusCode::OK, "{}: {}", uri, reply.text);
        assert!(reply.text.contains("lang=\"zh-CN\""), "{}", uri);
        assert!(reply.text.contains(&expect), "{} 缺少「{}」", uri, expect);
        for menu in [
            "概览",
            "域名池",
            "短链",
            "分类",
            "全局开关",
            "拨测监测",
            "Cloudflare",
            "退出登录",
        ] {
            assert!(reply.text.contains(menu), "{} 缺少菜单「{}」", uri, menu);
        }
        for word in english {
            assert!(!reply.text.contains(word), "{} 里还有英文「{}」", uri, word);
        }
        // scripts and styles come from this server, never from a CDN
        assert!(!reply.text.contains("src=\"http"), "{}", uri);
        assert!(!reply.text.contains("href=\"http://"), "{}", uri);
        assert!(!reply.text.contains("cdn"), "{}", uri);
    }

    let css = app
        .send(Method::GET, "/admin/static/admin.css", None, false)
        .await;
    assert_eq!(css.status, StatusCode::OK);
    assert!(css.headers[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/css"));
    let js = app
        .send(Method::GET, "/admin/static/admin.js", None, false)
        .await;
    assert_eq!(js.status, StatusCode::OK);
    assert!(js.headers[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .contains("javascript"));
    assert!(!js.text.contains("cdn."));
    assert!(!css.text.contains("@import"));
}

#[tokio::test]
async fn missing_url_or_category_pages_are_404_in_chinese() {
    let app = App::new("404").await;
    for uri in ["/admin/urls/999/edit", "/admin/categories/999"] {
        let reply = app.get(uri).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", uri);
        assert!(reply.text.contains("不存在"), "{}", uri);
    }
}

#[tokio::test]
async fn page_text_from_the_database_is_escaped() {
    let app = App::new("escape").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    app.post(
        "/admin/api/urls",
        json!({ "name": "<script>alert(1)</script>", "link": "https://x.example/?a=1&b=2",
                "entry_domain": "go.entry.com" }),
    )
    .await;
    for uri in ["/admin/urls", "/admin/urls/1/edit"] {
        let reply = app.get(uri).await;
        assert!(!reply.text.contains("<script>alert(1)"), "{}", uri);
        assert!(reply.text.contains("&lt;script&gt;alert(1)"), "{}", uri);
    }
}

// ---------------------------------------------------------------------------
// API requires a login
// ---------------------------------------------------------------------------

#[tokio::test]
async fn api_refuses_everything_without_a_login() {
    let app = App::logged_out("noauth");
    let calls = [
        (Method::GET, "/admin/api/domains"),
        (Method::POST, "/admin/api/domains"),
        (Method::POST, "/admin/api/domains/batch"),
        (Method::DELETE, "/admin/api/domains"),
        (Method::GET, "/admin/api/urls"),
        (Method::POST, "/admin/api/urls"),
        (Method::PUT, "/admin/api/urls/1"),
        (Method::DELETE, "/admin/api/urls/1"),
        (Method::GET, "/admin/api/categories"),
        (Method::POST, "/admin/api/categories"),
        (Method::PUT, "/admin/api/categories/1"),
        (Method::DELETE, "/admin/api/categories/1"),
        (Method::GET, "/admin/api/switches"),
        (Method::PUT, "/admin/api/switches"),
        (Method::GET, "/admin/api/plugins/monitor"),
        (Method::POST, "/admin/api/plugins/monitor/run"),
        (Method::GET, "/admin/api/plugins/cloudflare"),
        (Method::POST, "/admin/api/plugins/cloudflare/add"),
    ];
    for (method, uri) in calls {
        // a body that is not valid JSON must not matter: the login is checked first
        let reply = app
            .send(
                method.clone(),
                uri,
                Some(("application/json", "{".to_string())),
                false,
            )
            .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{} {}", method, uri);
        assert_eq!(reply.json()["error"], "请先登录", "{} {}", method, uri);
    }
}

#[tokio::test]
async fn malformed_json_gets_a_chinese_error() {
    let app = App::new("badjson").await;
    let reply = app
        .send(
            Method::POST,
            "/admin/api/categories",
            Some(("application/json", "{not json".to_string())),
            true,
        )
        .await;
    assert_chinese_error(&reply, StatusCode::BAD_REQUEST, "格式不正确");
}

// ---------------------------------------------------------------------------
// Domain pools
// ---------------------------------------------------------------------------

#[tokio::test]
async fn domains_can_be_added_listed_noted_and_deleted() {
    let app = App::new("domains").await;

    let reply = app.add_domain("Entry.COM", "entry", Some("Go")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json()["root_domain"], "entry.com");
    assert_eq!(
        app.add_domain("mid.com", "transit", Some("ignored"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        app.add_domain("out.com", "exit", None).await.status,
        StatusCode::OK
    );

    // all pools, then one pool
    let all = app.get("/admin/api/domains").await.json();
    assert_eq!(all.as_array().unwrap().len(), 3);
    let entry = app.get("/admin/api/domains?pool=entry").await.json();
    assert_eq!(entry.as_array().unwrap().len(), 1);
    assert_eq!(entry[0]["prefix"], "go");
    assert_eq!(entry[0]["pooled"], false, "新添加的域名先是未入池");
    let transit = app.get("/admin/api/domains?pool=transit").await.json();
    assert_eq!(transit[0]["prefix"], Value::Null, "中转池没有固定前缀");
    assert_chinese_error(
        &app.get("/admin/api/domains?pool=bogus").await,
        StatusCode::BAD_REQUEST,
        "域名池",
    );

    // the note can change, nothing else
    let reply = app
        .put("/admin/api/domains/entry.com", json!({ "note": "主入口" }))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let entry = app.get("/admin/api/domains?pool=entry").await.json();
    assert_eq!(entry[0]["note"], "主入口");
    assert_eq!(entry[0]["prefix"], "go");
    assert_chinese_error(
        &app.put("/admin/api/domains/none.com", json!({ "note": "x" }))
            .await,
        StatusCode::NOT_FOUND,
        "不存在",
    );

    // delete: one removed, one that is not there
    let reply = app
        .delete(
            "/admin/api/domains",
            json!({ "domains": ["out.com", "ghost.com"] }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["deleted_count"], 1);
    assert_eq!(body["success"], false);
    assert_eq!(body["results"][0]["removed"], true);
    assert_eq!(body["results"][1]["removed"], false);
    assert!(body["results"][1]["error"]
        .as_str()
        .unwrap()
        .contains("不存在"));
    assert_eq!(
        app.get("/admin/api/domains")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        2
    );

    assert_chinese_error(
        &app.delete("/admin/api/domains", json!({ "domains": [] }))
            .await,
        StatusCode::BAD_REQUEST,
        "请先选择",
    );
}

#[tokio::test]
async fn domain_input_is_checked_with_chinese_messages() {
    let app = App::new("domain-checks").await;
    assert_chinese_error(
        &app.add_domain("example.com", "entry", None).await,
        StatusCode::BAD_REQUEST,
        "前缀",
    );
    assert_chinese_error(
        &app.add_domain("not a domain", "transit", None).await,
        StatusCode::BAD_REQUEST,
        "根域名",
    );
    assert_chinese_error(
        &app.add_domain("例子.com", "transit", None).await,
        StatusCode::BAD_REQUEST,
        "punycode",
    );
    assert_chinese_error(
        &app.add_domain("example.com", "elsewhere", None).await,
        StatusCode::BAD_REQUEST,
        "域名池",
    );

    app.add_domain("dup.com", "transit", None).await;
    assert_chinese_error(
        &app.add_domain("dup.com", "transit", None).await,
        StatusCode::CONFLICT,
        "已经在",
    );
    assert_chinese_error(
        &app.add_domain("dup.com", "exit", None).await,
        StatusCode::CONFLICT,
        "另一个域名池",
    );
}

#[tokio::test]
async fn batch_add_judges_each_line_on_its_own() {
    let app = App::new("batch").await;
    let reply = app
        .post(
            "/admin/api/domains/batch",
            json!({ "domains": [
                { "root_domain": "a.com", "pool": "entry", "prefix": "go", "note": "第一个" },
                { "root_domain": "bad domain", "pool": "entry", "prefix": "go" },
                { "root_domain": "b.com", "pool": "entry" },
                { "root_domain": "c.com", "pool": "entry", "prefix": "x" },
                { "root_domain": "c.com", "pool": "entry", "prefix": "y" },
            ]}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let body = reply.json();
    assert_eq!(body["added"], 2);
    assert_eq!(body["failed"], 3);
    let results = body["results"].as_array().unwrap();
    assert_eq!(results[0]["success"], true);
    assert!(results[1]["error"].as_str().unwrap().contains("根域名"));
    assert!(results[2]["error"].as_str().unwrap().contains("前缀"));
    assert_eq!(results[3]["success"], true);
    assert!(results[4]["error"].as_str().unwrap().contains("已经在"));
    assert_eq!(
        app.get("/admin/api/domains")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        2
    );

    assert_chinese_error(
        &app.post("/admin/api/domains/batch", json!({ "domains": [] }))
            .await,
        StatusCode::BAD_REQUEST,
        "没有可添加",
    );
}

#[tokio::test]
async fn domains_page_lists_each_pool_with_its_state() {
    let app = App::new("domains-page").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    app.add_domain("fine.com", "transit", None).await;
    let page = app.get("/admin/domains").await.text;
    for word in [
        "入口池",
        "中转池",
        "出口池",
        "entry.com",
        "go.entry.com",
        "fine.com",
        "待验证",
        "未检测",
        "批量粘贴添加",
        "删除选中",
    ] {
        assert!(page.contains(word), "域名池页缺少「{}」", word);
    }
}

// ---------------------------------------------------------------------------
// Short links
// ---------------------------------------------------------------------------

#[tokio::test]
async fn urls_can_be_created_read_updated_and_deleted() {
    let app = App::new("urls").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    app.add_domain("other.com", "entry", Some("jump")).await;
    let cat_a = app
        .post("/admin/api/categories", json!({ "name": "甲" }))
        .await
        .json()["id"]
        .as_i64()
        .unwrap();
    let cat_b = app
        .post("/admin/api/categories", json!({ "name": "乙" }))
        .await
        .json()["id"]
        .as_i64()
        .unwrap();

    // create with every field
    let reply = app
        .post(
            "/admin/api/urls",
            json!({
                "name": "活动页", "link": "https://target.example/a", "note": "春季",
                "entry_domain": "go.entry.com",
                "transit_layers": 3, "exit_mode": "nested",
                "transit_page_override": "on", "exit_page_override": "off",
                "categories": [cat_a, cat_b],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let created = reply.json();
    let id = created["id"].as_i64().unwrap();
    // the system issues the code; the answer carries it and the full address
    let code = created["short_code"].as_str().unwrap().to_string();
    assert!(!code.is_empty());
    assert_eq!(
        created["short_url"],
        format!("https://go.entry.com/{}", code)
    );

    let url = app.get(&format!("/admin/api/urls/{}", id)).await.json();
    assert_eq!(url["name"], "活动页");
    assert_eq!(url["note"], "春季");
    assert_eq!(url["transit_layers"], 3);
    assert_eq!(url["exit_mode"], "nested");
    assert_eq!(url["transit_page_override"], "on");
    assert_eq!(url["exit_page_override"], "off");
    assert_eq!(url["short_code"], code);
    assert_eq!(url["short_url"], format!("https://go.entry.com/{}", code));
    assert_eq!(url["categories"].as_array().unwrap().len(), 2);

    // defaults: 2 layers, direct, follow the globals, a generated short code, no category
    let plain = app.new_url("默认", "go.entry.com").await;
    assert_eq!(plain.status, StatusCode::OK, "{}", plain.text);
    let plain_id = plain.json()["id"].as_i64().unwrap();
    let plain = app
        .get(&format!("/admin/api/urls/{}", plain_id))
        .await
        .json();
    assert_eq!(plain["transit_layers"], 2);
    assert_eq!(plain["exit_mode"], "direct");
    assert_eq!(plain["transit_page_override"], "follow");
    assert_eq!(plain["exit_page_override"], "follow");
    assert!(!plain["short_code"].as_str().unwrap().is_empty());
    assert_ne!(plain["short_code"], code);
    assert_eq!(plain["categories"].as_array().unwrap().len(), 0);
    assert_eq!(
        app.get("/admin/api/urls")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // update: new entry (a second code is issued there), one category, zero layers
    let reply = app
        .put(
            &format!("/admin/api/urls/{}", id),
            json!({
                "name": "活动页二", "link": "https://target.example/b", "note": null,
                "entry_domain": "jump.other.com",
                "transit_layers": 0, "exit_mode": "direct",
                "transit_page_override": "off", "exit_page_override": "on",
                "categories": [cat_b],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let moved = reply.json();
    let new_code = moved["short_code"].as_str().unwrap().to_string();
    assert_eq!(
        moved["short_url"],
        format!("https://jump.other.com/{}", new_code)
    );
    let url = app.get(&format!("/admin/api/urls/{}", id)).await.json();
    assert_eq!(url["name"], "活动页二");
    assert_eq!(url["transit_layers"], 0);
    assert_eq!(url["exit_mode"], "direct");
    assert_eq!(url["entry_domain"], "jump.other.com");
    assert_eq!(
        url["short_url"],
        format!("https://jump.other.com/{}", new_code)
    );
    // the address issued under the first entry is still valid and still shown
    assert_eq!(
        url["earlier_short_urls"][0],
        format!("https://go.entry.com/{}", code)
    );
    assert_eq!(url["categories"].as_array().unwrap().len(), 1);
    assert_eq!(url["categories"][0]["name"], "乙");

    // moving back keeps the code that entry already issued
    let reply = app
        .put(
            &format!("/admin/api/urls/{}", id),
            json!({ "name": "活动页二", "link": "https://target.example/b",
                    "entry_domain": "go.entry.com" }),
        )
        .await;
    assert_eq!(reply.json()["short_code"], code);

    // delete
    assert_eq!(
        app.delete(&format!("/admin/api/urls/{}", id), json!({}))
            .await
            .status,
        StatusCode::OK
    );
    assert_chinese_error(
        &app.get(&format!("/admin/api/urls/{}", id)).await,
        StatusCode::NOT_FOUND,
        "不存在",
    );
    assert_chinese_error(
        &app.delete(&format!("/admin/api/urls/{}", id), json!({}))
            .await,
        StatusCode::NOT_FOUND,
        "不存在",
    );
    assert_eq!(
        app.get("/admin/api/urls")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn url_input_is_checked_with_chinese_messages() {
    let app = App::new("url-checks").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let base = |patch: Value| {
        let mut body =
            json!({ "name": "n", "link": "https://t.example", "entry_domain": "go.entry.com" });
        for (k, v) in patch.as_object().unwrap() {
            body[k] = v.clone();
        }
        body
    };
    for (patch, needle) in [
        (json!({ "name": "  " }), "名称"),
        (json!({ "link": "ftp://x" }), "http"),
        (json!({ "link": "" }), "目标链接"),
        (json!({ "entry_domain": "" }), "入口域名"),
        (json!({ "entry_domain": "nope.entry.com" }), "不在入口池"),
        (json!({ "transit_layers": -1 }), "不能小于 0"),
        (json!({ "exit_mode": "teleport" }), "出口方式"),
        (json!({ "transit_page_override": "maybe" }), "中转页面"),
        (json!({ "categories": [999] }), "分类"),
    ] {
        let reply = app.post("/admin/api/urls", base(patch.clone())).await;
        assert_chinese_error(
            &reply,
            if patch.get("categories").is_some() {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            },
            needle,
        );
    }
    assert_eq!(
        app.get("/admin/api/urls")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        0,
        "校验失败不留下半条记录"
    );

    // two links on one entry get two different codes; a code in the request is not used
    app.add_domain("other.com", "entry", Some("jump")).await;
    let first = app.new_url("一", "go.entry.com").await;
    assert_eq!(first.status, StatusCode::OK);
    let second = app
        .post(
            "/admin/api/urls",
            json!({ "name": "二", "link": "https://t.example", "entry_domain": "go.entry.com",
                    "short_code": "mine" }),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK);
    assert_ne!(first.json()["short_code"], second.json()["short_code"]);
    assert_ne!(second.json()["short_code"], "mine");
    assert_eq!(
        app.get("/admin/api/urls")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn url_pages_show_the_final_address_and_prefill_the_edit_form() {
    let app = App::new("url-pages").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let id = app
        .post(
            "/admin/api/urls",
            json!({ "name": "编辑我", "link": "https://target.example/a", "entry_domain": "go.entry.com",
                    "transit_layers": 5, "exit_mode": "nested", "note": "备注内容" }),
        )
        .await
        .json()["id"]
        .as_i64()
        .unwrap();

    let code = app.get(&format!("/admin/api/urls/{}", id)).await.json()["short_code"]
        .as_str()
        .unwrap()
        .to_string();
    let list = app.get("/admin/urls").await.text;
    assert!(list.contains(&format!("https://go.entry.com/{}", code)));
    assert!(
        list.contains("data-action=\"copy\""),
        "最终访问地址旁要有复制按钮"
    );
    assert!(list.contains("在出口域名上嵌套打开"));
    // 备注放在名称下面一行，长内容由 title 给出全文
    assert!(list.contains("class=\"url-note\" title=\"备注内容\""));
    // 「链路」用图标和 Tabler tooltip 表达，不再占三列文字
    assert!(list.contains("<use href=\"#icon-stack-2\"/>"));
    assert!(list.contains("<use href=\"#icon-app-window\"/>"));
    assert!(list.contains("出口方式：在出口域名上嵌套打开"));
    assert!(list.contains("中转页：跟随全局"));
    assert!(list.contains("出口页：跟随全局"));
    assert!(list.contains("data-bs-toggle=\"tooltip\""));
    assert!(!list.contains("<th>中转层数</th>"));
    assert!(!list.contains("<th>出口方式</th>"));
    assert!(!list.contains("<th>中转页 / 出口页</th>"));

    let form = app.get(&format!("/admin/urls/{}/edit", id)).await.text;
    for word in [
        "编辑我",
        "备注内容",
        "value=\"5\"",
        "go.entry.com",
        "保存修改",
        "最终访问地址",
        "入口域名",
        "中转层数",
        "出口方式",
        "中转页面",
        "出口页面",
        "分类",
    ] {
        assert!(form.contains(word), "编辑页缺少「{}」", word);
    }
    assert!(form.contains(&format!("https://go.entry.com/{}", code)));
    assert!(form.contains("data-action=\"copy\""));
    assert!(
        !form.contains("name=\"short_code\""),
        "短码由系统发，表单里不能填"
    );
    assert!(form.contains("<option value=\"nested\" selected>"));

    let new_page = app.get("/admin/urls/new").await.text;
    assert!(new_page.contains("创建短链"));
    assert!(new_page.contains("value=\"2\""), "中转层数默认 2");
}

#[tokio::test]
async fn url_list_folds_extra_categories_and_shows_every_override_state() {
    let app = App::new("url-list-icons").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let mut categories = Vec::new();
    for name in ["甲", "乙", "丙"] {
        categories.push(
            app.post("/admin/api/categories", json!({ "name": name }))
                .await
                .json()["id"]
                .as_i64()
                .unwrap(),
        );
    }
    app.post(
        "/admin/api/urls",
        json!({
            "name": "一条名字很长很长很长很长很长很长的短链",
            "link": "https://target.example/very/long/path?with=query&and=more",
            "entry_domain": "go.entry.com",
            "note": "这是一条很长很长很长的备注，列表里只占一行并省略",
            "transit_layers": 0,
            "exit_mode": "direct",
            "transit_page_override": "off",
            "exit_page_override": "on",
            "categories": categories,
        }),
    )
    .await;

    let list = app.get("/admin/urls").await.text;
    assert!(list.contains("+1"), "第三个分类折成 +1");
    // 分类按名称排序，+N 的 tooltip 里列出全部三个
    let all_title = list
        .split("title=\"全部分类：")
        .nth(1)
        .expect("+N 要有全部类别的 tooltip")
        .split('"')
        .next()
        .unwrap();
    for name in ["甲", "乙", "丙"] {
        assert!(all_title.contains(name), "tooltip 里缺少分类「{}」", name);
    }
    assert!(list.contains("中转页：强制关"));
    assert!(list.contains("出口页：强制开"));
    assert!(list.contains("chain-toggle is-off"));
    assert!(list.contains("chain-toggle is-on"));
    assert!(list.contains("chain-layers is-zero"), "0 层用灰色图标");
    assert!(
        list.contains("不会出现横向滑条") || list.contains("urls-table"),
        "列表用固定布局的表格"
    );
}

/// 窄屏卡片是独立结构，不是把表格拆开：一条短链一张卡片，字段逐行左对齐，
/// 链路图标带短说明和点击可用的 Tabler 提示，筛选栏分成两组。
#[tokio::test]
async fn url_list_renders_a_card_per_link_for_narrow_screens() {
    let app = App::new("url-cards").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    app.post(
        "/admin/api/urls",
        json!({ "name": "有备注的短链", "link": "https://target.example/a", "entry_domain": "go.entry.com",
                "transit_layers": 2, "exit_mode": "nested", "note": "这是一条备注" }),
    )
    .await;
    app.post(
        "/admin/api/urls",
        json!({ "name": "没有备注的短链", "link": "https://target.example/b", "entry_domain": "go.entry.com",
                "transit_layers": 0, "exit_mode": "direct" }),
    )
    .await;

    let list = app.get("/admin/urls").await.text;
    assert!(
        list.contains("<ul class=\"url-cards\""),
        "窄屏卡片列表要有容器"
    );
    assert_eq!(
        list.matches("class=\"url-card\"").count(),
        2,
        "一条短链一张卡片"
    );
    for part in [
        "url-card-id",
        "url-card-name",
        "url-card-addr",
        "url-card-target",
        "url-card-meta",
        "url-card-people",
        "url-card-cats",
        "url-card-target-icon",
        "<use href=\"#icon-link\"/>",
    ] {
        assert!(list.contains(part), "卡片缺少「{}」", part);
    }
    // 有备注的卡片可以点开看全文，没有备注的不占备注行
    assert!(list.contains("data-action=\"expand-note\""));
    assert_eq!(list.matches("class=\"url-card-note\"").count(), 1);
    // 链路图标的短说明
    assert!(list.contains(">2 层<"));
    assert!(list.contains(">0 层<"));
    assert!(list.contains(">嵌套<"));
    assert!(list.contains(">直跳<"));
    assert!(list.contains(">跟随<"));
    assert!(list.contains("data-bs-trigger=\"hover focus click\""));
    // 没有分类的显示灰色「未分类」
    assert!(list.contains(">未分类<"));
    // 筛选栏分成筛选区和操作区，新建按钮和条数同组
    assert!(list.contains("urls-toolbar-filters"));
    assert!(list.contains("urls-toolbar-actions"));
    assert!(list.contains("urls-filter-select"));
}

#[tokio::test]
async fn short_link_apis_return_the_code_and_the_full_address() {
    let app = App::with_public(
        "short-api",
        PublicConfig {
            scheme: "https".to_string(),
            port: Some(443),
        },
    )
    .await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let created = app.new_url("链接", "go.entry.com").await.json();
    let id = created["id"].as_i64().unwrap();
    let code = created["short_code"].as_str().unwrap();
    let address = format!("https://go.entry.com/{}", code);
    assert_eq!(created["short_url"], address);

    // list and detail say the same
    let detail = app.get(&format!("/admin/api/urls/{}", id)).await.json();
    assert_eq!(detail["short_code"], code);
    assert_eq!(detail["short_url"], address);
    let list = app.get("/admin/api/urls").await.json();
    assert_eq!(list[0]["short_code"], code);
    assert_eq!(list[0]["short_url"], address);

    // 桌面表格和移动卡片的文本、点击链接与复制值都来自同一个短链地址。
    let page = app.get("/admin/urls").await;
    assert_eq!(page.status, StatusCode::OK);
    for markup in [
        format!("href=\"{address}\""),
        format!("<code>{address}</code>"),
        format!("data-action=\"copy\" data-text=\"{address}\""),
    ] {
        assert_eq!(page.text.matches(&markup).count(), 2, "{markup}");
    }
    assert!(!page.text.contains("https://go.entry.com:443"));
    assert_eq!(
        app.core
            .lock()
            .unwrap()
            .storage()
            .list_short_codes(id)
            .unwrap(),
        vec![("go.entry.com".to_string(), code.to_string())]
    );

    // the entry is not pooled yet: the address is shown, with the reason it does not open
    assert_eq!(detail["entry_pooled"], false);
    assert!(page.text.contains("入口域名未入池"));
    assert!(page.text.contains("Cloudflare"));

    // once the entry is pooled the warning goes
    {
        let mut core = app.core.lock().unwrap();
        core.storage_mut()
            .update_domain_pooled("entry.com", true)
            .unwrap();
    }
    assert_eq!(
        app.get(&format!("/admin/api/urls/{}", id)).await.json()["entry_pooled"],
        true
    );
    assert!(!app.get("/admin/urls").await.text.contains("入口域名未入池"));
}

#[tokio::test]
async fn short_link_address_follows_the_public_scheme_and_port() {
    let app = App::with_public(
        "short-public",
        PublicConfig {
            scheme: "http".to_string(),
            port: Some(3101),
        },
    )
    .await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let created = app.new_url("链接", "go.entry.com").await.json();
    let code = created["short_code"].as_str().unwrap();
    assert_eq!(
        created["short_url"],
        format!("http://go.entry.com:3101/{}", code)
    );
}

#[tokio::test]
async fn the_entry_domain_must_be_in_the_entry_pool() {
    let app = App::new("entry-check").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    app.add_domain("mid.com", "transit", None).await;
    let id = app.new_url("链接", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();

    // not in any pool, a transit domain, the bare root and a wrong prefix are all refused
    for bad in [
        "nope.com",
        "mid.com",
        "x.mid.com",
        "entry.com",
        "www.entry.com",
    ] {
        let reply = app.new_url("坏的", bad).await;
        assert_chinese_error(&reply, StatusCode::BAD_REQUEST, "不在入口池");
        let reply = app
            .put(
                &format!("/admin/api/urls/{}", id),
                json!({ "name": "改", "link": "https://t.example", "entry_domain": bad }),
            )
            .await;
        assert_chinese_error(&reply, StatusCode::BAD_REQUEST, "不在入口池");
    }
    // nothing was created or changed
    assert_eq!(
        app.get("/admin/api/urls")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        app.get(&format!("/admin/api/urls/{}", id)).await.json()["entry_domain"],
        "go.entry.com"
    );
}

#[tokio::test]
async fn domain_page_shows_pooled_state_and_what_unpooled_needs() {
    let app = App::new("pooled-state").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    app.add_domain("mid.com", "transit", None).await;
    {
        let mut core = app.core.lock().unwrap();
        core.storage_mut()
            .update_domain_pooled("mid.com", true)
            .unwrap();
    }
    let page = app.get("/admin/domains").await.text;
    assert!(page.contains("可用"));
    assert!(page.contains("待验证"));
    assert!(page.contains("域名接入"));
}

#[tokio::test]
async fn admin_uses_the_plugin_instances_of_the_shared_core() {
    let app = App::new("shared-core").await;
    app.add_domain("fine.com", "transit", None).await;
    // the mock vendor lives in the core's plugin host; a manual check that reaches it proves
    // the admin did not build a plugin of its own
    let reply = app
        .post(
            "/admin/api/plugins/monitor/run",
            json!({ "domains": ["fine.com"] }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    for _ in 0..100 {
        let status = app.get("/admin/api/plugins/monitor").await.json();
        if status["job"]["running"] == false {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let color = app
        .core
        .lock()
        .unwrap()
        .storage()
        .get_domain("fine.com")
        .unwrap()
        .color;
    assert!(color.is_some());
}

#[tokio::test]
async fn new_url_form_warns_when_the_entry_pool_is_empty() {
    let app = App::new("no-entry").await;
    let page = app.get("/admin/urls/new").await.text;
    assert!(page.contains("入口池里还没有域名"));
}

// ---------------------------------------------------------------------------
// Categories
// ---------------------------------------------------------------------------

#[tokio::test]
async fn categories_can_be_created_renamed_listed_and_deleted() {
    let app = App::new("categories").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let id = app
        .post(
            "/admin/api/categories",
            json!({ "name": "推广", "note": "第一批" }),
        )
        .await
        .json()["id"]
        .as_i64()
        .unwrap();
    assert_chinese_error(
        &app.post("/admin/api/categories", json!({ "name": "推广" }))
            .await,
        StatusCode::CONFLICT,
        "同名",
    );
    assert_chinese_error(
        &app.post("/admin/api/categories", json!({ "name": " " }))
            .await,
        StatusCode::BAD_REQUEST,
        "分类名称",
    );

    let url_id = app
        .post(
            "/admin/api/urls",
            json!({ "name": "链接", "link": "https://t.example", "entry_domain": "go.entry.com",
                    "categories": [id] }),
        )
        .await
        .json()["id"]
        .as_i64()
        .unwrap();
    let uncategorised = app.new_url("没分类", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();

    let list = app.get("/admin/api/categories").await.json();
    assert_eq!(list[0]["name"], "推广");
    assert_eq!(list[0]["url_count"], 1);

    // the URLs of the category, over the API and on the page
    let urls = app
        .get(&format!("/admin/api/categories/{}/urls", id))
        .await
        .json();
    assert_eq!(urls.as_array().unwrap().len(), 1);
    assert_eq!(urls[0]["id"], url_id);
    let page = app.get(&format!("/admin/categories/{}", id)).await.text;
    let code = urls[0]["short_code"].as_str().unwrap();
    assert!(page.contains("链接") && page.contains(&format!("https://go.entry.com/{}", code)));
    assert!(!page.contains("没分类"));

    // a URL can sit in several categories, or none
    let second = app
        .post("/admin/api/categories", json!({ "name": "备用" }))
        .await
        .json()["id"]
        .as_i64()
        .unwrap();
    let reply = app
        .post(
            &format!("/admin/api/urls/{}/categories", uncategorised),
            json!({ "category_id": second }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_chinese_error(
        &app.post(
            &format!("/admin/api/urls/{}/categories", uncategorised),
            json!({ "category_id": 999 }),
        )
        .await,
        StatusCode::NOT_FOUND,
        "分类",
    );
    let reply = app
        .delete(
            &format!("/admin/api/urls/{}/categories/{}", uncategorised, second),
            json!({}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        app.get(&format!("/admin/api/urls/{}/categories", uncategorised))
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // rename
    assert_eq!(
        app.put(
            &format!("/admin/api/categories/{}", id),
            json!({ "name": "新名字", "note": null })
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        app.get("/admin/api/categories").await.json()[1]["name"],
        "新名字"
    );
    assert_chinese_error(
        &app.put(
            &format!("/admin/api/categories/{}", id),
            json!({ "name": "备用" }),
        )
        .await,
        StatusCode::CONFLICT,
        "同名",
    );
    assert_chinese_error(
        &app.put("/admin/api/categories/999", json!({ "name": "x" }))
            .await,
        StatusCode::NOT_FOUND,
        "不存在",
    );

    // deleting a category keeps its URLs
    assert_eq!(
        app.delete(&format!("/admin/api/categories/{}", id), json!({}))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        app.get("/admin/api/categories")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let url = app.get(&format!("/admin/api/urls/{}", url_id)).await.json();
    assert_eq!(url["categories"].as_array().unwrap().len(), 0);
    assert_chinese_error(
        &app.delete(&format!("/admin/api/categories/{}", id), json!({}))
            .await,
        StatusCode::NOT_FOUND,
        "不存在",
    );
}

// ---------------------------------------------------------------------------
// Switches
// ---------------------------------------------------------------------------

#[tokio::test]
async fn switches_change_one_at_a_time_and_the_page_shows_them() {
    let app = App::new("switches").await;
    let now = app.get("/admin/api/switches").await.json();
    assert_eq!(now["dispatch"], false, "默认不调度");
    assert_eq!(now["transit_page"], true);
    assert_eq!(now["exit_page"], true);

    let reply = app
        .put("/admin/api/switches", json!({ "dispatch": true }))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let now = app.get("/admin/api/switches").await.json();
    assert_eq!(now["dispatch"], true);
    assert_eq!(now["transit_page"], true, "只改了调度开关");

    app.put(
        "/admin/api/switches",
        json!({ "transit_page": false, "exit_page": false }),
    )
    .await;
    let page = app.get("/admin/switches").await.text;
    assert!(page.contains("data-switch=\"dispatch\"") && page.contains("aria-checked=\"true\""));
    assert!(page.contains("aria-label=\"中转页面开关\" aria-checked=\"false\""));
    assert!(page.contains("aria-label=\"出口页面开关\" aria-checked=\"false\""));
}

// ---------------------------------------------------------------------------
// Monitor plugin
// ---------------------------------------------------------------------------

async fn wait_for_monitor(app: &App) -> Value {
    for _ in 0..100 {
        let status = app.get("/admin/api/plugins/monitor").await.json();
        if status["job"]["running"] == false && status["job"]["finished_at"] != Value::Null {
            return status["job"].clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("检测没有在时限内结束");
}

#[tokio::test]
async fn monitor_run_reports_colors_and_leaves_the_dispatch_switch_alone() {
    let app = App::new("monitor").await;
    app.add_domain("fine.com", "transit", None).await;
    app.add_domain("sick.com", "exit", None).await;
    app.add_domain("down.com", "transit", None).await;
    app.add_domain("unlisted.com", "exit", None).await;
    let before = app.get("/admin/api/switches").await.json();

    let reply = app.post("/admin/api/plugins/monitor/run", json!({})).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json()["total"], 4);
    let job = wait_for_monitor(&app).await;
    assert_eq!(job["done"], 4);
    // down.com times out and unlisted.com has no vendor result: neither gets a color
    assert_eq!(job["failed"], 2);

    let results = app.get("/admin/api/plugins/monitor/results").await.json();
    let color = |name: &str| {
        results["domains"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["root_domain"] == name)
            .unwrap()["color"]
            .clone()
    };
    assert_eq!(color("fine.com"), "normal");
    assert_eq!(color("sick.com"), "red");
    assert_eq!(color("down.com"), Value::Null, "接口失败不上报颜色");

    let log = results["log"].as_array().unwrap();
    assert_eq!(log.len(), 4);
    let failed: Vec<&Value> = log.iter().filter(|l| l["ok"] == false).collect();
    assert_eq!(failed.len(), 2);
    assert!(failed
        .iter()
        .any(|l| l["message"].as_str().unwrap().contains("超时")));
    assert!(log.iter().all(|l| !l["message"]
        .as_str()
        .unwrap()
        .contains("Monitor check failed")));
    let sick = log.iter().find(|l| l["root_domain"] == "sick.com").unwrap();
    assert!(sick["message"].as_str().unwrap().contains("立即处理"));

    assert_eq!(
        app.get("/admin/api/switches").await.json(),
        before,
        "监测不拨调度开关"
    );

    // the pages show the same results
    let page = app.get("/admin/monitor").await.text;
    for word in [
        "fine.com",
        "sick.com",
        "红色",
        "正常",
        "检测失败",
        "立即检测一次",
        "BOCE_API_KEY",
    ] {
        assert!(page.contains(word), "拨测监测页缺少「{}」", word);
    }
    let domains = app.get("/admin/domains").await.text;
    assert!(domains.contains("红色") && domains.contains("正常"));
    // the home page is the data dashboard now; monitor results live on their own page
    let dashboard = app.get("/admin/dashboard").await.text;
    assert!(dashboard.contains("数据统计") && !dashboard.contains("最近监测结果"));
}

#[tokio::test]
async fn monitor_can_check_one_domain_or_one_pool() {
    let app = App::new("monitor-scope").await;
    app.add_domain("fine.com", "transit", None).await;
    app.add_domain("sick.com", "exit", None).await;

    let reply = app
        .post(
            "/admin/api/plugins/monitor/run",
            json!({ "domains": ["sick.com"] }),
        )
        .await;
    assert_eq!(reply.json()["total"], 1);
    wait_for_monitor(&app).await;
    let results = app.get("/admin/api/plugins/monitor/results").await.json();
    assert_eq!(results["log"].as_array().unwrap().len(), 1);

    let reply = app
        .post(
            "/admin/api/plugins/monitor/run",
            json!({ "pool": "transit" }),
        )
        .await;
    assert_eq!(reply.json()["total"], 1);
    wait_for_monitor(&app).await;

    assert_chinese_error(
        &app.post(
            "/admin/api/plugins/monitor/run",
            json!({ "domains": ["ghost.com"] }),
        )
        .await,
        StatusCode::NOT_FOUND,
        "不存在",
    );
    assert_chinese_error(
        &app.post("/admin/api/plugins/monitor/run", json!({ "pool": "bogus" }))
            .await,
        StatusCode::BAD_REQUEST,
        "域名池",
    );
}

#[tokio::test]
async fn monitor_run_with_nothing_to_check_says_so() {
    let app = App::new("monitor-empty").await;
    assert_chinese_error(
        &app.post("/admin/api/plugins/monitor/run", json!({})).await,
        StatusCode::BAD_REQUEST,
        "没有可检测的域名",
    );
}

// ---------------------------------------------------------------------------
// Cloudflare plugin
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cloudflare_add_pools_a_domain_only_after_dns_and_certificates_succeed() {
    let app = App::new("cf-add").await;
    app.add_domain("ready.com", "transit", None).await;
    app.add_domain("pending.com", "exit", None).await;
    app.cf.add_zone("ready.com", "active");
    app.cf.add_zone("pending.com", "pending");

    let reply = app
        .post(
            "/admin/api/plugins/cloudflare/add",
            json!({ "domains": ["ready.com", "pending.com", "ghost.com"] }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let results = reply.json();
    assert_eq!(results[0]["pooled"], true);
    assert_eq!(results[0]["status"], "success");
    assert!(results[0]["message"]
        .as_str()
        .unwrap()
        .contains("已进入域名池"));

    assert_eq!(results[1]["pooled"], false, "NS 还没切不能入池");
    assert_eq!(results[1]["status"], "ns_not_switched");
    assert_eq!(results[1]["ns_records"].as_array().unwrap().len(), 2);
    assert!(results[1]["message"].as_str().unwrap().contains("NS"));

    assert_eq!(results[2]["pooled"], false);
    assert!(results[2]["message"].as_str().unwrap().contains("不存在"));

    let domains = app.get("/admin/api/domains").await.json();
    let pooled = |name: &str| {
        domains
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["root_domain"] == name)
            .unwrap()["pooled"]
            .clone()
    };
    assert_eq!(pooled("ready.com"), true);
    assert_eq!(pooled("pending.com"), false);

    // status endpoint and page
    let status = app.get("/admin/api/plugins/cloudflare").await.json();
    let rows = status["domains"].as_array().unwrap();
    let ready = rows
        .iter()
        .find(|d| d["root_domain"] == "ready.com")
        .unwrap();
    assert_eq!(ready["status"], "success");
    assert_eq!(ready["status_label"], "已成功");
    assert_eq!(ready["at_record"], true);
    assert_eq!(ready["wildcard_record"], true);
    let waiting = rows
        .iter()
        .find(|d| d["root_domain"] == "pending.com")
        .unwrap();
    assert_eq!(waiting["status_label"], "等待切换 NS");
    assert_eq!(waiting["ns_records"][0], "ada.ns.cloudflare.com");

    let page = app.get("/admin/cloudflare").await.text;
    for word in [
        "环境变量",
        "ada.ns.cloudflare.com",
        "等待切换 NS",
        "已成功",
        "接入选中的域名",
        "边缘证书",
    ] {
        assert!(page.contains(word), "Cloudflare 页缺少「{}」", word);
    }

    // the secrets are never in the status
    assert!(!status.to_string().contains("test-token"));
}

#[tokio::test]
async fn cloudflare_status_lists_the_variables_but_never_their_secrets() {
    let app = App::new("cf-status").await;
    let status = app.get("/admin/api/plugins/cloudflare").await.json();
    let vars = status["config"]["variables"].as_array().unwrap();
    assert_eq!(vars.len(), 3);
    let names: Vec<&str> = vars.iter().map(|v| v["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "CLOUDFLARE_API_TOKEN",
            "CLOUDFLARE_ACCOUNT_ID",
            "TIAOTIAOMAO_SOURCE_IP"
        ]
    );
    // the token and the account ID are never echoed
    assert_eq!(vars[0]["value"], Value::Null);
    assert_eq!(vars[1]["value"], Value::Null);

    assert_chinese_error(
        &app.post(
            "/admin/api/plugins/cloudflare/add",
            json!({ "domains": [] }),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "请先选择",
    );
}

#[tokio::test]
async fn deleting_a_cloudflare_domain_removes_its_records_first() {
    let app = App::new("cf-delete").await;
    app.add_domain("ready.com", "transit", None).await;
    app.cf.add_zone("ready.com", "active");
    app.post(
        "/admin/api/plugins/cloudflare/add",
        json!({ "domains": ["ready.com"] }),
    )
    .await;
    assert_eq!(app.cf.count("delete_dns_record"), 0);

    let reply = app
        .delete("/admin/api/domains", json!({ "domains": ["ready.com"] }))
        .await;
    let body = reply.json();
    assert_eq!(body["deleted_count"], 1, "{}", reply.text);
    assert_eq!(
        app.cf.count("delete_dns_record"),
        2,
        "@ 和 * 两条记录都要删"
    );
    assert_eq!(
        app.get("/admin/api/domains")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[tokio::test]
async fn deleting_can_leave_the_cloudflare_records_alone() {
    let app = App::new("cf-delete-record-only").await;
    app.add_domain("ready.com", "transit", None).await;
    app.cf.add_zone("ready.com", "active");
    app.post(
        "/admin/api/plugins/cloudflare/add",
        json!({ "domains": ["ready.com"] }),
    )
    .await;

    let reply = app
        .delete(
            "/admin/api/domains",
            json!({ "domains": ["ready.com"], "only_record": true }),
        )
        .await;
    assert_eq!(reply.json()["deleted_count"], 1);
    assert_eq!(app.cf.count("delete_dns_record"), 0);
}

#[tokio::test]
async fn a_failed_cloudflare_delete_keeps_the_domain_and_explains_in_chinese() {
    let app = App::new("cf-delete-fail").await;
    app.add_domain("ready.com", "transit", None).await;
    app.cf.add_zone("ready.com", "active");
    app.post(
        "/admin/api/plugins/cloudflare/add",
        json!({ "domains": ["ready.com"] }),
    )
    .await;
    {
        let mut state = app.cf.state();
        let ids: Vec<String> = state.records.iter().map(|(_, r)| r.id.clone()).collect();
        state.fail_delete_ids.extend(ids);
    }

    let reply = app
        .delete("/admin/api/domains", json!({ "domains": ["ready.com"] }))
        .await;
    let body = reply.json();
    assert_eq!(body["deleted_count"], 0);
    assert_eq!(body["success"], false);
    let message = body["results"][0]["error"].as_str().unwrap();
    assert!(message.contains("没有删干净"), "{}", message);
    assert_eq!(
        app.get("/admin/api/domains")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

// ---------------------------------------------------------------------------
// Overview
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Visit statistics
// ---------------------------------------------------------------------------

use crate::stats::DayRanges;
use crate::storage::{VisitKind, VisitRecord};

/// Put visits of today straight into the storage: `human` people (each a different visitor)
/// and `bot` crawlers, all at the entry root domain `entry.com`
fn seed_visits(app: &App, url_id: i64, human: usize, bot: usize) {
    let day = DayRanges::now().today;
    let mut core = app.core.lock().unwrap();
    for i in 0..human {
        let visitor = format!("{:016x}", i + url_id as usize * 1000);
        core.storage_mut()
            .record_visit(&VisitRecord {
                url_id,
                entry_root: "entry.com",
                day: &day,
                kind: VisitKind::Human,
                visitor: Some(&visitor),
                hour: 12,
                at: 1_772_000_000,
                ip: Some("203.0.113.*"),
                user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131.0 Safari/537.36",
            })
            .unwrap();
    }
    for _ in 0..bot {
        core.storage_mut()
            .record_visit(&VisitRecord {
                url_id,
                entry_root: "entry.com",
                day: &day,
                kind: VisitKind::Bot,
                visitor: None,
                hour: 12,
                at: 1_772_000_000,
                ip: Some("203.0.113.*"),
                user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131.0 Safari/537.36",
            })
            .unwrap();
    }
}

/// An entry, three short links (the third never visited) and some visits
async fn app_with_visits(name: &str) -> (App, i64, i64, i64) {
    let app = App::new(name).await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let a = app.new_url("示例站", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();
    let b = app.new_url("代码仓库", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();
    let c = app.new_url("没人看", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();
    seed_visits(&app, a, 3, 2);
    seed_visits(&app, b, 1, 1);
    (app, a, b, c)
}

#[tokio::test]
async fn stats_page_renders_both_tables_and_the_total_row() {
    let (app, _, _, _) = app_with_visits("stats-page").await;
    let reply = app.get("/admin/stats").await;
    assert_eq!(reply.status, StatusCode::OK);
    let page = reply.text;
    for word in [
        "浏览统计",
        "按入口域名",
        "按短链",
        "id=\"stats-entries\"",
        "id=\"stats-urls\"",
        "go.entry.com",
        "示例站",
        "代码仓库",
        "没人看",
        "<tfoot>",
        "合计",
        "今日",
        "昨天",
        "近 7 天",
        "近 30 天",
        "都包含今天",
        "User-Agent 识别",
        "分类筛选",
        "真人",
        "蜘蛛",
    ] {
        assert!(page.contains(word), "统计页缺少「{}」", word);
    }
    // the page is in the menu and highlighted
    assert!(page.contains("href=\"/admin/stats\""));
    assert!(page.contains("aside-link active"));
    assert!(page.contains("data-page=\"stats\""));
    // the script is in admin.js, not in the page
    assert!(!page.contains("<script>"));
}

#[tokio::test]
async fn stats_api_counts_each_entry_and_each_short_link_with_real_numbers() {
    let (app, _, _, _) = app_with_visits("stats-api").await;
    let entries = app.get("/admin/api/stats/entries").await.json();
    let rows = entries["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["entry_domain"], "go.entry.com");
    assert_eq!(rows[0]["today"]["total"], 7);
    assert_eq!(rows[0]["today"]["human"], 4);
    assert_eq!(rows[0]["today"]["bot"], 3);
    assert_eq!(rows[0]["yesterday"]["total"], 0);
    assert_eq!(rows[0]["last_7_days"]["total"], 7);
    assert_eq!(rows[0]["last_30_days"]["total"], 7);
    assert_eq!(entries["total"]["today"]["total"], 7);
    assert_eq!(entries["total"]["today"]["visitors"], 4);
    assert_eq!(entries["timezone"], "UTC+8");

    let urls = app.get("/admin/api/stats/urls").await.json();
    let rows = urls["rows"].as_array().unwrap();
    // the link nobody opened is a row too, with zeros, and sorts last
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["name"], "示例站");
    assert_eq!(rows[0]["today"]["human"], 3);
    assert_eq!(rows[0]["today"]["bot"], 2);
    assert_eq!(rows[0]["today"]["total"], 5);
    assert_eq!(rows[0]["today"]["visitors"], 3);
    assert_eq!(rows[0]["last_30_days"]["total"], 5);
    assert_eq!(rows[1]["name"], "代码仓库");
    assert_eq!(rows[1]["today"]["total"], 2);
    assert_eq!(rows[2]["name"], "没人看");
    for period in ["today", "yesterday", "last_7_days", "last_30_days"] {
        assert_eq!(rows[2][period]["total"], 0, "{}", period);
    }
}

#[tokio::test]
async fn stats_by_short_link_can_be_filtered_by_category() {
    let (app, a, _, _) = app_with_visits("stats-category").await;
    let category = app
        .post("/admin/api/categories", json!({ "name": "分类一" }))
        .await
        .json()["id"]
        .as_i64()
        .unwrap();
    let put = app
        .post(
            &format!("/admin/api/urls/{}/categories", a),
            json!({ "category_id": category }),
        )
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text);

    let urls = app
        .get(&format!("/admin/api/stats/urls?category={}", category))
        .await
        .json();
    let rows = urls["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "示例站");

    let page = app
        .get(&format!("/admin/stats?category={}", category))
        .await
        .text;
    assert!(page.contains("示例站"));
    assert!(!page.contains("代码仓库"));
    assert!(page.contains("selected"));
    // the entry table does not depend on the filter
    assert!(page.contains("合计"));
}

#[tokio::test]
async fn stats_api_rows_carry_the_short_code_and_the_target_address() {
    let app = App::new("stats-search-fields").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let created = app.new_url("示例站", "go.entry.com").await.json();
    let code = created["short_code"].as_str().unwrap().to_string();

    let urls = app.get("/admin/api/stats/urls").await.json();
    let rows = urls["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    // the two new fields match what the store issued and saved
    assert_eq!(rows[0]["short_code"], code.as_str());
    assert_eq!(rows[0]["target_url"], "https://target.example/page");
    // the fields that were there before keep their names and meaning
    assert_eq!(rows[0]["id"], created["id"]);
    assert_eq!(rows[0]["name"], "示例站");
    assert_eq!(rows[0]["entry_domain"], "go.entry.com");
    assert_eq!(rows[0]["short_url"], created["short_url"]);
    assert!(rows[0]["categories"].is_array());
    assert_eq!(rows[0]["today"]["total"], 0);
}

#[tokio::test]
async fn stats_page_has_the_search_box_and_each_row_carries_the_four_searchable_fields() {
    let app = App::new("stats-search-page").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let created = app.new_url("示例站", "go.entry.com").await.json();
    let code = created["short_code"].as_str().unwrap().to_string();
    let page = app.get("/admin/stats").await.text;
    let expected = [
        "id=\"stats-search\"".to_string(),
        "搜索名称、短码、入口或目标网址".to_string(),
        "id=\"stats-search-clear\"".to_string(),
        "id=\"stats-count\"".to_string(),
        "id=\"stats-empty\"".to_string(),
        "没有匹配的短链".to_string(),
        "#icon-search".to_string(),
        "#icon-x".to_string(),
        "data-name=\"示例站\"".to_string(),
        format!("data-code=\"{}\"", code),
        "data-entry=\"".to_string(),
        "data-target=\"https://target.example/page\"".to_string(),
    ];
    for word in expected {
        assert!(page.contains(&word), "统计页缺少「{}」", word);
    }
    // the entry table is small and has no search box of its own
    assert_eq!(page.matches("type=\"search\"").count(), 1);
    // nothing to search: no box
    let empty = App::new("stats-search-none").await;
    assert!(!empty
        .get("/admin/stats")
        .await
        .text
        .contains("id=\"stats-search\""));
}

/// The match function in the page script looks at exactly the four fields the rows carry, and
/// the keys it reads are the ones the template writes
#[test]
fn page_script_search_covers_name_code_entry_and_target() {
    use super::templates::ADMIN_JS;
    let template = include_str!("stats_templates.rs");
    assert!(ADMIN_JS.contains("function statsMatch("));
    assert!(ADMIN_JS.contains("var STATS_SEARCH_FIELDS = ['name', 'code', 'entry', 'target'];"));
    for key in ["name", "code", "entry", "target"] {
        assert!(
            template.contains(&format!("data-{}=", key)),
            "模板没有 data-{}",
            key
        );
    }
    // case-insensitive contains, not equality
    assert!(ADMIN_JS.contains("toLowerCase()"));
    assert!(ADMIN_JS.contains("indexOf(q) !== -1"));
    // the search never asks the server
    let search = &ADMIN_JS[ADMIN_JS.find("function initStatsSearch").unwrap()..];
    let search = &search[..search.find("插件管理与插件设置").unwrap()];
    assert!(!search.contains("fetch(") && !search.contains("api("));
    // keys: / focuses, Esc clears, neither takes over another field or composition
    assert!(search.contains("e.key === '/'"));
    assert!(search.contains("e.key === 'Escape'"));
    assert!(search.contains("isComposing"));
    assert!(search.contains("INPUT|TEXTAREA|SELECT"));
    // the count reads 匹配 X 条 / 共 Y 条
    assert!(search.contains("'匹配 ' + shown + ' 条 / '"));
}

#[tokio::test]
async fn stats_page_shows_empty_states_without_entries_or_links() {
    let app = App::new("stats-empty").await;
    let page = app.get("/admin/stats").await.text;
    assert!(page.contains("还没有入口域名"));
    assert!(page.contains("还没有短链"));
    assert!(page.contains("empty-state"));
    assert!(!page.contains("<tfoot>"));

    // an entry and a link without visits: tables with zeros, and a hint that nothing came yet
    app.add_domain("entry.com", "entry", Some("go")).await;
    app.new_url("静悄悄", "go.entry.com").await;
    let page = app.get("/admin/stats").await.text;
    assert!(page.contains("近 30 天还没有有效访问"));
    assert!(page.contains("静悄悄"));
    assert!(page.contains("<tfoot>"));
}

#[tokio::test]
async fn the_home_page_cards_carry_the_visits_it_counts() {
    let (app, _, _, _) = app_with_visits("stats-overview").await;
    let page = app.get("/admin/dashboard").await.text;
    // four cards, the total first
    assert!(page.contains("data-card=\"total\""), "{}", page);
    assert!(page.contains("data-card=\"human\""));
    assert!(page.contains("data-card=\"bot\""));
    assert!(page.contains("data-card=\"visitors\""));
    // 4 people, 3 crawlers: seven visits in all
    assert!(page.contains(">7</div>"), "总访问应是 7");
    assert!(page.contains(">4</div>"), "真人访问应是 4");
    assert!(page.contains(">3</div>"), "蜘蛛访问应是 3");
    // the detail table ends with the same figures
    assert!(page.contains("id=\"dash-total-all\">7<"), "{}", page);
}

#[tokio::test]
async fn short_link_list_has_a_people_today_and_last_7_days_column() {
    let (app, _, _, _) = app_with_visits("stats-urls-column").await;
    let page = app.get("/admin/urls").await.text;
    assert!(page.contains("今日真人 / 近 7 天真人"));
    // 每个数字单独成格，等宽对齐；今日和近 7 天各断言一次
    for (today, week) in [(3, 3), (1, 1), (0, 0)] {
        assert!(
            page.contains(&format!(
                "<span class=\"people-label\">今日</span><span class=\"people-num\">{}</span>",
                today
            )),
            "今日真人应是 {}",
            today
        );
        assert!(
            page.contains(&format!(
                "<span class=\"people-label\">近 7 天</span><span class=\"people-num\">{}</span>",
                week
            )),
            "近 7 天真人应是 {}",
            week
        );
    }
}

#[tokio::test]
async fn stats_api_needs_a_login() {
    let app = App::logged_out("stats-auth");
    for uri in ["/admin/api/stats/entries", "/admin/api/stats/urls"] {
        let reply = app.send(Method::GET, uri, None, false).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", uri);
    }
}

/// Every icon the templates and the page script name has to be in the sprite, or it shows as an
/// empty square
#[tokio::test]
async fn every_icon_used_by_the_admin_is_in_the_sprite() {
    use super::templates::{ADMIN_JS, TABLER_ICONS_SPRITE};

    fn icon_names(text: &str) -> Vec<String> {
        text.split("#icon-")
            .skip(1)
            .map(|rest| {
                rest.chars()
                    .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
                    .collect::<String>()
            })
            .filter(|name| !name.is_empty())
            .collect()
    }

    let (app, _, _, _) = app_with_visits("stats-icons").await;
    let mut names = icon_names(ADMIN_JS);
    names.extend(icon_names(include_str!("templates.rs")));
    names.extend(icon_names(include_str!("stats_templates.rs")));
    for (uri, _) in PAGES {
        names.extend(icon_names(&app.get(uri).await.text));
    }
    names.sort();
    names.dedup();
    assert!(
        names.contains(&"chart-bar".to_string()),
        "菜单图标应该出现在页面里"
    );
    assert!(names.contains(&"eye".to_string()));
    for name in names {
        assert!(
            TABLER_ICONS_SPRITE.contains(&format!("id=\"icon-{}\"", name)),
            "sprite 里没有图标 {}",
            name
        );
    }
}

// ---------------------------------------------------------------------------
// Plugin management: settings saved in the admin, no secret echoed, no restart
// ---------------------------------------------------------------------------

impl App {
    /// A logged-in app whose plugins read their configuration through the admin settings, on top
    /// of the given environment (the mock monitor vendor and the mock Cloudflare client stay)
    async fn with_env(name: &str, env: &[(&str, &str)]) -> App {
        let app = App::new(name).await;
        let map: std::collections::HashMap<String, String> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let settings = crate::plugins::PluginSettings::with_env(move |k| map.get(k).cloned());
        *crate::runtime::lock(&app.core).plugin_host_mut() = PluginHost::with_parts(
            MonitorPlugin::with_vendor(Box::new(MockVendor::new())),
            CloudflarePlugin::with_client_and_settings(Box::new(app.cf.clone()), settings.clone()),
            settings,
        );
        app
    }

    /// Nothing in the environment: both plugins are missing their configuration
    async fn with_settings(name: &str) -> App {
        App::with_env(name, &[]).await
    }
}

fn settings_field<'a>(reply: &'a Value, key: &str) -> &'a Value {
    reply["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == key)
        .unwrap_or_else(|| panic!("没有设置项 {}", key))
}

fn cf_body(_app: &App, token: &str) -> Value {
    json!({ "settings": {
        "CLOUDFLARE_API_TOKEN": token,
        "CLOUDFLARE_ACCOUNT_ID": "acc",
        "TIAOTIAOMAO_SOURCE_IP": "1.2.3.4",
    }})
}

const CF_SETTINGS: &str = "/admin/api/plugins/cloudflare/settings";
const MONITOR_SETTINGS: &str = "/admin/api/plugins/monitor/settings";

#[tokio::test]
async fn plugin_pages_and_api_need_a_login() {
    let app = App::logged_out("plugins-auth");
    let page = app.send(Method::GET, "/admin/plugins", None, false).await;
    assert_eq!(page.status, StatusCode::SEE_OTHER);
    assert_eq!(
        page.headers[header::LOCATION].to_str().unwrap(),
        "/admin/login"
    );

    let calls = [
        (Method::GET, "/admin/api/plugins"),
        (Method::PUT, "/admin/api/plugins/cloudflare/enabled"),
        (Method::GET, CF_SETTINGS),
        (Method::PUT, CF_SETTINGS),
        (
            Method::DELETE,
            "/admin/api/plugins/cloudflare/settings/CLOUDFLARE_API_TOKEN",
        ),
        (Method::POST, "/admin/api/plugins/cloudflare/verify"),
    ];
    for (method, uri) in calls {
        let reply = app
            .send(
                method.clone(),
                uri,
                Some(("application/json", "{".to_string())),
                false,
            )
            .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{} {}", method, uri);
    }
}

#[tokio::test]
async fn plugin_page_shows_both_plugins_as_missing_their_configuration() {
    let app = App::with_settings("plugins-page").await;
    let page = app.get("/admin/plugins").await;
    assert_eq!(page.status, StatusCode::OK);
    for word in [
        "插件管理",
        "域名拨测监测",
        "Cloudflare",
        "已启用，缺配置",
        "API 令牌",
        "拨测接口密钥",
        "data-plugin-toggle",
        "href=\"/admin/cloudflare\"",
        "href=\"/admin/monitor\"",
        "上次运行",
    ] {
        assert!(page.text.contains(word), "插件管理页缺少「{}」", word);
    }
    // the sidebar of every page links to it
    let dashboard = app.get("/admin/dashboard").await.text;
    assert!(dashboard.contains("/admin/plugins") && dashboard.contains("插件管理"));

    let list = app.get("/admin/api/plugins").await.json();
    let plugins = list["plugins"].as_array().unwrap();
    assert_eq!(plugins.len(), 2);
    for p in plugins {
        assert_eq!(p["status"], "missing");
        assert_eq!(p["configured"], false);
        assert_eq!(p["enabled"], true);
    }
    let cf = plugins.iter().find(|p| p["name"] == "cloudflare").unwrap();
    assert_eq!(cf["missing"].as_array().unwrap().len(), 3);
    let monitor = plugins.iter().find(|p| p["name"] == "monitor").unwrap();
    assert_eq!(monitor["missing"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn saved_secrets_are_never_echoed_and_take_effect_without_a_restart() {
    const TOKEN: &str = "cf-secret-token-ABCD1234";
    const BOCE: &str = "boce-secret-key-WXYZ5678";
    let app = App::with_settings("plugins-secrets").await;

    let saved = app.put(CF_SETTINGS, cf_body(&app, TOKEN)).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    assert!(!saved.text.contains(TOKEN), "保存的回复里有令牌明文");
    let body = saved.json();
    assert_eq!(body["saved"].as_array().unwrap().len(), 3);
    let token = settings_field(&body, "CLOUDFLARE_API_TOKEN");
    assert_eq!(token["display"], "已设置（末 4 位 1234）");
    assert_eq!(token["source"], "admin");
    assert_eq!(token["source_label"], "后台设置");
    // no restart: the card is complete and the plugin itself reads the new value
    assert_eq!(body["card"]["status"], "ready");
    assert_eq!(
        crate::runtime::lock(&app.core)
            .plugin_host()
            .settings()
            .lookup("CLOUDFLARE_API_TOKEN")
            .as_deref(),
        Some(TOKEN)
    );

    let saved = app
        .put(
            MONITOR_SETTINGS,
            json!({ "settings": { "BOCE_API_KEY": BOCE } }),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    assert!(!saved.text.contains(BOCE));
    assert_eq!(
        settings_field(&saved.json(), "BOCE_API_KEY")["display"],
        "已设置（末 4 位 5678）"
    );

    // nothing the admin can read contains a secret
    for uri in [
        "/admin/api/plugins",
        CF_SETTINGS,
        MONITOR_SETTINGS,
        "/admin/api/plugins/cloudflare",
        "/admin/api/plugins/monitor",
        "/admin/plugins",
        "/admin/cloudflare",
        "/admin/monitor",
        "/admin/dashboard",
    ] {
        let reply = app.get(uri).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", uri);
        assert!(!reply.text.contains(TOKEN), "{} 里有令牌明文", uri);
        assert!(!reply.text.contains(BOCE), "{} 里有拨测密钥明文", uri);
    }

    let list = app.get("/admin/api/plugins").await.json();
    for p in list["plugins"].as_array().unwrap() {
        assert_eq!(p["status"], "ready", "{}", p["name"]);
    }

    // the pages show the source and the last 4 characters, and the old read-only text is gone
    let cf_page = app.get("/admin/cloudflare").await.text;
    for word in [
        "后台设置",
        "末 4 位 1234",
        "保存设置",
        "测试连接",
        "1.2.3.4",
    ] {
        assert!(cf_page.contains(word), "Cloudflare 页缺少「{}」", word);
    }
    assert!(!cf_page.contains("只从服务的环境变量读取"));
    let monitor_page = app.get("/admin/monitor").await.text;
    assert!(monitor_page.contains("末 4 位 5678") && monitor_page.contains("保存设置"));
    assert!(!monitor_page.contains("只从环境读取"));
}

#[tokio::test]
async fn invalid_settings_are_rejected_and_nothing_is_saved() {
    let app = App::with_settings("plugins-invalid").await;
    let bad = [
        ("TIAOTIAOMAO_SOURCE_IP", "abc", "不是合法的"),
        ("TIAOTIAOMAO_CLOUDFLARE_SYNC_SECS", "abc", "整数"),
        ("TIAOTIAOMAO_CLOUDFLARE_SYNC_SECS", "1.5", "整数"),
        ("TIAOTIAOMAO_CLOUDFLARE_SYNC_SECS", "10", "至少 30"),
    ];
    for (key, value, needle) in bad {
        let reply = app
            .put(
                CF_SETTINGS,
                json!({ "settings": { "CLOUDFLARE_API_TOKEN": "should-not-be-saved-1111", (key): value } }),
            )
            .await;
        assert_chinese_error(&reply, StatusCode::BAD_REQUEST, needle);
        assert!(!reply.text.contains("should-not-be-saved-1111"));
    }
    // not even the valid token next to the bad value was written
    assert!(crate::runtime::lock(&app.core)
        .storage()
        .list_all_plugin_settings()
        .unwrap()
        .is_empty());
    let read = app.get(CF_SETTINGS).await.json();
    let token = settings_field(&read, "CLOUDFLARE_API_TOKEN");
    assert_eq!(token["is_set"], false);
    assert_eq!(token["source"], "unset");

    assert_chinese_error(
        &app.put(CF_SETTINGS, json!({ "settings": { "NOPE": "x" } }))
            .await,
        StatusCode::BAD_REQUEST,
        "不认识",
    );
    assert_chinese_error(
        &app.put(
            "/admin/api/plugins/nope/settings",
            json!({ "settings": {} }),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "没有这个插件",
    );
    assert_chinese_error(
        &app.get("/admin/api/plugins/nope/settings").await,
        StatusCode::BAD_REQUEST,
        "没有这个插件",
    );

    // the edges that are fine: an IPv6 address and the smallest interval
    let ok = app
        .put(
            CF_SETTINGS,
            json!({ "settings": { "TIAOTIAOMAO_SOURCE_IP": "2001:db8::1", "TIAOTIAOMAO_CLOUDFLARE_SYNC_SECS": "30" } }),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text);
}

#[tokio::test]
async fn an_empty_box_changes_nothing_and_clearing_removes_the_admin_setting() {
    let app = App::with_settings("plugins-clear").await;
    app.put(CF_SETTINGS, cf_body(&app, "tok-aaaa1111")).await;

    // an empty secret box (and a null) mean "leave it as it is"
    let same = app
        .put(
            CF_SETTINGS,
            json!({ "settings": { "CLOUDFLARE_API_TOKEN": "", "TIAOTIAOMAO_SOURCE_IP": null } }),
        )
        .await;
    assert_eq!(same.status, StatusCode::OK, "{}", same.text);
    let body = same.json();
    assert!(body["saved"].as_array().unwrap().is_empty());
    assert_eq!(
        settings_field(&body, "CLOUDFLARE_API_TOKEN")["display"],
        "已设置（末 4 位 1111）"
    );
    assert_eq!(
        settings_field(&body, "TIAOTIAOMAO_SOURCE_IP")["display"],
        "1.2.3.4"
    );
    assert_eq!(body["card"]["status"], "ready");

    // clearing is its own call
    let cleared = app
        .delete(
            "/admin/api/plugins/cloudflare/settings/CLOUDFLARE_API_TOKEN",
            json!({}),
        )
        .await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.text);
    let body = cleared.json();
    let token = settings_field(&body, "CLOUDFLARE_API_TOKEN");
    assert_eq!(token["is_set"], false);
    assert_eq!(token["source"], "unset");
    assert_eq!(body["card"]["status"], "missing");
    assert!(body["card"]["missing"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m == "API 令牌"));
    assert_chinese_error(
        &app.delete("/admin/api/plugins/cloudflare/settings/NOPE", json!({}))
            .await,
        StatusCode::BAD_REQUEST,
        "没有这个设置项",
    );
}

#[tokio::test]
async fn environment_value_is_the_fallback_and_clearing_returns_to_it() {
    let app = App::with_env("plugins-env", &[("BOCE_API_KEY", "env-boce-key-0000")]).await;

    let read = app.get(MONITOR_SETTINGS).await.json();
    let key = settings_field(&read, "BOCE_API_KEY");
    assert_eq!(key["source"], "env");
    assert_eq!(key["source_label"], "环境变量");
    assert_eq!(key["display"], "已设置（末 4 位 0000）");
    assert_eq!(key["clearable"], false);
    assert_eq!(read["card"]["status"], "ready");

    // the admin setting wins over the environment
    let saved = app
        .put(
            MONITOR_SETTINGS,
            json!({ "settings": { "BOCE_API_KEY": "admin-boce-key-1111" } }),
        )
        .await;
    assert!(!saved.text.contains("admin-boce-key-1111"));
    assert!(!saved.text.contains("env-boce-key-0000"));
    let body = saved.json();
    let key = settings_field(&body, "BOCE_API_KEY");
    assert_eq!(key["source"], "admin");
    assert_eq!(key["display"], "已设置（末 4 位 1111）");
    assert_eq!(key["clearable"], true);
    assert_eq!(
        crate::runtime::lock(&app.core)
            .plugin_host()
            .settings()
            .lookup("BOCE_API_KEY")
            .as_deref(),
        Some("admin-boce-key-1111")
    );

    // cleared: back to the environment variable
    let cleared = app
        .delete(
            "/admin/api/plugins/monitor/settings/BOCE_API_KEY",
            json!({}),
        )
        .await
        .json();
    let key = settings_field(&cleared, "BOCE_API_KEY");
    assert_eq!(key["source"], "env");
    assert_eq!(key["display"], "已设置（末 4 位 0000）");
    assert_eq!(
        crate::runtime::lock(&app.core)
            .plugin_host()
            .settings()
            .lookup("BOCE_API_KEY")
            .as_deref(),
        Some("env-boce-key-0000")
    );
}

#[tokio::test]
async fn stopping_a_plugin_shows_in_the_card_and_the_next_round_skips() {
    let app = App::with_settings("plugins-stop").await;
    app.put(CF_SETTINGS, cf_body(&app, "tok-stop-2222")).await;

    let off = app
        .put(
            "/admin/api/plugins/cloudflare/enabled",
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.text);
    let card = off.json();
    assert_eq!(card["status"], "disabled");
    assert_eq!(card["status_label"], "已停用");
    assert_eq!(card["enabled"], false);
    assert!(app.get("/admin/plugins").await.text.contains("已停用"));

    // the timer of runtime.rs skips the round and remembers why
    assert!(crate::runtime::cloudflare_round(&app.core).is_none());
    let run = crate::runtime::lock(&app.core)
        .plugin_host()
        .settings()
        .last_run("cloudflare")
        .unwrap();
    assert!(run.skipped && run.summary.contains("停用"));
    assert_eq!(app.cf.count("get_zone"), 0);

    let on = app
        .put(
            "/admin/api/plugins/cloudflare/enabled",
            json!({ "enabled": true }),
        )
        .await
        .json();
    assert_eq!(on["status"], "ready");
    assert!(crate::runtime::cloudflare_round(&app.core).is_some());

    assert_chinese_error(
        &app.put(
            "/admin/api/plugins/nope/enabled",
            json!({ "enabled": false }),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "没有这个插件",
    );
    assert_chinese_error(
        &app.put(
            "/admin/api/plugins/cloudflare/enabled",
            json!({ "enabled": "x" }),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "格式不正确",
    );
}

#[tokio::test]
async fn connection_test_shows_a_chinese_reason_and_never_the_raw_answer() {
    use crate::plugins::cloudflare::VerifyError;
    let app = App::with_settings("plugins-verify").await;
    let url = "/admin/api/plugins/cloudflare/verify";

    // no token yet: nothing is sent
    let none = app.post(url, json!({})).await.json();
    assert_eq!(none["ok"], false);
    assert!(none["message"].as_str().unwrap().contains("还没有设置"));
    assert_eq!(app.cf.count("verify_token"), 0);

    app.put(CF_SETTINGS, cf_body(&app, "verify-token-0042"))
        .await;
    for (error, needle) in [
        (VerifyError::Rejected, "不接受"),
        (VerifyError::Network, "连不上"),
        (VerifyError::Inactive, "过期"),
        (VerifyError::Unexpected, "无法识别"),
    ] {
        app.cf.state().verify_error = Some(error);
        let reply = app.post(url, json!({})).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        let body = reply.json();
        assert_eq!(body["ok"], false);
        let message = body["message"].as_str().unwrap();
        assert!(
            message.contains("连接失败") && message.contains(needle),
            "{}",
            message
        );
        assert!(!reply.text.contains("verify-token-0042"));
    }

    // the call used the token that was saved in the admin
    assert_eq!(
        app.cf.state().tokens.last().map(String::as_str),
        Some("verify-token-0042")
    );

    app.cf.state().verify_error = None;
    let good = app.post(url, json!({})).await.json();
    assert_eq!(good["ok"], true);
    assert!(good["message"].as_str().unwrap().contains("连接成功"));
}

#[tokio::test]
async fn manual_cloudflare_add_reads_the_configuration_saved_in_the_admin() {
    let app = App::with_settings("plugins-manual-add").await;
    app.add_domain("new.com", "transit", None).await;
    app.cf.add_zone("new.com", "active");
    let add = "/admin/api/plugins/cloudflare/add";

    // no configuration: nothing reaches Cloudflare and the domain stays out of the pool
    let before = app
        .post(add, json!({ "domains": ["new.com"] }))
        .await
        .json();
    assert_eq!(before[0]["pooled"], false);
    assert_eq!(before[0]["status"], "config_error");
    assert_eq!(app.cf.count("get_zone"), 0);

    // saved in the admin: the next manual add uses it, no restart
    app.put(CF_SETTINGS, cf_body(&app, "manual-token-7777"))
        .await;
    let after = app.post(add, json!({ "domains": ["new.com"] })).await;
    assert_eq!(after.status, StatusCode::OK, "{}", after.text);
    assert_eq!(after.json()[0]["pooled"], true, "{}", after.text);
    assert_eq!(
        app.cf.state().tokens.last().map(String::as_str),
        Some("manual-token-7777")
    );
    assert!(!after.text.contains("manual-token-7777"));
}

// ---------------------------------------------------------------------------
// No browser-native dialogs
// ---------------------------------------------------------------------------

/// Drop `/* … */` blocks and `// …` comments. A `//` only starts a comment at the start of a line
/// or after whitespace, so the `//` in `https://` inside a string is left alone.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start..].find("*/") {
            Some(end) => rest = &rest[start + end + 2..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out.lines()
        .map(|line| {
            let mut cut = line.len();
            for (i, _) in line.match_indices("//") {
                if i == 0 || line[..i].ends_with(char::is_whitespace) {
                    cut = i;
                    break;
                }
            }
            &line[..cut]
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The calls to `prompt(`, `confirm(` and `alert(`, bare or through `window.`, with comments
/// removed. A name only counts when it is the whole word: `askConfirm(`, `xconfirm(`,
/// `row.confirm(` and the plain words 「confirm」/「alert」 in text without a `(` do not.
fn native_dialog_calls(text: &str) -> Vec<String> {
    let code = without_comments(text);
    let mut found = Vec::new();
    for name in ["prompt", "confirm", "alert"] {
        for (at, _) in code.match_indices(name) {
            let after = code[at + name.len()..].trim_start();
            if !after.starts_with('(') {
                continue;
            }
            let before = &code[..at];
            let before = before.strip_suffix("window.").unwrap_or(before);
            let word_start = before
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$' || c == '.'));
            if word_start {
                let line = code[..at].matches('\n').count() + 1;
                found.push(format!("第 {} 行的 {}(", line, name));
            }
        }
    }
    found
}

#[test]
fn the_native_dialog_matcher_only_flags_real_calls() {
    for hit in [
        "window.confirm('x')",
        "if (confirm('x')) {}",
        "var a = prompt ('x');",
        "alert(1)",
        "window.alert( 1 )",
        "x = 1; /* ok */ alert(2)",
        "https://x.example/a // confirm(\"x\")\nalert(3)",
    ] {
        assert_eq!(native_dialog_calls(hit).len(), 1, "应该识别出：{}", hit);
    }
    for miss in [
        "askConfirm({ title: 'x' })",
        "askInput(o)",
        "// window.confirm('x')",
        "  // alert(1)",
        "/* prompt('x') */",
        "/* a\n confirm(1)\n */ foo()",
        "row.confirm(1)",
        "myalert(1)",
        "把 prompt / confirm 换成页内弹窗",
        "const url = 'https://x.example/a';",
        "<button>confirm</button>",
    ] {
        assert!(
            native_dialog_calls(miss).is_empty(),
            "不应该识别出：{} -> {:?}",
            miss,
            native_dialog_calls(miss)
        );
    }
}

/// Every browser-native dialog is gone: not in the page script, not in any Rust template and not in
/// the HTML the pages really send (inline `onclick` and `<script>` blocks included).
#[tokio::test]
async fn the_admin_has_no_browser_native_dialogs() {
    let sources = [
        ("assets/admin.js", include_str!("assets/admin.js")),
        ("auth.rs", include_str!("auth.rs")),
        ("handlers.rs", include_str!("handlers.rs")),
        ("mod.rs", include_str!("mod.rs")),
        ("pages.rs", include_str!("pages.rs")),
        ("plugin_api.rs", include_str!("plugin_api.rs")),
        ("plugin_templates.rs", include_str!("plugin_templates.rs")),
        ("plugin_view.rs", include_str!("plugin_view.rs")),
        ("plugins.rs", include_str!("plugins.rs")),
        ("routes.rs", include_str!("routes.rs")),
        ("stats.rs", include_str!("stats.rs")),
        ("stats_templates.rs", include_str!("stats_templates.rs")),
        ("templates.rs", include_str!("templates.rs")),
        ("validate.rs", include_str!("validate.rs")),
    ];
    for (file, text) in sources {
        assert_eq!(
            native_dialog_calls(text),
            Vec::<String>::new(),
            "{} 里还有浏览器原生弹窗",
            file
        );
    }

    let app = App::new("no-native-dialogs").await;
    app.post(
        "/admin/api/categories",
        json!({ "name": "示例分类", "note": null }),
    )
    .await;
    let mut pages: Vec<String> = PAGES.iter().map(|(uri, _)| uri.to_string()).collect();
    pages.push("/admin/categories/1".into());
    pages.push("/admin/plugins".into());
    pages.push("/admin/login".into());
    for uri in pages {
        // the login page is only shown to somebody who is not logged in
        let authed = uri != "/admin/login";
        let page = app.send(Method::GET, &uri, None, authed).await.text;
        assert_eq!(
            native_dialog_calls(&page),
            Vec::<String>::new(),
            "{} 页面里还有浏览器原生弹窗",
            uri
        );
        for inline in [" onclick=", " onsubmit=", " onchange=", "javascript:"] {
            assert!(
                !page.contains(inline),
                "{} 页面里有内联事件 {}",
                uri,
                inline
            );
        }
    }
}

/// The shared dialog helpers are the Tabler modal, and the category editor is a real one too.
#[tokio::test]
async fn the_dialogs_are_tabler_modals_and_the_category_editor_opens() {
    use super::templates::ADMIN_JS;

    for needle in [
        "function askInput(",
        "function askConfirm(",
        "window.tabler.Modal",
        "modal modal-blur fade",
        "shown.bs.modal",
        "hidden.bs.modal",
        "data-bs-dismiss=\"modal\"",
    ] {
        assert!(ADMIN_JS.contains(needle), "admin.js 里缺少 {}", needle);
    }
    // the old hand-made modal is gone, so Tabler's own `.modal` is not fought by it
    for stale in [
        "close-dialog",
        "modal-close",
        "modal-card",
        "classList.add('show')",
    ] {
        assert!(
            !ADMIN_JS.contains(stale),
            "admin.js 里还留着旧弹窗 {}",
            stale
        );
    }
    let css = super::templates::ADMIN_CSS;
    for stale in [
        ".modal-card",
        ".modal-head {",
        ".modal-foot {",
        ".modal.show",
        ".modal-close",
    ] {
        assert!(
            !css.contains(stale),
            "admin.css 里还留着旧弹窗样式 {}",
            stale
        );
    }

    let app = App::new("category-modal").await;
    app.post(
        "/admin/api/categories",
        json!({ "name": "示例分类", "note": "备注" }),
    )
    .await;
    let page = app.get("/admin/categories").await.text;
    // the id the script opens is the id the page has
    assert!(ADMIN_JS.contains("$('#category-modal')"));
    assert!(page.contains("id=\"category-modal\""));
    assert!(page.contains("class=\"modal modal-blur fade"));
    assert!(page.contains("data-bs-dismiss=\"modal\""));
    assert!(page.contains("id=\"category-edit-form\""));
    assert!(!page.contains("<dialog"));
}

fn old_cf_row(
    domain: &str,
    status: &str,
    ssl_mode: Option<&str>,
) -> crate::storage::CloudflareMetadata {
    crate::storage::CloudflareMetadata {
        root_domain: domain.to_string(),
        zone_id: format!("zone-{}", domain),
        at_record_id: Some("r1".to_string()),
        wildcard_record_id: Some("r2".to_string()),
        cert_configured: true,
        ns_switched: true,
        cert_path: Some("/old/origin.pem".to_string()),
        cert_key_path: Some("/old/origin.key".to_string()),
        status: status.to_string(),
        failed_step: if status == "cert_failed" {
            Some("origin certificate".to_string())
        } else {
            None
        },
        last_error: None,
        ns_records: vec![],
        ssl_mode: ssl_mode.map(str::to_string),
    }
}

#[tokio::test]
async fn cloudflare_and_plugin_pages_no_longer_mention_a_certificate_directory() {
    let app = App::new("cf-no-certdir").await;
    let page = app.get("/admin/cloudflare").await.text;
    assert!(!page.contains("证书目录") && !page.contains("MULTIHOP_CERT_DIR"));
    assert!(page.contains("灵活模式") && page.contains("80 端口"));
    assert!(page.contains("TIAOTIAOMAO_PORT") && page.contains("没有加密"));
    assert!(page.contains("灵活（flexible）"));
    let plugins_page = app.get("/admin/plugins").await.text;
    assert!(!plugins_page.contains("证书目录") && !plugins_page.contains("MULTIHOP_CERT_DIR"));

    let cards = app.get("/admin/api/plugins").await.json();
    let cf = cards["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "cloudflare")
        .unwrap();
    let missing: Vec<&str> = cf["missing"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap())
        .collect();
    assert_eq!(missing, ["API 令牌", "账号 ID", "源站 IP"]);
    assert!(!cf["status_label"].as_str().unwrap().contains("证书"));

    let settings = app.get(CF_SETTINGS).await.json();
    assert!(settings["fields"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f["key"] != "MULTIHOP_CERT_DIR"));
}

#[tokio::test]
async fn a_saved_certificate_directory_from_the_old_version_is_ignored() {
    let app = App::with_settings("cf-old-certdir").await;
    crate::runtime::lock(&app.core)
        .set_plugin_setting("cloudflare", "MULTIHOP_CERT_DIR", Some("/old/certs"))
        .unwrap();
    let saved = app.put(CF_SETTINGS, cf_body(&app, "tok-old-1234")).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    let body = saved.json();
    assert_eq!(body["card"]["status"], "ready");
    assert!(body["fields"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f["key"] != "MULTIHOP_CERT_DIR"));
    assert!(!saved.text.contains("/old/certs"));
    let page = app.get("/admin/cloudflare").await.text;
    assert!(!page.contains("/old/certs") && !page.contains("证书目录"));
}

#[tokio::test]
async fn old_status_values_still_show_and_only_non_flexible_domains_get_the_button() {
    let app = App::new("cf-old-status").await;
    for name in ["legacy.com", "fresh.com"] {
        app.add_domain(name, "transit", None).await;
    }
    {
        let mut core = crate::runtime::lock(&app.core);
        core.storage_mut()
            .save_cloudflare_metadata(old_cf_row("legacy.com", "cert_failed", None))
            .unwrap();
        core.storage_mut()
            .save_cloudflare_metadata(old_cf_row("fresh.com", "success", Some("flexible")))
            .unwrap();
    }
    let status = app.get("/admin/api/plugins/cloudflare").await.json();
    let rows = status["domains"].as_array().unwrap();
    let legacy = rows
        .iter()
        .find(|r| r["root_domain"] == "legacy.com")
        .unwrap();
    assert_eq!(legacy["status_label"], "SSL 或证书失败");
    assert_eq!(legacy["failed_step"], "旧流程的证书步骤");
    assert_eq!(legacy["needs_flexible"], true);
    let fresh = rows
        .iter()
        .find(|r| r["root_domain"] == "fresh.com")
        .unwrap();
    assert_eq!(fresh["needs_flexible"], false);
    assert_eq!(fresh["ssl_mode"], "flexible");

    let page = app.get("/admin/cloudflare").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.text.contains("SSL 或证书失败"));
    assert_eq!(page.text.matches("cf-ssl-flexible").count(), 1);
    assert!(page.text.contains("改为灵活模式"));
}

#[tokio::test]
async fn the_flexible_button_sets_only_the_ssl_mode_and_updates_the_store() {
    let app = App::new("cf-ssl-ok").await;
    app.add_domain("old.com", "transit", None).await;
    crate::runtime::lock(&app.core)
        .storage_mut()
        .save_cloudflare_metadata(old_cf_row("old.com", "success", None))
        .unwrap();

    let reply = app
        .post(
            "/admin/api/plugins/cloudflare/domains/old.com/ssl-flexible",
            json!({}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let body = reply.json();
    assert_eq!(body["ssl_mode"], "flexible");
    assert!(body["message"].as_str().unwrap().contains("灵活"));
    // nothing but the SSL setting went to Cloudflare
    assert_eq!(
        app.cf.state().calls,
        vec!["set_ssl_mode_flexible zone-old.com".to_string()]
    );
    let meta = crate::runtime::lock(&app.core)
        .storage()
        .get_cloudflare_metadata("old.com")
        .unwrap()
        .unwrap();
    assert_eq!(meta.ssl_mode.as_deref(), Some("flexible"));
    assert_eq!(meta.status, "success");

    let status = app.get("/admin/api/plugins/cloudflare").await.json();
    let row = status["domains"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["root_domain"] == "old.com")
        .unwrap();
    assert_eq!(row["needs_flexible"], false);
}

#[tokio::test]
async fn the_flexible_button_reports_a_chinese_reason_and_keeps_the_stored_state_on_failure() {
    let app = App::new("cf-ssl-fail").await;
    app.add_domain("old.com", "transit", None).await;
    app.add_domain("bare.com", "transit", None).await;
    crate::runtime::lock(&app.core)
        .storage_mut()
        .save_cloudflare_metadata(old_cf_row("old.com", "success", None))
        .unwrap();
    app.cf.state().ssl_readback = "strict".to_string();

    let reply = app
        .post(
            "/admin/api/plugins/cloudflare/domains/old.com/ssl-flexible",
            json!({}),
        )
        .await;
    assert!(!reply.status.is_success(), "{}", reply.text);
    assert!(reply.text.contains("不是灵活"), "{}", reply.text);
    let meta = crate::runtime::lock(&app.core)
        .storage()
        .get_cloudflare_metadata("old.com")
        .unwrap()
        .unwrap();
    assert_eq!(meta.ssl_mode, None);

    // a domain that was never connected has no zone to change
    let reply = app
        .post(
            "/admin/api/plugins/cloudflare/domains/bare.com/ssl-flexible",
            json!({}),
        )
        .await;
    assert!(!reply.status.is_success(), "{}", reply.text);
    assert!(reply.text.contains("还没有接入"), "{}", reply.text);
}

// ============================================================================
// 插件设置入口、配置状态与结果顺序
// ============================================================================

/// The folded settings card of a plugin page: it carries the collapse marks, it is closed in the
/// HTML (the script only opens it from what the browser remembered), and its key is the one the
/// script stores the state under.
fn assert_folded_settings(page: &str, plugin: &str) {
    let card_start = page
        .find("id=\"plugin-settings\"")
        .unwrap_or_else(|| panic!("{} 页没有设置卡片", plugin));
    let card = &page[card_start..];
    let tag = &card[..card.find('>').unwrap()];
    for mark in [
        "data-collapse".to_string(),
        format!("data-collapse-key=\"{}-settings\"", plugin),
        "data-open=\"false\"".to_string(),
    ] {
        assert!(tag.contains(&mark), "{} 页的设置卡片缺少 {}", plugin, mark);
    }
    let toggle_start = card.find("data-collapse-toggle").expect("没有标题行按钮");
    let toggle: String = card[toggle_start..].chars().take(300).collect();
    assert!(toggle.contains("aria-expanded=\"false\""), "{}", plugin);
    assert!(toggle.contains("aria-controls=\"plugin-settings-body\""));
    assert!(card.contains("id=\"plugin-settings-body\""));
    assert!(card.contains("展开设置") && card.contains("插件设置"));
    // the form sits inside the folding container, not beside it
    let body = card.find("id=\"plugin-settings-body\"").unwrap();
    assert!(card.find("id=\"plugin-form\"").unwrap() > body);
}

#[tokio::test]
async fn cloudflare_settings_show_missing_configuration_and_open_in_a_modal() {
    let app = App::with_settings("modal-cf-missing").await;
    let page = app.get("/admin/cloudflare").await.text;
    let (entry, dialog) = page
        .split_once("id=\"cloudflare-settings-dialog\"")
        .unwrap();
    assert!(entry.contains("aria-haspopup=\"dialog\" aria-controls=\"cloudflare-settings-dialog\""));
    assert!(!entry.contains("data-collapse-key=\"cloudflare-settings\""));
    assert!(page.contains("data-status=\"missing\""));
    assert!(
        page.contains("缺少配置，点这里填写"),
        "缺配置时标题行要有提示"
    );
    assert!(page.contains("已启用，缺配置"));
    let (settings, domains) = dialog.split_once("id=\"cf-note\"").unwrap();
    for mark in [
        "tabindex=\"-1\" aria-labelledby=\"cloudflare-settings-title\" aria-hidden=\"true\"",
        "modal-dialog-scrollable",
        "data-bs-dismiss=\"modal\" aria-label=\"关闭\"",
        "id=\"plugin-form\"",
        "id=\"plugin-save-result\"",
        "id=\"plugin-verify-result\"",
        "保存设置",
        "测试连接",
    ] {
        assert!(settings.contains(mark), "浮窗缺少 {mark}");
    }
    assert!(domains.contains("id=\"cf-card\""));
    assert!(domains.contains("data-collapse"));
}

#[tokio::test]
async fn the_monitor_settings_are_folded_and_a_missing_key_is_called_out() {
    let app = App::with_settings("collapse-monitor-missing").await;
    let page = app.get("/admin/monitor").await.text;
    assert_folded_settings(&page, "monitor");
    assert!(page.contains("data-status=\"missing\""));
    assert!(page.contains("缺少配置，点这里填写"));
    // next to the check button, so the owner sees why it cannot run
    assert!(page.contains("还没有配置接口密钥"));
}

#[tokio::test]
async fn a_complete_configuration_has_no_missing_hint() {
    let app = App::with_settings("collapse-ready").await;
    app.put(CF_SETTINGS, cf_body(&app, "tok-fold-1234")).await;
    app.put(
        MONITOR_SETTINGS,
        json!({ "settings": { "BOCE_API_KEY": "boce-fold-5678" } }),
    )
    .await;
    for (uri, plugin) in [
        ("/admin/cloudflare", "cloudflare"),
        ("/admin/monitor", "monitor"),
    ] {
        let page = app.get(uri).await.text;
        if plugin == "monitor" {
            assert_folded_settings(&page, plugin);
        } else {
            assert!(page.contains("id=\"cloudflare-settings-dialog\" tabindex=\"-1\" aria-labelledby=\"cloudflare-settings-title\" aria-hidden=\"true\""));
        }
        assert!(page.contains("data-status=\"ready\""), "{}", uri);
        assert!(page.contains("已启用，配置完整"), "{}", uri);
        assert!(!page.contains("缺少配置，点这里填写"), "{}", uri);
    }
}

#[tokio::test]
async fn a_stopped_plugin_shows_its_state_on_the_settings_entry() {
    let app = App::with_settings("collapse-off").await;
    app.put(CF_SETTINGS, cf_body(&app, "tok-off-1234")).await;
    let off = app
        .put(
            "/admin/api/plugins/cloudflare/enabled",
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.text);
    let page = app.get("/admin/cloudflare").await.text;
    assert!(page.contains("aria-controls=\"cloudflare-settings-dialog\""));
    assert!(page.contains("data-status=\"disabled\""));
    assert!(page.contains("已停用") && page.contains("插件已停用，不会运行"));
}

#[tokio::test]
async fn the_status_tables_come_before_the_settings_summary() {
    let app = App::with_settings("collapse-order").await;
    app.add_domain("fresh.com", "transit", None).await;

    let cf = app.get("/admin/cloudflare").await.text;
    let table = cf.find("id=\"cf-card\"").expect("没有域名状态表");
    assert!(cf.contains("接入选中的域名"));
    assert!(
        table < cf.find("解析记录类型").unwrap(),
        "配置摘要应该在状态表下面"
    );
    assert!(table < cf.find("接入流程").unwrap());
    assert!(cf.contains("id=\"cf-result\""), "接入结果要有地方显示");
    // the 80 port note is one small line first; its full text is behind the fold
    assert!(cf.contains("id=\"cf-note\"") && cf.contains("详细说明"));
    assert!(cf.find("id=\"cf-note\"").unwrap() < table);

    let monitor = app.get("/admin/monitor").await.text;
    let button = monitor.find("立即检测一次").unwrap();
    let results = monitor.find("各域名当前结果").unwrap();
    let summary = monitor.find("对调度的影响").unwrap();
    assert!(
        button < summary && results < summary,
        "配置摘要应该在最下面"
    );
}

#[tokio::test]
async fn the_page_script_keeps_the_fold_state_under_a_prefixed_key() {
    use super::templates::ADMIN_JS;
    assert!(
        ADMIN_JS.contains("tiaotiaomao:collapsed:") && ADMIN_JS.contains("multihop:collapsed:")
    );
    assert!(ADMIN_JS.contains("localStorage"));
    assert!(ADMIN_JS.contains("data-collapse"));
    // the plugin cards open the settings on arrival
    let app = App::with_settings("collapse-link").await;
    let plugins = app.get("/admin/plugins").await.text;
    assert!(plugins.contains("href=\"/admin/cloudflare#plugin-settings\""));
    assert!(plugins.contains("href=\"/admin/monitor#plugin-settings\""));
}

// ---------------------------------------------------------------------------
// Data dashboard (the admin home page)
// ---------------------------------------------------------------------------

/// Visits of the moment: today, the current hour, now. `human` people (each its own visitor)
/// and `bot` crawlers on the short link, at `entry.com`.
fn seed_now(app: &App, url_id: i64, human: usize, bot: usize) {
    let now = crate::stats::now_unix();
    let ranges = crate::stats::DayRanges::now();
    let hour = crate::stats::local_hour(now, crate::stats::tz_offset_hours());
    let mut core = app.core.lock().unwrap();
    for i in 0..human {
        let visitor = format!("{:016x}", i + url_id as usize * 1000 + 7);
        core.storage_mut()
            .record_visit(&VisitRecord {
                url_id,
                entry_root: "entry.com",
                day: &ranges.today,
                kind: VisitKind::Human,
                visitor: Some(&visitor),
                hour,
                at: now,
                ip: Some("120.231.67.*"),
                user_agent:
                    "Mozilla/5.0 (iPhone; CPU iPhone OS 17_2 like Mac OS X) MicroMessenger/8.0.44",
            })
            .unwrap();
    }
    for _ in 0..bot {
        core.storage_mut()
            .record_visit(&VisitRecord {
                url_id,
                entry_root: "entry.com",
                day: &ranges.today,
                kind: VisitKind::Bot,
                visitor: None,
                hour,
                at: now,
                ip: Some("120.231.67.*"),
                user_agent:
                    "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
            })
            .unwrap();
    }
}

#[tokio::test]
async fn the_dashboard_is_the_statistics_page_with_all_six_blocks() {
    let app = App::new("dash-page").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let url = app.new_url("示例站", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();
    seed_now(&app, url, 2, 1);
    let reply = app.get("/admin/dashboard").await;
    assert_eq!(reply.status, StatusCode::OK);
    let page = reply.text;
    for needle in [
        "数据统计",
        "dash-cards",
        "id=\"dash-hourly\"",
        "id=\"dash-daily\"",
        "id=\"dash-detail\"",
        "id=\"dash-visitors\"",
        "/admin/static/chart.js",
        "今日访问趋势",
        "日期访问趋势",
        "访问明细数据",
        "最近访客记录",
        "脱敏地址",
        "示例站",
    ] {
        assert!(page.contains(needle), "首页缺少「{}」", needle);
    }
    // the old overview is gone
    assert!(!page.contains("最近监测结果"));
    assert!(!page.contains("全局开关</h3>"));
    assert!(!page.contains("Cloudflare 接入</h3>"));
}

#[tokio::test]
async fn the_overview_cards_match_the_seeded_visits() {
    let app = App::new("dash-overview").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let url = app.new_url("示例站", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();
    seed_now(&app, url, 3, 2);
    let json = app.get("/admin/api/stats/overview").await.json();
    let cards = json["cards"].as_array().unwrap();
    let by_key = |key: &str| {
        cards
            .iter()
            .find(|c| c["key"] == key)
            .unwrap_or_else(|| panic!("no card {}", key))
            .clone()
    };
    let total = by_key("total");
    assert_eq!(total["total"].as_i64(), Some(5));
    assert_eq!(total["today"].as_i64(), Some(5));
    assert_eq!(total["yesterday"].as_i64(), Some(0));
    // no divide by zero: yesterday is 0
    assert!(total["change_percent"].is_null());
    assert_eq!(by_key("human")["today"].as_i64(), Some(3));
    assert_eq!(by_key("bot")["today"].as_i64(), Some(2));
    assert_eq!(by_key("visitors")["today"].as_i64(), Some(3));
}

#[tokio::test]
async fn the_hourly_line_has_twenty_four_points_and_the_visit_in_its_hour() {
    let app = App::new("dash-hourly").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let url = app.new_url("示例站", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();
    seed_now(&app, url, 2, 1);
    let json = app.get("/admin/api/stats/hourly").await.json();
    let hours = json["hours"].as_array().unwrap();
    assert_eq!(hours.len(), 24);
    for (i, hour) in hours.iter().enumerate() {
        assert_eq!(hour["hour"].as_u64(), Some(i as u64));
    }
    let now_hour =
        crate::stats::local_hour(crate::stats::now_unix(), crate::stats::tz_offset_hours())
            as usize;
    assert_eq!(hours[now_hour]["human"].as_i64(), Some(2));
    assert_eq!(hours[now_hour]["bot"].as_i64(), Some(1));
}

#[tokio::test]
async fn the_daily_line_fills_the_missing_days_with_zero() {
    let app = App::new("dash-daily").await;
    let json = app
        .get("/admin/api/stats/daily?from=2026-03-01&to=2026-03-05")
        .await
        .json();
    let days = json["days"].as_array().unwrap();
    assert_eq!(days.len(), 5);
    assert_eq!(days[0]["day"], "2026-03-01");
    assert_eq!(days[4]["day"], "2026-03-05");
    assert!(days.iter().all(|d| d["total"].as_i64() == Some(0)));
    // no range at all: the last seven days including today
    let default = app.get("/admin/api/stats/daily").await.json();
    assert_eq!(default["days"].as_array().unwrap().len(), 7);
}

#[tokio::test]
async fn a_bad_date_or_a_too_long_range_is_a_chinese_error() {
    let app = App::new("dash-bad-date").await;
    let bad = app
        .get("/admin/api/stats/daily?from=2026-13-45&to=2026-03-05")
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert!(bad.json()["error"]
        .as_str()
        .unwrap()
        .contains("不是有效的日期"));
    let long = app
        .get("/admin/api/stats/daily?from=2020-01-01&to=2026-03-05")
        .await;
    assert_eq!(long.status, StatusCode::BAD_REQUEST);
    assert!(long.json()["error"]
        .as_str()
        .unwrap()
        .contains("最多 366 天"));
    let reversed = app
        .get("/admin/api/stats/detail?from=2026-03-05&to=2026-03-01")
        .await;
    assert_eq!(reversed.status, StatusCode::BAD_REQUEST);
    assert!(reversed.json()["error"]
        .as_str()
        .unwrap()
        .contains("开始日期不能晚于结束日期"));
}

#[tokio::test]
async fn the_visitor_page_size_is_capped_at_one_hundred() {
    let app = App::new("dash-page-size").await;
    let json = app
        .get("/admin/api/stats/visitors?page=1&page_size=5000")
        .await
        .json();
    assert_eq!(json["page_size"].as_u64(), Some(100));
    assert_eq!(json["page"].as_u64(), Some(1));
}

#[tokio::test]
async fn the_recent_visitors_are_paged_newest_first_with_parsed_labels() {
    let app = App::new("dash-visitors").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let url = app.new_url("示例站", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();
    seed_now(&app, url, 2, 1);
    let json = app
        .get("/admin/api/stats/visitors?page=1&page_size=10")
        .await
        .json();
    assert_eq!(json["total"].as_i64(), Some(3));
    let rows = json["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_eq!(row["entry_root"], "entry.com");
        assert_eq!(row["url_name"], "示例站");
        assert_eq!(row["ip"], "120.231.67.*");
    }
    let phone = rows
        .iter()
        .find(|r| r["kind"] == "human")
        .expect("a human row");
    assert_eq!(phone["device"], "手机");
    assert_eq!(phone["os"], "iOS");
    assert_eq!(phone["platform"], "微信");
    let crawler = rows.iter().find(|r| r["kind"] == "bot").expect("a bot row");
    assert_eq!(crawler["platform"], "爬虫");
    assert_eq!(crawler["kind_label"], "蜘蛛");
    // the kind filter narrows the list
    let humans = app.get("/admin/api/stats/visitors?kind=human").await.json();
    assert_eq!(humans["total"].as_i64(), Some(2));
    let bad_kind = app.get("/admin/api/stats/visitors?kind=other").await;
    assert_eq!(bad_kind.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_stats_endpoints_refuse_a_visitor_who_is_not_logged_in() {
    let app = App::logged_out("dash-auth");
    for uri in [
        "/admin/api/stats/overview",
        "/admin/api/stats/hourly",
        "/admin/api/stats/daily",
        "/admin/api/stats/detail",
        "/admin/api/stats/visitors",
    ] {
        let reply = app.send(Method::GET, uri, None, false).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", uri);
    }
}

#[tokio::test]
async fn the_detail_table_has_a_row_per_day_and_a_total_line() {
    let app = App::new("dash-detail").await;
    app.add_domain("entry.com", "entry", Some("go")).await;
    let url = app.new_url("示例站", "go.entry.com").await.json()["id"]
        .as_i64()
        .unwrap();
    seed_now(&app, url, 2, 1);
    let today = crate::stats::DayRanges::now().today;
    let json = app
        .get(&format!(
            "/admin/api/stats/detail?from={}&to={}",
            today, today
        ))
        .await
        .json();
    assert_eq!(json["rows"].as_array().unwrap().len(), 1);
    assert_eq!(json["total"]["human"].as_i64(), Some(2));
    assert_eq!(json["total"]["bot"].as_i64(), Some(1));
    assert_eq!(json["total"]["total"].as_i64(), Some(3));
}

#[tokio::test]
async fn the_chart_library_is_served_from_the_binary() {
    let app = App::logged_out("dash-chartjs");
    let reply = app.get("/admin/static/chart.js").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.text.contains("Chart.js v4.4.7"));
}

// ============================================================================
// 目标网址与「网址状态」页
// ============================================================================

/// 本地假线路：`/ok` 200，其它 404
fn mock_lines() -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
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
                    let mut chunk = [0u8; 512];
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
                    } else {
                        ("404", "Not Found")
                    };
                    let _ = stream.write_all(
                        format!(
                            "HTTP/1.1 {} {}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                            code, reason
                        )
                        .as_bytes(),
                    );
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

/// 建一条入口域名，好让短链保存得下
async fn with_entry(app: &App) {
    let entry = app
        .call(
            Method::POST,
            "/admin/api/domains",
            json!({"root_domain": "entry1.com", "pool": "entry", "prefix": "go"}),
        )
        .await;
    assert_eq!(entry.status, StatusCode::OK);
}

async fn create_multi(app: &App, base: &str) -> i64 {
    with_entry(app).await;
    let reply = app
        .call(
            Method::POST,
            "/admin/api/urls",
            json!({
                "name": "多线路",
                "link": format!("{}/ok", base),
                "entry_domain": "go.entry1.com",
                "targets": [
                    {"link": format!("{}/ok", base), "weight": 100, "enabled": true},
                    {"link": format!("{}/missing", base), "weight": 50, "enabled": true}
                ],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    reply.json()["id"].as_i64().unwrap()
}

#[tokio::test]
async fn the_status_page_lists_failures_and_links_to_the_edit_page() {
    let app = App::new("target-status-page").await;
    let (base, stop) = mock_lines();
    let id = create_multi(&app, &base).await;

    // 全部重测一次，失败的那条应被标出来
    let check = app
        .call(Method::POST, "/admin/api/targets/check-all", json!({}))
        .await;
    assert_eq!(check.status, StatusCode::OK);
    let result = check.json();
    assert_eq!(result["checked"], 2);
    assert_eq!(result["down"], 1);

    let page = app.get("/admin/targets").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.text.contains("多线路"), "{}", page.text);
    assert!(page.text.contains("不可用"));
    assert!(page.text.contains("row-fail"), "失败项要高亮");
    assert!(page.text.contains(&format!("/admin/urls/{}/edit", id)));

    // 按状态筛选
    let only_down = app.get("/admin/api/targets/status?status=down").await;
    assert_eq!(only_down.status, StatusCode::OK);
    let json = only_down.json();
    assert_eq!(json["total"], 1);
    assert_eq!(json["items"][0]["status"], "down");
    assert_eq!(json["items"][0]["http_status"], 404);
    assert_eq!(json["items"][0]["url_id"], id);
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
}

#[tokio::test]
async fn one_target_can_be_rechecked_by_itself() {
    let app = App::new("target-recheck").await;
    let (base, stop) = mock_lines();
    let id = create_multi(&app, &base).await;
    let target_id = {
        let core = app.core.lock().unwrap();
        core.storage().list_targets(id).unwrap()[0].id
    };
    let reply = app
        .call(
            Method::POST,
            &format!("/admin/api/targets/{}/check", target_id),
            json!({}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let json = reply.json();
    assert_eq!(json["status"], "available");
    assert_eq!(json["http_status"], 200);
    assert!(json["latency_ms"].as_i64().is_some());
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
}

#[tokio::test]
async fn saving_targets_keeps_their_ids_and_the_first_link_in_step() {
    let app = App::new("target-save").await;
    let (base, stop) = mock_lines();
    let id = create_multi(&app, &base).await;
    let first_id = {
        let core = app.core.lock().unwrap();
        core.storage().list_targets(id).unwrap()[0].id
    };
    let reply = app
        .call(
            Method::PUT,
            &format!("/admin/api/urls/{}", id),
            json!({
                "name": "多线路",
                // 改成两条：第一条保留原来的编号
                "link": format!("{}/missing", base),
                "entry_domain": "go.entry1.com",
                "targets": [
                    {"id": first_id, "link": format!("{}/missing", base), "weight": 10, "enabled": true},
                    {"link": format!("{}/ok", base), "weight": 90, "enabled": false}
                ],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let core = app.core.lock().unwrap();
    let targets = core.storage().list_targets(id).unwrap();
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].id, first_id);
    assert_eq!(targets[0].weight, 10);
    assert!(!targets[1].enabled);
    // urls.link 跟着第一条目标
    assert_eq!(
        core.storage().get_url(id).unwrap().link,
        format!("{}/missing", base)
    );
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
}
