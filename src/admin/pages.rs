//! The server-rendered pages. A visitor who is not logged in is sent to the login page.
//! Changes are made by the page script through the JSON API, not by these handlers.

use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Form,
};
use serde::Deserialize;
use std::collections::HashMap;
use tower_sessions::Session;

use crate::admin::api_docs_templates;
use crate::admin::api_templates;
use crate::admin::auth::VerifyError;
use crate::admin::dashboard_templates;
use crate::admin::handlers::{
    build_category_views, build_domain_views, build_url_view, build_url_views, is_authenticated,
    AppState, SESSION_USER_KEY,
};
use crate::admin::plugins::{cloudflare_overview, MonitorJob};
use crate::admin::session_store::SESSION_VERSION_KEY;
use crate::admin::stats::build_stats;
use crate::admin::stats_api;
use crate::admin::stats_templates;
use crate::admin::templates::{self, esc};
use crate::admin::AdminError;
use crate::admin::{plugin_templates, plugin_view};
use crate::core::Core;
use crate::stats::DayRanges;
use crate::storage::{DomainPool, StorageError};

pub(super) async fn current_user(session: &Session) -> Option<String> {
    session.get::<String>(SESSION_USER_KEY).await.ok().flatten()
}

fn error_status(err: &AdminError) -> StatusCode {
    match err {
        AdminError::Storage(StorageError::UrlNotFound(_))
        | AdminError::Storage(StorageError::TargetNotFound(_))
        | AdminError::Storage(StorageError::CategoryNotFound(_))
        | AdminError::Storage(StorageError::DomainNotFound(_)) => StatusCode::NOT_FOUND,
        AdminError::Auth(_) => StatusCode::UNAUTHORIZED,
        AdminError::InvalidInput(_) => StatusCode::BAD_REQUEST,
        AdminError::Conflict(_) => StatusCode::CONFLICT,
        AdminError::Forbidden(_) => StatusCode::FORBIDDEN,
        AdminError::Upstream(_) => StatusCode::BAD_GATEWAY,
        AdminError::Storage(_) | AdminError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn error_message(err: &AdminError) -> String {
    match err {
        AdminError::Storage(e) => crate::admin::storage_error_message(e),
        AdminError::Auth(m)
        | AdminError::InvalidInput(m)
        | AdminError::Conflict(m)
        | AdminError::Forbidden(m)
        | AdminError::Upstream(m)
        | AdminError::Internal(m) => m.clone(),
    }
}

/// Run `build` against the core (on a blocking thread, lock not held across an await) and wrap
/// its body in the page frame
async fn render_page<F>(
    state: &AppState,
    session: &Session,
    active: &'static str,
    title: &'static str,
    build: F,
) -> Response
where
    F: FnOnce(&Core) -> Result<String, AdminError> + Send + 'static,
{
    render_page_with_actions(state, session, active, title, move |core| {
        let body = build(core)?;
        Ok((String::new(), body))
    })
    .await
}

/// The same, for a page that puts controls on the right of its heading. `build` returns the
/// heading controls first and the page body second.
async fn render_page_with_actions<F>(
    state: &AppState,
    session: &Session,
    active: &'static str,
    title: &'static str,
    build: F,
) -> Response
where
    F: FnOnce(&Core) -> Result<(String, String), AdminError> + Send + 'static,
{
    let Some(user) = current_user(session).await else {
        return Redirect::to("/admin/login").into_response();
    };
    match state.with_core(move |core| build(core)).await {
        Ok((actions, body)) => Html(templates::layout_with_actions(
            title,
            active,
            &user,
            &actions,
            &body,
            state.update.enabled,
        ))
        .into_response(),
        Err(err) => {
            let body = format!(
                "<div class=\"notice bad\">{}</div><p><a href=\"/admin/dashboard\">返回概览</a></p>",
                esc(&error_message(&err))
            );
            (
                error_status(&err),
                Html(templates::layout(
                    title,
                    active,
                    &user,
                    &body,
                    state.update.enabled,
                )),
            )
                .into_response()
        }
    }
}

// ============================================================================
// Entry, login and logout
// ============================================================================

/// `/admin`: the overview when logged in, the login page otherwise
pub async fn admin_root(session: Session) -> Redirect {
    if is_authenticated(&session).await {
        Redirect::to("/admin/dashboard")
    } else {
        Redirect::to("/admin/login")
    }
}

pub async fn login_page(
    session: Session,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let response = if is_authenticated(&session).await {
        Redirect::to("/admin/dashboard").into_response()
    } else {
        let account_updated = query
            .get("account_updated")
            .is_some_and(|value| value == "1");
        Html(templates::login_page(None, account_updated)).into_response()
    };
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

#[derive(Debug, Deserialize)]
pub struct LoginForm {
    username: String,
    password: String,
}

pub async fn login_post(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<LoginForm>,
) -> Response {
    let account = match state.auth.account(&state.sessions).await {
        Ok(account) => account,
        Err(err) => return login_error(error_status(&err), &error_message(&err)),
    };
    match state
        .auth
        .verify(&account.credentials, form.username.trim(), form.password)
        .await
    {
        Ok(()) => {}
        Err(VerifyError::Invalid) => {
            return login_error(StatusCode::UNAUTHORIZED, "用户名或密码错误")
        }
        Err(VerifyError::Throttled) => {
            return login_error(StatusCode::UNAUTHORIZED, "登录失败次数过多，请稍后再试")
        }
        Err(VerifyError::Unavailable) => {
            return login_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "暂时无法验证密码，请稍后重试",
            )
        }
    }

    // 会话使用验证时的版本，防止凭据变更期间通过旧密码验证的登录获得新权限。
    if session.cycle_id().await.is_err()
        || session
            .insert(SESSION_VERSION_KEY, account.version)
            .await
            .is_err()
        || session
            .insert(SESSION_USER_KEY, account.credentials.username)
            .await
            .is_err()
    {
        return login_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "登录失败：无法创建会话，请稍后重试",
        );
    }
    Redirect::to("/admin/dashboard").into_response()
}

fn login_error(status: StatusCode, message: &str) -> Response {
    (status, Html(templates::login_page(Some(message), false))).into_response()
}

pub async fn logout(session: Session) -> Redirect {
    let _ = session.flush().await;
    Redirect::to("/admin/login")
}

// ============================================================================
// Pages
// ============================================================================

pub async fn dashboard(State(state): State<AppState>, session: Session) -> Response {
    render_page_with_actions(&state, &session, "dashboard", "数据统计", |core| {
        let storage = core.storage();
        let today =
            crate::stats::local_date(crate::stats::now_unix(), crate::stats::tz_offset_hours());
        let range = stats_api::default_range(today);
        let view = dashboard_templates::build_view(
            storage,
            &range,
            today,
            &crate::storage::EventFilter::default(),
        )?;
        Ok((
            dashboard_templates::actions(&view),
            dashboard_templates::dashboard_body(&view),
        ))
    })
    .await
}

pub async fn domains(State(state): State<AppState>, session: Session) -> Response {
    let public = state.public.clone();
    render_page(&state, &session, "domains", "域名池", move |core| {
        Ok(templates::domains_body(
            &build_domain_views(core.storage(), None)?,
            super::domain_access::cloudflare_available(core),
            &public.scheme,
            public.port,
        ))
    })
    .await
}

#[derive(Debug, Deserialize)]
pub struct UrlsQuery {
    pub category: Option<i64>,
}

pub async fn urls(
    State(state): State<AppState>,
    session: Session,
    Query(query): Query<UrlsQuery>,
) -> Response {
    let public = state.public.clone();
    render_page(&state, &session, "urls", "短链", move |core| {
        let storage = core.storage();
        let categories = build_category_views(storage)?;
        let urls = build_url_views(storage, &public, query.category)?;
        // (people today, people in the last 7 days) of each short link
        let visits: HashMap<i64, (i64, i64)> = storage
            .visit_stats(&DayRanges::now())?
            .by_url
            .into_iter()
            .map(|(id, s)| (id, (s.today.human, s.last_7_days.human)))
            .collect();
        Ok(templates::urls_body(
            &urls,
            &categories,
            query.category,
            &visits,
        ))
    })
    .await
}

/// `前缀.入口根域名` of every entry-pool domain, with whether it is pooled
fn entry_hosts(core: &Core) -> Result<Vec<(String, bool)>, AdminError> {
    Ok(core
        .storage()
        .list_domains_by_pool(DomainPool::Entry)?
        .into_iter()
        .filter_map(|d| {
            d.prefix
                .map(|p| (format!("{}.{}", p, d.root_domain), d.pooled))
        })
        .collect())
}

pub async fn url_new(State(state): State<AppState>, session: Session) -> Response {
    render_page(&state, &session, "urls", "新建短链", |core| {
        Ok(templates::url_form_body(
            None,
            &entry_hosts(core)?,
            &build_category_views(core.storage())?,
        ))
    })
    .await
}

pub async fn url_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Response {
    let public = state.public.clone();
    render_page(&state, &session, "urls", "编辑短链", move |core| {
        let url = build_url_view(core.storage(), &public, id)?;
        Ok(templates::url_form_body(
            Some(&url),
            &entry_hosts(core)?,
            &build_category_views(core.storage())?,
        ))
    })
    .await
}

/// `网址状态`：所有目标网址的检测结果，失败项在页面上高亮。
pub async fn targets(
    State(state): State<AppState>,
    session: Session,
    Query(query): Query<StatusQuery>,
) -> Response {
    render_page(&state, &session, "targets", "网址状态", move |core| {
        let rows = core.storage().target_rows()?;
        Ok(templates::targets_body(&rows, query.status.as_deref()))
    })
    .await
}

#[derive(Debug, Deserialize)]
pub struct StatusQuery {
    pub status: Option<String>,
}

/// Split a `Host` header into the host name and its port. `[::1]:3900` keeps its brackets.
fn split_host(raw: &str) -> (String, Option<u16>) {
    if raw.starts_with('[') {
        if let Some(end) = raw.find(']') {
            let host = &raw[..=end];
            let port = raw[end + 1..]
                .strip_prefix(':')
                .and_then(|p| p.parse().ok());
            return (host.to_string(), port);
        }
    }
    match raw.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => match port.parse() {
            Ok(p) => (host.to_string(), Some(p)),
            Err(_) => (raw.to_string(), None),
        },
        _ => (raw.to_string(), None),
    }
}

/// The address this site is reached at, as the page should show it: the request's `Host` and
/// protocol, with `TIAOTIAOMAO_PUBLIC_SCHEME` / `TIAOTIAOMAO_PUBLIC_PORT` (old `MULTIHOP_`
/// names still accepted) winning when set (the same settings the jump flow writes its links
/// with).
pub(super) fn public_origin(headers: &axum::http::HeaderMap) -> String {
    let raw = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|h| !h.is_empty());
    let (host, host_port) = match raw {
        Some(h) => split_host(h),
        None => ("localhost".to_string(), None),
    };
    let forwarded = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(|v| v.trim().to_ascii_lowercase());
    let scheme = match crate::env_compat::var("TIAOTIAOMAO_PUBLIC_SCHEME") {
        Some(v) if v.eq_ignore_ascii_case("http") => "http".to_string(),
        // empty, https, or an invalid value: https, as `PublicConfig::from_env` decides
        Some(_) => "https".to_string(),
        None => match forwarded.as_deref() {
            Some("http") => "http".to_string(),
            Some("https") => "https".to_string(),
            _ if host.contains("localhost") || host.contains("127.0.0.1") || host == "[::1]" => {
                "http".to_string()
            }
            _ => "https".to_string(),
        },
    };
    let port = crate::env_compat::var("TIAOTIAOMAO_PUBLIC_PORT")
        .filter(|v| !v.is_empty())
        .and_then(|v| v.parse::<u16>().ok())
        .or(host_port);
    match port {
        Some(p) => format!("{}://{}:{}", scheme, host, p),
        None => format!("{}://{}", scheme, host),
    }
}

pub async fn integrations(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    session: Session,
) -> Response {
    let origin = public_origin(&headers);
    render_page(&state, &session, "integrations", "MCP 管理", move |core| {
        Ok(api_templates::page_body(
            &core.storage().list_api_keys()?,
            &origin,
        ))
    })
    .await
}

/// `/admin/api`: the page for programs that call `/api/v1`. The address is the caller's own site,
/// the templates never carry a real key.
pub async fn api_docs_page(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    session: Session,
) -> Response {
    let origin = public_origin(&headers);
    render_page(&state, &session, "api-docs", "API 对接", move |core| {
        Ok(api_docs_templates::page_body(
            &core.storage().list_api_keys()?,
            &origin,
        ))
    })
    .await
}

pub async fn categories(State(state): State<AppState>, session: Session) -> Response {
    render_page(&state, &session, "categories", "分类", |core| {
        Ok(templates::categories_body(&build_category_views(
            core.storage(),
        )?))
    })
    .await
}

pub async fn category_detail(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Response {
    let public = state.public.clone();
    render_page(
        &state,
        &session,
        "categories",
        "分类下的短链",
        move |core| {
            let storage = core.storage();
            let category = build_category_views(storage)?
                .into_iter()
                .find(|c| c.id == id)
                .ok_or(AdminError::Storage(StorageError::CategoryNotFound(id)))?;
            let urls = build_url_views(storage, &public, Some(id))?;
            Ok(templates::category_detail_body(&category, &urls))
        },
    )
    .await
}

pub async fn switches(State(state): State<AppState>, session: Session) -> Response {
    render_page(&state, &session, "switches", "全局开关", |core| {
        Ok(templates::switches_body(
            &core.storage().get_switches()?,
            &core.storage().get_vpn_purchase_url()?,
        ))
    })
    .await
}

/// The settings card of a plugin page (status, one box per setting, save, test)
fn settings_html(core: &Core, plugin: &str) -> String {
    plugin_view::plugin_card(core, plugin)
        .map(|card| {
            let fields = plugin_view::build_fields(core.plugin_host().settings(), plugin);
            plugin_templates::settings_card(&card, &fields)
        })
        .unwrap_or_default()
}

pub async fn plugins(State(state): State<AppState>, session: Session) -> Response {
    render_page(&state, &session, "plugins", "插件管理", |core| {
        Ok(plugin_templates::plugins_body(&plugin_view::all_cards(
            core,
        )))
    })
    .await
}

pub async fn monitor(State(state): State<AppState>, session: Session) -> Response {
    let job: MonitorJob = state
        .monitor_job
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    render_page(&state, &session, "monitor", "拨测监测", move |core| {
        let storage = core.storage();
        let key_configured = core
            .plugin_host()
            .settings()
            .lookup(crate::runtime::ENV_BOCE_API_KEY)
            .is_some();
        Ok(format!(
            "{}{}",
            settings_html(core, "monitor"),
            templates::monitor_body(
                key_configured,
                &job,
                &build_domain_views(storage, None)?,
                &storage.recent_monitor_checks(100)?,
            )
        ))
    })
    .await
}

pub async fn cloudflare(State(state): State<AppState>, session: Session) -> Response {
    render_page(&state, &session, "cloudflare", "Cloudflare 插件", |core| {
        let mut overview = cloudflare_overview(core)?;
        overview.config.ready &= core.plugin_enabled(crate::runtime::PLUGIN_CLOUDFLARE);
        Ok(format!(
            "{}{}{}",
            settings_html(core, "cloudflare"),
            crate::admin::plugin_templates::flexible_notice(),
            templates::cloudflare_body(&overview.config, &overview.domains)
        ))
    })
    .await
}

pub async fn stats(
    State(state): State<AppState>,
    session: Session,
    Query(query): Query<UrlsQuery>,
) -> Response {
    let public = state.public.clone();
    render_page(&state, &session, "stats", "浏览统计", move |core| {
        let storage = core.storage();
        let categories = build_category_views(storage)?;
        let view = build_stats(storage, &public, query.category)?;
        Ok(stats_templates::stats_body(
            &view,
            &categories,
            query.category,
        ))
    })
    .await
}

// ============================================================================
// Static files (no CDN: the page script and style are part of the binary)
// ============================================================================

pub async fn static_tabler_css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        templates::TABLER_CSS,
    )
        .into_response()
}

pub async fn static_tabler_js() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        templates::TABLER_JS,
    )
        .into_response()
}

pub async fn static_css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        templates::ADMIN_CSS,
    )
        .into_response()
}

pub async fn static_js() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        templates::ADMIN_JS,
    )
        .into_response()
}

pub async fn static_chart_js() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        templates::CHART_JS,
    )
        .into_response()
}
