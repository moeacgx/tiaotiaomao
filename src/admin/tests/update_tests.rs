//! The built-in update through the admin: the check and apply endpoints, and the version in
//! the page. The release is a local fake and the "installed program" is a temp file, so
//! nothing goes online and the test binary is never replaced.

use axum::http::{Method, StatusCode};
use serde_json::json;

use super::{assert_chinese_error, App};
use crate::update::testing::{make_tar_gz, FAKE_ELF};
use crate::update::{UpdateError, ASSET_LINUX, SUMS_NAME};

fn old_file(app: &App) -> std::path::PathBuf {
    let mut name = app.update_exe.as_os_str().to_owned();
    name.push(".old");
    std::path::PathBuf::from(name)
}

#[tokio::test]
async fn update_endpoints_refuse_a_visitor_who_is_not_logged_in() {
    let app = App::logged_out("update-anon");
    let reply = app
        .send(Method::GET, "/admin/api/update/check", None, false)
        .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    let reply = app
        .send(Method::POST, "/admin/api/update/apply", None, false)
        .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    // nothing was downloaded and the program is untouched
    assert!(app.update_source.downloads.lock().unwrap().is_empty());
    assert_eq!(std::fs::read(&app.update_exe).unwrap(), b"OLD PROGRAM");
}

#[tokio::test]
async fn every_page_shows_the_version_and_the_check_button() {
    let app = App::new("update-version").await;
    let version = format!("v{}", env!("CARGO_PKG_VERSION"));
    for uri in [
        "/admin/dashboard",
        "/admin/domains",
        "/admin/plugins",
        "/admin/stats",
    ] {
        let page = app.get(uri).await.text;
        assert!(
            page.contains(&format!(
                "data-role=\"app-version\" title=\"当前版本\">{}</span>",
                version
            )),
            "{uri} has no version"
        );
        assert!(page.contains("data-action=\"check-update\""), "{uri}");
        assert!(page.contains("检查更新"), "{uri}");
        // top right of the page head, next to the account, not in the sidebar
        let head = page.find("<div class=\"page-head\">").expect("page head");
        let tools = page.find("class=\"head-tools\"").expect("head tools");
        let user = page.find("当前账号：admin").expect("account");
        let ver = page.find("data-role=\"app-version\"").expect("version");
        let button = page.find("data-action=\"check-update\"").expect("button");
        assert!(
            head < tools && tools < user && user < ver && ver < button,
            "{uri}"
        );
        let aside_end = page.find("</aside>").unwrap();
        assert!(
            head > aside_end,
            "{uri}: the entry must not be in the sidebar"
        );
    }
    assert_eq!(version, "v1.4.0");
}

#[tokio::test]
async fn the_page_script_checks_once_a_day_and_always_on_a_click() {
    let app = App::new("update-script").await;
    let js = app.get("/admin/static/admin.js").await.text;
    // the last automatic check is kept in localStorage; 24 hours between automatic checks
    assert!(
        js.contains("tiaotiaomao:last-update-check") && js.contains("multihop:last-update-check")
    );
    assert!(js.contains("24 * 60 * 60 * 1000"));
    // the modal asks with 立即更新 / 稍后, the manual button checks without looking at the clock
    assert!(js.contains("立即更新") && js.contains("稍后"));
    assert!(js.contains("check(true)"), "the click always checks");
    assert!(js.contains("当前是") || js.contains("res.message"));
}

#[tokio::test]
async fn check_reports_a_newer_release() {
    let app = App::new("update-check-new").await;
    let reply = app.get("/admin/api/update/check").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let body = reply.json();
    assert_eq!(body["current"], "1.4.0");
    assert_eq!(body["latest"], "1.4.1");
    assert_eq!(body["has_update"], true);
    assert_eq!(body["can_apply"], true);
    assert_eq!(
        body["release_url"],
        "https://github.com/moeacgx/tiaotiaomao/releases/tag/v1.4.1"
    );
    assert_eq!(body["published_at"], "2026-12-01T08:00:00Z");
    assert!(body["notes"].as_str().unwrap().contains("新功能一"));
    assert_eq!(body["message"], "发现新版本 v1.4.1");
    // checking downloads nothing and changes nothing
    assert!(app.update_source.downloads.lock().unwrap().is_empty());
    assert_eq!(std::fs::read(&app.update_exe).unwrap(), b"OLD PROGRAM");
}

#[tokio::test]
async fn check_says_up_to_date_for_same_or_older_release() {
    for (name, tag) in [("update-same", "v1.4.0"), ("update-older", "v0.9.0")] {
        let app = App::build_with(name, Default::default(), |source, _| {
            source.tag = tag.to_string();
        });
        let mut app = app;
        app.login().await;
        let body = app.get("/admin/api/update/check").await.json();
        assert_eq!(body["has_update"], false, "{tag}");
        assert_eq!(body["message"], "已是最新版本 v1.4.0", "{tag}");
    }
}

#[tokio::test]
async fn check_without_any_release_is_a_friendly_answer_not_an_error() {
    let mut app = App::build_with("update-norelease", Default::default(), |source, _| {
        source.fail_latest = Some(UpdateError::NoRelease);
    });
    app.login().await;
    let reply = app.get("/admin/api/update/check").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let body = reply.json();
    assert_eq!(body["latest"], serde_json::Value::Null);
    assert_eq!(body["has_update"], false);
    assert_eq!(body["message"], "暂时没有可用版本");
}

#[tokio::test]
async fn check_network_failure_is_a_chinese_bad_gateway() {
    let mut app = App::build_with("update-offline", Default::default(), |source, _| {
        source.fail_latest = Some(UpdateError::Network(
            "检查更新：无法连接，请检查网络或稍后再试".into(),
        ));
    });
    app.login().await;
    let reply = app.get("/admin/api/update/check").await;
    assert_chinese_error(&reply, StatusCode::BAD_GATEWAY, "无法连接");
}

#[tokio::test]
async fn apply_replaces_the_program_and_keeps_the_old_one() {
    let app = App::new("update-apply").await;
    let reply = app.post("/admin/api/update/apply", json!({})).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let body = reply.json();
    assert_eq!(body["ok"], true);
    assert_eq!(body["version"], "1.4.1");
    // the test updater does not restart the process
    assert_eq!(body["restarting"], false);
    assert_eq!(std::fs::read(&app.update_exe).unwrap(), FAKE_ELF);
    assert_eq!(std::fs::read(old_file(&app)).unwrap(), b"OLD PROGRAM");
}

#[tokio::test]
async fn apply_with_a_bad_checksum_leaves_the_program_untouched() {
    let asset = ASSET_LINUX;
    let mut app = App::build_with("update-badsum", Default::default(), |source, _| {
        let tampered = make_tar_gz("tiaotiaomao", b"ELF tampered");
        source.files.insert(asset.to_string(), tampered);
    });
    app.login().await;
    let reply = app.post("/admin/api/update/apply", json!({})).await;
    assert_chinese_error(&reply, StatusCode::BAD_GATEWAY, "SHA-256 校验没有通过");
    assert_eq!(std::fs::read(&app.update_exe).unwrap(), b"OLD PROGRAM");
    assert!(!old_file(&app).exists(), "no .old file was created");
    let files: Vec<_> = std::fs::read_dir(&app.update_dir).unwrap().collect();
    assert_eq!(files.len(), 1, "no .new file was left");
}

#[tokio::test]
async fn apply_with_a_failed_download_leaves_the_program_untouched() {
    let mut app = App::build_with("update-nodownload", Default::default(), |source, _| {
        source.fail_download = Some(UpdateError::Network(
            "下载失败：无法连接，请检查网络或稍后再试".into(),
        ));
    });
    app.login().await;
    let reply = app.post("/admin/api/update/apply", json!({})).await;
    assert_chinese_error(&reply, StatusCode::BAD_GATEWAY, "下载失败");
    assert_eq!(std::fs::read(&app.update_exe).unwrap(), b"OLD PROGRAM");
}

#[tokio::test]
async fn apply_without_the_checksum_entry_is_refused() {
    let mut app = App::build_with("update-nosums", Default::default(), |source, _| {
        source.files.remove(SUMS_NAME);
    });
    app.login().await;
    let reply = app.post("/admin/api/update/apply", json!({})).await;
    assert_chinese_error(&reply, StatusCode::BAD_GATEWAY, "SHA256SUMS");
    assert_eq!(std::fs::read(&app.update_exe).unwrap(), b"OLD PROGRAM");
}

#[tokio::test]
async fn apply_when_already_latest_does_nothing() {
    let mut app = App::build_with("update-apply-latest", Default::default(), |source, _| {
        source.tag = "v1.4.0".to_string();
    });
    app.login().await;
    let reply = app.post("/admin/api/update/apply", json!({})).await;
    assert_chinese_error(&reply, StatusCode::CONFLICT, "已是最新版本");
    assert_eq!(std::fs::read(&app.update_exe).unwrap(), b"OLD PROGRAM");
}

#[tokio::test]
async fn unsupported_platform_asks_for_a_manual_download() {
    let mut app = App::build_with("update-platform", Default::default(), |_, updater| {
        updater.asset = Err(UpdateError::UnsupportedPlatform);
    });
    app.login().await;
    let body = app.get("/admin/api/update/check").await.json();
    assert_eq!(body["has_update"], true);
    assert_eq!(body["can_apply"], false);
    assert!(body["message"].as_str().unwrap().contains("请手动下载"));
    let reply = app.post("/admin/api/update/apply", json!({})).await;
    assert_chinese_error(
        &reply,
        StatusCode::CONFLICT,
        "暂不支持在当前平台自动更新，请手动下载",
    );
}

#[tokio::test]
async fn disabled_update_hides_the_entry_and_refuses_the_calls() {
    let mut app = App::build_with("update-disabled", Default::default(), |_, updater| {
        updater.enabled = false;
    });
    app.login().await;
    let page = app.get("/admin/dashboard").await.text;
    assert!(!page.contains("data-action=\"check-update\""));
    // the version itself is still shown
    assert!(page.contains("v1.4.0"));
    let reply = app.get("/admin/api/update/check").await;
    assert_chinese_error(&reply, StatusCode::FORBIDDEN, "TIAOTIAOMAO_UPDATE_DISABLE");
    let reply = app.post("/admin/api/update/apply", json!({})).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(app.update_source.downloads.lock().unwrap().is_empty());
    assert_eq!(std::fs::read(&app.update_exe).unwrap(), b"OLD PROGRAM");
}

#[tokio::test]
async fn windows_is_told_to_download_by_hand_but_can_still_check() {
    let mut app = App::build_with("update-windows", Default::default(), |_, updater| {
        updater.asset = Err(UpdateError::WindowsManualOnly);
    });
    app.login().await;
    // looking for a new version works on every platform
    let body = app.get("/admin/api/update/check").await.json();
    assert_eq!(body["latest"], "1.4.1");
    assert_eq!(body["has_update"], true);
    assert_eq!(body["can_apply"], false);
    assert_eq!(
        body["message"],
        "当前是 Windows，自动更新只支持 Linux，请手动下载替换"
    );
    // applying is refused and nothing is downloaded or replaced
    let reply = app.post("/admin/api/update/apply", json!({})).await;
    assert_chinese_error(
        &reply,
        StatusCode::CONFLICT,
        "当前是 Windows，自动更新只支持 Linux，请手动下载替换",
    );
    assert!(app.update_source.downloads.lock().unwrap().is_empty());
    assert_eq!(std::fs::read(&app.update_exe).unwrap(), b"OLD PROGRAM");
}
