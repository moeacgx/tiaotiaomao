use super::*;
use tower_sessions::session::Id;
use tower_sessions::SessionStore;

const USERNAME: &str = "/admin/api/account/username";
const PASSWORD: &str = "/admin/api/account/password";
const ORIGINAL_USER: &str = "admin";
const ORIGINAL_PASSWORD: &str = "secret-pass";
const NEW_USER: &str = "new-operator";
const NEW_PASSWORD: &str = "new-test-password";

fn username_change(current: &str) -> Value {
    json!({"username": NEW_USER, "current_password": current})
}

fn password_change(current: &str, confirmation: &str) -> Value {
    json!({"current_password": current, "new_password": NEW_PASSWORD, "confirm_password": confirmation})
}

async fn login(app: &App, user: &str, password: &str) -> Reply {
    app.send(
        Method::POST,
        "/admin/login",
        Some((
            "application/x-www-form-urlencoded",
            format!("username={user}&password={password}"),
        )),
        false,
    )
    .await
}

fn cookie(reply: &Reply) -> String {
    reply.headers[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

async fn assert_logged_out(app: &App) {
    let page = app.get("/admin/account").await;
    assert_eq!(page.status, StatusCode::SEE_OTHER);
    assert_eq!(page.headers[header::LOCATION], "/admin/login");
    let api = app.get("/admin/api/switches").await;
    assert_eq!(api.status, StatusCode::UNAUTHORIZED);
}

fn use_sessions(app: &mut App, sessions: SqliteSessionStore, auth: AdminAuth) {
    app.router = create_admin_router(AppState::new(
        app.core.clone(),
        auth,
        Arc::new(PublicConfig::default()),
        sessions.clone(),
    ));
    app.sessions = sessions;
}

#[tokio::test]
async fn account_page_has_two_forms_and_is_linked_from_the_sidebar() {
    let app = App::new("account-page").await;
    let page = app.get("/admin/account").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.text.contains("href=\"/admin/account\""));
    assert!(page.text.contains(USERNAME) && page.text.contains(PASSWORD));
    assert!(page.text.contains("修改用户名") && page.text.contains("修改密码"));
    assert_eq!(
        page.text
            .matches("autocomplete=\"current-password\"")
            .count(),
        2
    );
    assert!(page.text.contains("name=\"confirm_password\""));
    assert_eq!(
        page.text
            .matches("type=\"submit\" class=\"btn btn-primary\" disabled")
            .count(),
        2
    );
    assert!(page.text.contains("data-account-unavailable"));
    let script = page
        .text
        .split_once("<script src=\"/admin/static/admin.js?v=")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    let asset = app.get(&format!("/admin/static/admin.js?v={script}")).await;
    assert_eq!(asset.status, StatusCode::OK);
    use sha2::{Digest, Sha256};
    assert_eq!(
        script,
        format!("{:x}", Sha256::digest(asset.text.as_bytes()))
    );
}

#[tokio::test]
async fn wrong_current_password_or_mismatched_confirmation_leaves_account_unchanged() {
    let app = App::new("account-invalid").await;
    let bad_name = app.put(USERNAME, username_change("wrong")).await;
    assert_chinese_error(&bad_name, StatusCode::BAD_REQUEST, "当前密码");
    let bad_password = app
        .put(PASSWORD, password_change("wrong", NEW_PASSWORD))
        .await;
    assert_chinese_error(&bad_password, StatusCode::BAD_REQUEST, "当前密码");
    let mismatch = app
        .put(PASSWORD, password_change(ORIGINAL_PASSWORD, "different"))
        .await;
    assert_chinese_error(&mismatch, StatusCode::BAD_REQUEST, "一致");
    let multiline = app
        .put(
            PASSWORD,
            json!({
                "current_password": ORIGINAL_PASSWORD,
                "new_password": "first\nsecond",
                "confirm_password": "first\nsecond"
            }),
        )
        .await;
    assert_chinese_error(&multiline, StatusCode::BAD_REQUEST, "换行");
    assert_eq!(app.get("/admin/account").await.status, StatusCode::OK);
    assert_eq!(
        login(&app, ORIGINAL_USER, ORIGINAL_PASSWORD).await.status,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        login(&app, NEW_USER, NEW_PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn account_write_requires_a_session_and_a_non_simple_json_request() {
    let app = App::new("account-csrf").await;
    let request = Request::builder()
        .method(Method::POST)
        .uri(USERNAME)
        .header(header::ORIGIN, "https://external.example")
        .header(header::COOKIE, &app.cookie)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(
            "username=new-operator&current_password=secret-pass",
        ))
        .unwrap();
    let form = app.router.clone().oneshot(request).await.unwrap();
    assert_eq!(form.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(form.headers()[header::ALLOW], "PUT");
    assert_eq!(form.headers()[header::CACHE_CONTROL], "no-store");
    assert!(form.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/html"));
    let body = form.into_body().collect().await.unwrap().to_bytes();
    let html = std::str::from_utf8(&body).unwrap();
    assert!(html.contains("未保存") && html.contains("href=\"/admin/account\""));
    assert!(!html.contains(ORIGINAL_PASSWORD));

    let plain = app
        .send(
            Method::PUT,
            USERNAME,
            Some(("text/plain", username_change(ORIGINAL_PASSWORD).to_string())),
            true,
        )
        .await;
    assert_eq!(plain.status, StatusCode::BAD_REQUEST);

    let request = Request::builder()
        .method(Method::OPTIONS)
        .uri(PASSWORD)
        .header(header::ORIGIN, "https://external.example")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "PUT")
        .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
        .body(Body::empty())
        .unwrap();
    let preflight = app.router.clone().oneshot(request).await.unwrap();
    assert!(!preflight.status().is_success());
    assert!(!preflight
        .headers()
        .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));

    let anonymous = app
        .send(
            Method::PUT,
            USERNAME,
            Some((
                "application/json",
                username_change(ORIGINAL_PASSWORD).to_string(),
            )),
            false,
        )
        .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get("/admin/account").await.status, StatusCode::OK);
    assert!(app.sessions.account().await.unwrap().is_none());
}

#[tokio::test]
async fn each_credential_change_rejects_both_old_devices_and_old_login() {
    for (path, change, new_user, new_password) in [
        (
            USERNAME,
            username_change(ORIGINAL_PASSWORD),
            NEW_USER,
            ORIGINAL_PASSWORD,
        ),
        (
            PASSWORD,
            password_change(ORIGINAL_PASSWORD, NEW_PASSWORD),
            ORIGINAL_USER,
            NEW_PASSWORD,
        ),
    ] {
        let mut app = App::new(if path == USERNAME {
            "account-rename"
        } else {
            "account-password"
        })
        .await;
        let second = app.fresh_login().await;
        // 浏览器从 HTTPS 页面提交，Nginx 向应用转发的是 HTTP 请求。
        let request = Request::builder()
            .method(Method::PUT)
            .uri(path)
            .header(header::HOST, "admin.example")
            .header(header::ORIGIN, "https://admin.example")
            .header("sec-fetch-site", "same-origin")
            .header("x-forwarded-proto", "http")
            .header(header::COOKIE, &app.cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(change.to_string()))
            .unwrap();
        let saved = app.router.clone().oneshot(request).await.unwrap();
        assert_eq!(saved.status(), StatusCode::OK);
        let removed_cookie = saved.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(removed_cookie.contains("Max-Age=0"));
        assert!(removed_cookie.contains("Path=/admin"));
        let body = saved.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"ok": true})
        );
        let signed_out = app.get("/admin/login?account_updated=1").await;
        assert_eq!(signed_out.status, StatusCode::OK);
        assert_eq!(signed_out.headers[header::CACHE_CONTROL], "no-store");
        assert!(signed_out.text.contains("账号设置已保存，请重新登录"));
        assert!(signed_out.text.contains("action=\"/admin/login\""));
        assert_logged_out(&app).await;
        app.cookie = second;
        assert_logged_out(&app).await;
        assert_eq!(
            login(&app, ORIGINAL_USER, ORIGINAL_PASSWORD).await.status,
            StatusCode::UNAUTHORIZED
        );
        let reply = login(&app, new_user, new_password).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        app.cookie = cookie(&reply);
        assert_eq!(app.get("/admin/account").await.status, StatusCode::OK);
        assert_eq!(app.get("/admin/api/switches").await.status, StatusCode::OK);
    }
}

#[tokio::test]
async fn two_parallel_changes_from_the_same_version_cannot_both_commit() {
    let app = App::new("account-parallel").await;
    let (rename, password) = tokio::join!(
        app.put(USERNAME, username_change(ORIGINAL_PASSWORD)),
        app.put(PASSWORD, password_change(ORIGINAL_PASSWORD, NEW_PASSWORD)),
    );
    if rename.status == StatusCode::OK {
        assert_eq!(password.status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            login(&app, NEW_USER, ORIGINAL_PASSWORD).await.status,
            StatusCode::SEE_OTHER
        );
    } else {
        assert_eq!(rename.status, StatusCode::UNAUTHORIZED);
        assert_eq!(password.status, StatusCode::OK);
        assert_eq!(
            login(&app, ORIGINAL_USER, NEW_PASSWORD).await.status,
            StatusCode::SEE_OTHER
        );
    }
}

#[tokio::test]
async fn account_migrates_an_old_database_and_persists_credentials_and_new_session() {
    let mut app = App::logged_out("account-restart");
    let path = app.update_dir.join("old-install.db");
    let legacy_cookie_id = Id::default();
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE categories (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
             INSERT INTO categories VALUES (1, '旧分类');
             CREATE TABLE admin_sessions (id TEXT PRIMARY KEY, data TEXT NOT NULL, expires_at INTEGER NOT NULL);",
        ).unwrap();
        db.execute(
            "INSERT INTO admin_sessions VALUES (?1, ?2, ?3)",
            (
                legacy_cookie_id.to_string(),
                json!({"user": ORIGINAL_USER}).to_string(),
                time::OffsetDateTime::now_utc().unix_timestamp() + 3600,
            ),
        )
        .unwrap();
    }
    let bootstrap = Credentials::from_password(ORIGINAL_USER.into(), ORIGINAL_PASSWORD).unwrap();
    let session = SqliteSessionStore::open(&path).unwrap();
    use_sessions(&mut app, session, AdminAuth::new(Some(bootstrap)));
    let reply = login(&app, ORIGINAL_USER, ORIGINAL_PASSWORD).await;
    let cookie_name = cookie(&reply).split('=').next().unwrap().to_string();
    app.cookie = format!("{cookie_name}={legacy_cookie_id}");
    assert_eq!(app.get("/admin/account").await.status, StatusCode::OK);

    let denied_name = app.put(USERNAME, username_change("wrong")).await;
    assert_eq!(denied_name.status, StatusCode::BAD_REQUEST);
    let denied = app
        .put(PASSWORD, password_change("wrong", NEW_PASSWORD))
        .await;
    assert_eq!(denied.status, StatusCode::BAD_REQUEST);
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        let rows: i64 = db
            .query_row("SELECT COUNT(*) FROM admin_account", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }

    let old_device = app.fresh_login().await;
    let old_id = old_device.split_once('=').unwrap().1.parse::<Id>().unwrap();
    let stale = app.sessions.load(&old_id).await.unwrap().unwrap();
    assert_eq!(
        app.put(USERNAME, username_change(ORIGINAL_PASSWORD))
            .await
            .status,
        StatusCode::OK
    );

    // 模拟旧请求在凭据提交之后保存快照，以及已通过旧密码验证的登录此时才创建会话。
    app.sessions.save(&stale).await.unwrap();
    let mut late_login = stale;
    late_login.id = Id::default();
    app.sessions.create(&mut late_login).await.unwrap();
    for old_cookie in [
        app.cookie.clone(),
        old_device,
        format!("{cookie_name}={}", late_login.id),
    ] {
        app.cookie = old_cookie;
        assert_logged_out(&app).await;
    }
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        let name: String = db
            .query_row("SELECT name FROM categories WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(name, "旧分类");
        let (username, hash): (String, String) = db
            .query_row(
                "SELECT username, password_hash FROM admin_account",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(username, NEW_USER);
        assert!(hash.starts_with("$argon2id$"));
        assert!(!hash.contains(ORIGINAL_PASSWORD));
    }
    let active = login(&app, NEW_USER, ORIGINAL_PASSWORD).await;
    assert_eq!(active.status, StatusCode::SEE_OTHER);
    app.cookie = cookie(&active);

    let reopened = SqliteSessionStore::open(&path).unwrap();
    let auth = AdminAuth::from_env(&reopened).await.unwrap();
    use_sessions(&mut app, reopened, auth);
    assert_eq!(app.get("/admin/account").await.status, StatusCode::OK);
    assert_eq!(
        login(&app, ORIGINAL_USER, ORIGINAL_PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(&app, NEW_USER, ORIGINAL_PASSWORD).await.status,
        StatusCode::SEE_OTHER
    );
}
