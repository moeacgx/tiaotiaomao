use axum::{
    routing::{delete, get, post, put},
    Router,
};
use time::Duration as SignedDuration;
use tower_http::trace::TraceLayer;
use tower_sessions::{Expiry, SessionManagerLayer};

use super::handlers::{self, AppState};
use super::{
    account, api_docs, api_urls, api_v1, domain_access, key_api, mcp_http, pages, plugin_api,
    plugins, stats, stats_api, targets_api, update_api, url_batch,
};

/// 登录后多久不活动就过期，默认七天
pub const DEFAULT_SESSION_HOURS: u64 = 168;

/// 会话有效期（小时）：`TIAOTIAOMAO_SESSION_HOURS`，旧名 `MULTIHOP_SESSION_HOURS` 仍然有效。
/// 没设、写错或写成 0 时用默认的七天。
pub fn session_hours() -> u64 {
    crate::env_compat::var("TIAOTIAOMAO_SESSION_HOURS")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|hours| *hours > 0)
        .unwrap_or(DEFAULT_SESSION_HOURS)
}

pub fn create_admin_router(state: AppState) -> Router {
    // 会话存在程序自己的库里：服务重启后同一张 cookie 仍然有效
    let session_store = state.sessions.clone();

    // Read secure cookie setting from environment (default true)
    let secure_cookie = std::env::var("ADMIN_COOKIE_SECURE")
        .ok()
        .and_then(|v| v.parse::<bool>().ok())
        .unwrap_or(true);

    let hours = session_hours();
    let session_layer = SessionManagerLayer::new(session_store)
        .with_secure(secure_cookie)
        .with_same_site(tower_sessions::cookie::SameSite::Lax)
        .with_path("/admin")
        .with_expiry(Expiry::OnInactivity(SignedDuration::hours(
            hours.min(i64::MAX as u64 / 3600) as i64,
        )));

    Router::new()
        // Entry: the overview when logged in, the login page otherwise
        .route("/admin", get(pages::admin_root))
        .route("/admin/", get(pages::admin_root))
        // Login and logout
        .route(
            "/admin/login",
            get(pages::login_page).post(pages::login_post),
        )
        .route("/admin/logout", post(pages::logout))
        // Static files (no external CDN)
        .route("/admin/static/tabler.css", get(pages::static_tabler_css))
        .route("/admin/static/tabler.js", get(pages::static_tabler_js))
        .route("/admin/static/admin.css", get(pages::static_css))
        .route("/admin/static/admin.js", get(pages::static_js))
        .route("/admin/static/chart.js", get(pages::static_chart_js))
        .route("/admin/static/qrcode.js", get(pages::static_qrcode_js))
        .route("/admin/static/logo.png", get(pages::static_logo))
        // Pages
        .route("/admin/dashboard", get(pages::dashboard))
        .route("/admin/domains", get(pages::domains))
        .route("/admin/urls", get(pages::urls))
        .route("/admin/urls/new", get(pages::url_new))
        .route("/admin/urls/:id/edit", get(pages::url_edit))
        .route("/admin/targets", get(pages::targets))
        .route("/admin/categories", get(pages::categories))
        .route("/admin/categories/:id", get(pages::category_detail))
        .route("/admin/switches", get(pages::switches))
        .route("/admin/monitor", get(pages::monitor))
        .route("/admin/cloudflare", get(pages::cloudflare))
        .route("/admin/account", get(account::page))
        .route(
            "/admin/api/account/username",
            put(account::change_username).post(account::reject_form),
        )
        .route(
            "/admin/api/account/password",
            put(account::change_password).post(account::reject_form),
        )
        .route("/admin/api-mcp", get(pages::integrations))
        .route("/admin/api", get(pages::integrations))
        .route("/admin/integrations", get(pages::integrations))
        // Domain pools
        .route(
            "/admin/api/domains",
            get(handlers::list_domains)
                .post(handlers::add_domain)
                .delete(handlers::delete_domains),
        )
        .route(
            "/admin/api/domains/batch",
            post(handlers::batch_add_domains),
        )
        .route("/admin/api/domains/:domain", put(handlers::update_domain))
        .route(
            "/admin/api/domains/:domain/access",
            post(domain_access::verify_domain),
        )
        // URLs
        .route(
            "/admin/api/urls",
            get(handlers::list_urls).post(handlers::create_url),
        )
        .route("/admin/api/urls/batch/preview", post(url_batch::preview))
        .route("/admin/api/urls/batch/apply", post(url_batch::apply))
        .route(
            "/admin/api/urls/:id",
            get(handlers::get_url)
                .put(handlers::update_url)
                .delete(handlers::delete_url),
        )
        .route(
            "/admin/api/urls/:id/categories",
            get(handlers::get_url_categories).post(handlers::add_url_to_category),
        )
        .route(
            "/admin/api/urls/:id/categories/:category_id",
            delete(handlers::remove_url_from_category),
        )
        // 目标网址的检测结果
        .route("/admin/api/targets/status", get(targets_api::list_status))
        .route("/admin/api/targets/check-all", post(targets_api::check_all))
        .route("/admin/api/targets/:id/check", post(targets_api::check_one))
        // Categories
        .route(
            "/admin/api/categories",
            get(handlers::list_categories).post(handlers::create_category),
        )
        .route(
            "/admin/api/categories/:id",
            put(handlers::update_category).delete(handlers::delete_category),
        )
        .route(
            "/admin/api/categories/:id/urls",
            get(handlers::get_category_urls),
        )
        // Global switches
        .route(
            "/admin/api/switches",
            get(handlers::get_switches).put(handlers::update_switches),
        )
        // Monitor plugin
        .route("/admin/api/plugins/monitor", get(plugins::monitor_status))
        .route(
            "/admin/api/plugins/monitor/results",
            get(plugins::monitor_results),
        )
        .route("/admin/api/plugins/monitor/run", post(plugins::run_monitor))
        // Cloudflare plugin
        .route(
            "/admin/api/plugins/cloudflare",
            get(plugins::cloudflare_status),
        )
        .route(
            "/admin/api/plugins/cloudflare/add",
            post(plugins::cloudflare_add),
        )
        .route(
            "/admin/api/plugins/cloudflare/domains/:domain/ssl-flexible",
            post(plugins::cloudflare_ssl_flexible),
        )
        // Plugin management
        .route("/admin/plugins", get(pages::plugins))
        .route("/admin/api/plugins", get(plugin_api::list_plugins))
        .route(
            "/admin/api/plugins/:plugin/enabled",
            put(plugin_api::set_plugin_enabled),
        )
        .route(
            "/admin/api/plugins/:plugin/settings",
            get(plugin_api::get_plugin_settings).put(plugin_api::save_plugin_settings),
        )
        .route(
            "/admin/api/plugins/:plugin/settings/:key",
            delete(plugin_api::clear_plugin_setting),
        )
        .route(
            "/admin/api/plugins/cloudflare/verify",
            post(plugin_api::verify_cloudflare),
        )
        .route(
            "/admin/api/plugins/cloudflare/detect-source-ip",
            post(plugin_api::detect_source_ip),
        )
        // Visit statistics
        .route("/admin/stats", get(pages::stats))
        .route("/admin/api/stats/entries", get(stats::get_stats_by_entry))
        .route("/admin/api/stats/urls", get(stats::get_stats_by_url))
        // Data dashboard (the admin home page)
        .route("/admin/api/stats/overview", get(stats_api::get_overview))
        .route("/admin/api/stats/hourly", get(stats_api::get_hourly))
        .route("/admin/api/stats/daily", get(stats_api::get_daily))
        .route("/admin/api/stats/detail", get(stats_api::get_detail))
        .route("/admin/api/stats/visitors", get(stats_api::get_visitors))
        // API keys (managed by the logged-in admin)
        .route(
            "/admin/api/keys",
            get(key_api::list_keys).post(key_api::create_key),
        )
        .route(
            "/admin/api/keys/:id",
            delete(key_api::delete_key).patch(key_api::update_key),
        )
        .route("/admin/api/keys/:id/disabled", put(key_api::set_disabled))
        // Call log of the public API and the remote MCP (metadata only)
        .route("/admin/api/calls", get(key_api::list_calls))
        // Built-in update (checks GitHub only when asked)
        .route("/admin/api/update/check", get(update_api::check_update))
        .route("/admin/api/update/apply", post(update_api::apply_update))
        .with_state(state.clone())
        .merge(api_v1_router(state.clone()))
        .merge(mcp_router(state))
        .layer(session_layer)
        .layer(TraceLayer::new_for_http())
}

/// The routes of `/api/v1`, behind the gate: the key check, the request-id replay rule and the
/// call log. The remote MCP makes its tool calls through this same router. `openapi.json` is the
/// one public route: it holds descriptions only, so it is merged in without the gate.
pub(super) fn api_v1_router(state: AppState) -> Router {
    let open = Router::new().route("/api/v1/openapi.json", get(api_docs::openapi));
    let gated = Router::new()
        .route("/api/v1/context", get(api_urls::context))
        .route(
            "/api/v1/urls",
            get(api_urls::list_urls).post(api_urls::create_url),
        )
        .route(
            "/api/v1/urls/:id",
            get(api_urls::get_url)
                .patch(api_urls::patch_url)
                .delete(api_urls::delete_url),
        )
        .route("/api/v1/urls/:id/rotate", post(api_urls::rotate_url))
        .route("/api/v1/urls/:id/stats", get(api_urls::url_stats))
        .route("/api/v1/domains", get(api_urls::list_domains))
        .route("/api/v1/*rest", axum::routing::any(api_urls::unknown))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            api_v1::gate,
        ));
    open.merge(gated).with_state(state)
}

/// `POST /mcp`: the remote MCP server (Streamable HTTP)
pub(super) fn mcp_router(state: AppState) -> Router {
    Router::new()
        .route("/mcp", post(mcp_http::post).get(mcp_http::not_allowed))
        .with_state(state)
}
