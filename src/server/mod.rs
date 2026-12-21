//! HTTP side of a visit. Every request that is not under `/admin` ends up here and is judged
//! by its Host header (all domains point at this one server):
//!
//! - `前缀.入口域名/短码` at a pooled entry host runs the jump engine, plans the whole chain with
//!   the page layer, and redirects to the first hop (or straight to the target when every layer
//!   was skipped).
//! - `/_hop/<token>/<n>` 执行本次访问的第 n 跳，末跳可用 POST 选线或确认提醒。
//! - Everything else gets a Chinese page with the right status, never an empty 404.
//!
//! Behaviour is described in `docs/spec.md` and `docs/architecture.md`.

mod board;
mod bot_detect;
pub(crate) mod domain_check;
mod geo;
mod html;
pub(crate) mod ip_store;
mod selection;
pub(crate) mod ua_info;
mod visitor;
mod visits;

#[cfg(test)]
mod tests;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use rand::rngs::StdRng;
use rand::SeedableRng;
use tokio::sync::Mutex;
use tower_http::trace::TraceLayer;

use crate::admin::handlers::AppState;
use crate::admin::AdminAuth;
use crate::core::{GlobalSwitches, JumpEngine, JumpResult};
use crate::page::{PageAction, PageLayer};
use crate::runtime::SharedCore;
use crate::stats::DayRanges;
use crate::storage::{DomainPool, Storage, VisitRecord};

use html::{error_page, is_web_url, nested_page, stay_page, StayKind};
use selection::{BoardPlan, Step};
use visits::{Hop, HopAction, StayProgress, VisitStore};

/// Path prefix of the hops of a planned visit
const HOP_PREFIX: &str = "_hop";

/// How hop URLs are written: the scheme and port the visitor reaches this server on
#[derive(Debug, Clone)]
pub struct PublicConfig {
    pub scheme: String,
    pub port: Option<u16>,
}

impl PublicConfig {
    /// `TIAOTIAOMAO_PUBLIC_SCHEME` (`https` by default) and `TIAOTIAOMAO_PUBLIC_PORT` (none
    /// by default, so the scheme's standard port), with the old `MULTIHOP_` names still read
    /// as a fallback
    pub fn from_env() -> Self {
        let scheme = match crate::env_compat::var("TIAOTIAOMAO_PUBLIC_SCHEME") {
            Some(v) if v.eq_ignore_ascii_case("http") => "http".to_string(),
            Some(v) if v.is_empty() || v.eq_ignore_ascii_case("https") => "https".to_string(),
            Some(v) => {
                tracing::warn!(
                    "TIAOTIAOMAO_PUBLIC_SCHEME 的值 {:?} 无效，只能是 http 或 https，已改用 https",
                    v
                );
                "https".to_string()
            }
            None => "https".to_string(),
        };
        let port = match crate::env_compat::var("TIAOTIAOMAO_PUBLIC_PORT") {
            Some(v) if !v.is_empty() => match v.parse::<u16>() {
                Ok(p) => Some(p),
                Err(_) => {
                    tracing::warn!("TIAOTIAOMAO_PUBLIC_PORT 的值 {:?} 无效，已忽略", v);
                    None
                }
            },
            _ => None,
        };
        Self { scheme, port }
    }

    /// The address a visitor opens for a short link: `协议://前缀.入口域名[:端口]/短码`. The
    /// admin shows this address, so it has to be written the way `entry_visit` reads it.
    pub fn entry_url(&self, entry_host: &str, short_code: &str) -> String {
        self.url(entry_host, short_code)
    }

    fn hop_url(&self, hostname: &str, token: &str, index: usize) -> String {
        self.url(hostname, format_args!("{HOP_PREFIX}/{token}/{index}"))
    }

    fn url(&self, hostname: &str, path: impl std::fmt::Display) -> String {
        let scheme = self.scheme.as_str();
        match (scheme, self.port) {
            ("https", Some(443)) | ("http", Some(80)) | (_, None) => {
                format!("{scheme}://{hostname}/{path}")
            }
            (_, Some(port)) => format!("{scheme}://{hostname}:{port}/{path}"),
        }
    }
}

impl Default for PublicConfig {
    fn default() -> Self {
        Self {
            scheme: "https".to_string(),
            port: None,
        }
    }
}

/// State of the public (non-admin) side
#[derive(Clone)]
pub struct PublicState {
    pub storage: Arc<Mutex<Storage>>,
    pub visits: Arc<VisitStore>,
    pub config: Arc<PublicConfig>,
}

/// The whole HTTP application: the admin under `/admin`, the jump flow for everything else.
///
/// `storage` is the jump flow's own connection. The admin works through `core`, the same core
/// (and so the same plugin instances) the plugin timers of `runtime.rs` use. Both connections
/// point at one database file, and `sessions` is the admin login session store on that same file.
pub fn build_app(
    storage: Arc<Mutex<Storage>>,
    core: SharedCore,
    auth: AdminAuth,
    config: PublicConfig,
    sessions: crate::admin::SqliteSessionStore,
) -> Router {
    let config = Arc::new(config);
    let admin =
        crate::admin::create_admin_router(AppState::new(core, auth, config.clone(), sessions));
    let public = public_router(PublicState {
        storage,
        visits: Arc::new(VisitStore::new()),
        config,
    });
    admin.fallback_service(public)
}

pub fn public_router(state: PublicState) -> Router {
    visitor::sources();
    Router::new()
        .fallback(public_handler)
        .with_state(state)
        .layer(TraceLayer::new_for_http())
}

/// What a request gets back
#[derive(Debug)]
enum Reply {
    Redirect(String),
    Html(StatusCode, String),
}

impl Reply {
    fn error(status: StatusCode, title: &str, message: &str) -> Self {
        Reply::Html(status, error_page(title, message))
    }

    fn not_found() -> Self {
        Self::error(
            StatusCode::NOT_FOUND,
            "页面不存在",
            "没有找到你要访问的页面，请检查地址是否正确。",
        )
    }
}

impl IntoResponse for Reply {
    fn into_response(self) -> Response {
        let mut response = match self {
            Reply::Redirect(url) => match HeaderValue::from_bytes(url.as_bytes()) {
                Ok(location) => {
                    let mut r = StatusCode::FOUND.into_response();
                    r.headers_mut().insert(header::LOCATION, location);
                    r
                }
                Err(_) => (
                    StatusCode::BAD_GATEWAY,
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    error_page("目标链接无效", "跳转地址不合法，请联系管理员。"),
                )
                    .into_response(),
            },
            Reply::Html(status, body) => (
                status,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                body,
            )
                .into_response(),
        };
        // every visit draws its chain anew, so nothing here may be cached
        let headers = response.headers_mut();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        response
    }
}

/// Host of the request without port, lower case, without a trailing dot
fn request_host(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    let raw = match headers.get(header::HOST) {
        Some(value) => value.to_str().ok()?.to_string(),
        None => uri.authority()?.as_str().to_string(),
    };
    let raw = raw.trim();
    let host = match raw.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => raw,
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

async fn public_handler(
    State(state): State<PublicState>,
    peer: Option<ConnectInfo<SocketAddr>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let segments: Vec<&str> = uri.path().split('/').filter(|s| !s.is_empty()).collect();
    let submit = method == Method::POST
        && matches!(
            segments.as_slice(),
            [HOP_PREFIX, _, _, "continue"] | [HOP_PREFIX, _, _, "pick" | "continue", _]
        );
    if method != Method::GET && method != Method::HEAD && !submit {
        return Reply::error(
            StatusCode::METHOD_NOT_ALLOWED,
            "不支持的请求方式",
            "这个地址只能用浏览器直接打开。",
        )
        .into_response();
    }
    let Some(host) = request_host(&headers, &uri) else {
        return Reply::error(
            StatusCode::BAD_REQUEST,
            "请求无效",
            "请求里没有域名，无法判断要打开哪条链接。",
        )
        .into_response();
    };

    if let Some(response) = domain_check::respond(&host, uri.path()) {
        return response;
    }

    let reply = match segments.as_slice() {
        [HOP_PREFIX, token, index] => hop_visit(&state, &host, token, index, Step::Show).await,
        [HOP_PREFIX, token, index, "continue"] if submit => {
            hop_visit(&state, &host, token, index, Step::Confirm).await
        }
        [HOP_PREFIX, token, index, "pick", key] if submit => {
            hop_visit(&state, &host, token, index, Step::Pick(key)).await
        }
        [HOP_PREFIX, token, index, "continue", key] if submit => {
            hop_visit(&state, &host, token, index, Step::ConfirmPick(key)).await
        }
        [code] => entry_request(&state, &host, code, &headers, peer.map(|c| c.0)).await,
        _ => not_found_for(&state, &host).await,
    };
    let mut response = reply.into_response();
    if submit {
        response.headers_mut().insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
    }
    response
}

/// 一次入口请求需要先读出来的东西。读到之后就把存储锁放掉，检测网络时不占着它。
struct EntrySnapshot {
    url: crate::storage::UrlRecord,
    entry_host: String,
    targets: Vec<crate::storage::TargetRecord>,
    switches: GlobalSwitches,
    entry_root: String,
}

fn load_entry(
    storage: &crate::storage::Storage,
    host: &str,
    code: &str,
) -> Result<EntrySnapshot, Reply> {
    if !is_pooled_entry_host(storage, host) {
        return Err(host_not_in_pool());
    }
    let url = match storage.get_url_by_entry_and_code(host, code) {
        Ok(url) => url,
        Err(_) => {
            return Err(Reply::error(
                StatusCode::NOT_FOUND,
                "链接不存在",
                "这条短链不存在或已经被删除，请检查地址是否正确。",
            ))
        }
    };
    let switches = match storage.get_switches() {
        Ok(s) => GlobalSwitches {
            scheduling_enabled: s.dispatch,
            transit_page_enabled: s.transit_page,
            exit_page_enabled: s.exit_page,
        },
        Err(e) => {
            tracing::error!("读取全局开关失败：{}", e);
            return Err(internal_error());
        }
    };
    let targets = storage.list_targets(url.id.unwrap_or(0)).map_err(|e| {
        tracing::error!("读取目标线路失败：{}", e);
        internal_error()
    })?;
    // the host is `前缀.根域名`; statistics are kept per root domain
    let entry_root = match host.split_once('.') {
        Some((_, root)) => root.to_string(),
        None => {
            tracing::error!("无法从 host {} 提取入口域名", host);
            return Err(internal_error());
        }
    };
    Ok(EntrySnapshot {
        url,
        entry_host: host.to_string(),
        targets,
        switches,
        entry_root,
    })
}

/// 入口解析一次访客。发布页只规划到实际落点，目标由同一次访问稍后选定。
async fn entry_request(
    state: &PublicState,
    host: &str,
    code: &str,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
) -> Reply {
    use crate::storage::TargetMode;
    let mut snapshot = {
        let storage = state.storage.lock().await;
        match load_entry(&storage, host, code) {
            Ok(snapshot) => snapshot,
            Err(reply) => return reply,
        }
    };
    let visitor = visitor::resolve(headers, peer);
    let user_agent = headers
        .get(header::USER_AGENT)
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());
    let mut rng = StdRng::from_entropy();
    let url_id = snapshot.url.id.unwrap_or_default();
    let target = match snapshot.url.target_mode {
        TargetMode::Single => {
            let Some(t) = snapshot.targets.iter().find(|t| t.enabled) else {
                return selection::missing_line();
            };
            Some((&t.link, t.vpn_required))
        }
        TargetMode::Auto => {
            snapshot.targets = match selection::refresh(state, url_id, &snapshot.targets).await {
                Ok(rows) => rows,
                Err(reply) => return reply,
            };
            selection::ordered(&snapshot.targets)
                .find(|(_, c)| c.status.as_ref().is_some_and(|s| s.status.usable()))
                .map(|(t, c)| (&c.link, t.vpn_required))
        }
        TargetMode::Board => None,
    };
    let hit = EntryHit {
        url_id,
        entry_root: snapshot.entry_root.clone(),
    };
    let (link, warn) = match target {
        Some((link, vpn)) => (
            selection::destination(&snapshot.url, link, &mut rng),
            vpn && visitor.mainland,
        ),
        None => {
            let board = BoardPlan::new(&snapshot, hit, visitor, user_agent, &mut rng);
            return plan_jump(state, &snapshot, "", false, Some(board), &mut rng).await;
        }
    };
    let reply = plan_jump(state, &snapshot, &link, warn, None, &mut rng).await;
    if matches!(reply, Reply::Redirect(_) | Reply::Html(StatusCode::OK, _)) {
        let mut storage = state.storage.lock().await;
        count_visit(
            &mut storage,
            &hit,
            user_agent.as_deref(),
            visitor.ip,
            &DayRanges::now(),
        );
    }
    reply
}

/// 两种末跳共用一次抽取，发布页替换掉最后的外部跳转动作。
async fn plan_jump(
    state: &PublicState,
    snapshot: &EntrySnapshot,
    target_link: &str,
    warn: bool,
    board: Option<BoardPlan>,
    rng: &mut StdRng,
) -> Reply {
    if board.is_none() && !is_web_url(target_link) {
        return invalid_target();
    }
    let storage = state.storage.lock().await;
    let results = match JumpEngine::new().execute_with_target(
        &snapshot.url,
        target_link,
        &storage,
        rng,
        snapshot.switches,
    ) {
        Ok(results) => results,
        Err(e) => {
            tracing::error!("跳转引擎执行失败：{}", e);
            return internal_error();
        }
    };
    drop(storage);
    let mut hostnames: Vec<&str> = results
        .iter()
        .filter_map(|r| match r {
            JumpResult::Continue { hostname, .. } => Some(hostname.as_str()),
            JumpResult::OpenTarget { .. } => None,
        })
        .collect();
    let at_entry = hostnames.is_empty();
    if at_entry {
        if !warn && board.is_none() {
            return Reply::Redirect(target_link.to_string());
        }
        hostnames.push(&snapshot.entry_host);
    }
    let token = VisitStore::new_token(rng);
    let actions =
        PageLayer::new().plan_actions(&results, snapshot.url.exit_mode, &|index, hostname| {
            state.config.hop_url(hostname, &token, index)
        });
    if hostnames.len() != actions.len() {
        return internal_error();
    }
    let first_url = state.config.hop_url(hostnames[0], &token, 0);
    let mut hops: Vec<Hop> = hostnames
        .into_iter()
        .zip(actions)
        .map(|(hostname, action)| Hop::new(hostname.to_owned(), HopAction::Page(action)))
        .collect();
    let Some(last) = hops.last_mut() else {
        return internal_error();
    };
    let nested = matches!(
        last.action,
        HopAction::Page(PageAction::ShowExitThenNest { .. } | PageAction::NestImmediate { .. })
    );
    if let Some(mut board) = board {
        board.nested = nested;
        board.attach(&mut hops, &token, &state.config);
    } else if warn {
        last.action = HopAction::Page(PageAction::VpnWarning {
            target_url: target_link.to_string(),
            nested,
            board_url: None,
        });
    }
    if !state.visits.insert(token.clone(), hops) {
        return Reply::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "访问人数过多",
            "现在的访问量太大，请稍后再试。",
        );
    }
    if at_entry {
        hop_visit(state, &snapshot.entry_host, &token, "0", Step::Show).await
    } else {
        Reply::Redirect(first_url)
    }
}

/// 只计一次有效入口，后续跳和确认请求都不重复计数。
struct EntryHit {
    url_id: i64,
    /// Root domain of the entry host (`前缀.根域名`)
    entry_root: String,
}

/// Count one valid entry visit. The visit is already answered, so a failure here is logged and
/// dropped: statistics must never stand between a visitor and the target.
fn count_visit(
    storage: &mut Storage,
    hit: &EntryHit,
    user_agent: Option<&str>,
    address: Option<std::net::IpAddr>,
    ranges: &DayRanges,
) {
    let kind = bot_detect::classify(user_agent);
    // only people are tracked as visitors
    let visitor = if kind == crate::storage::VisitKind::Human {
        match storage.visitor_salt(ranges) {
            Ok(salt) => Some(visitor::visitor_id(
                &salt,
                address,
                user_agent.unwrap_or(""),
            )),
            Err(e) => {
                tracing::error!("读取访客盐失败，这次访问只计数、不记访客：{}", e);
                None
            }
        }
    } else {
        None
    };
    let now = crate::stats::now_unix();
    // the address is kept under MULTIHOP_STORE_IP (masked by default); the visitor hash above is
    // made from the real address either way
    let stored_ip = ip_store::stored(address, ip_store::mode());
    let record = VisitRecord {
        url_id: hit.url_id,
        entry_root: &hit.entry_root,
        day: &ranges.today,
        kind,
        visitor: visitor.as_deref(),
        hour: crate::stats::local_hour(now, crate::stats::tz_offset_hours()),
        at: now,
        ip: stored_ip.as_deref(),
        user_agent: user_agent.unwrap_or(""),
    };
    if let Err(e) = storage.record_visit(&record) {
        tracing::error!("记录浏览统计失败（跳转不受影响）：{}", e);
    }
}

/// A path that is neither a short code nor a hop. Entry hosts and unknown hosts say so
/// differently, so an operator can tell a typo from a domain that is not set up.
async fn not_found_for(state: &PublicState, host: &str) -> Reply {
    let storage = state.storage.lock().await;
    if is_pooled_entry_host(&storage, host) {
        Reply::not_found()
    } else {
        host_not_in_pool()
    }
}

fn host_not_in_pool() -> Reply {
    Reply::error(
        StatusCode::NOT_FOUND,
        "域名未接入",
        "这个域名不在本服务的域名池里，或者还没有完成接入。",
    )
}

/// `前缀.根域名` where the root domain is a pooled entry domain and the prefix is the one its
/// operator set. Entry domains stay valid whatever colour they have: the dispatch switch only
/// governs drawing, and an entry is chosen, not drawn.
fn is_pooled_entry_host(storage: &Storage, host: &str) -> bool {
    let Some((prefix, root)) = host.split_once('.') else {
        return false;
    };
    match storage.get_domain(root) {
        Ok(record) => {
            record.pool == DomainPool::Entry
                && record.pooled
                && record
                    .prefix
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        }
        Err(_) => false,
    }
}

fn internal_error() -> Reply {
    Reply::error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "服务出错了",
        "跳转没有完成，请稍后重试。",
    )
}

/// One hop of a planned visit: `/_hop/<token>/<n>` at the hostname planned for hop `n`
async fn hop_visit(
    state: &PublicState,
    host: &str,
    token: &str,
    index: &str,
    step: Step<'_>,
) -> Reply {
    let expired = || {
        Reply::error(
            StatusCode::NOT_FOUND,
            "访问已过期",
            "这次跳转已经失效，请重新打开最初的短链。",
        )
    };
    let Ok(index) = index.parse::<usize>() else {
        return Reply::not_found();
    };
    let Some(hop) = state.visits.hop(token, index) else {
        return expired();
    };
    // a hop only answers on the hostname that was drawn for it
    if hop.hostname != host {
        return host_not_in_pool();
    }
    let path = format!("/{HOP_PREFIX}/{token}/{index}");
    match hop.action {
        HopAction::Board(board) => board.respond(state, &path, step).await,
        HopAction::Page(action) => match step {
            Step::Show | Step::Confirm => {
                serve_page(
                    state,
                    action,
                    hop.progress,
                    &format!("{path}/continue"),
                    matches!(step, Step::Confirm),
                )
                .await
            }
            _ => Reply::not_found(),
        },
    }
}

async fn serve_page(
    state: &PublicState,
    action: PageAction,
    progress: StayProgress,
    confirm_path: &str,
    confirm: bool,
) -> Reply {
    match action {
        PageAction::VpnWarning {
            target_url,
            nested,
            board_url,
        } => {
            if !is_web_url(&target_url) {
                return invalid_target();
            }
            if confirm {
                return if nested {
                    Reply::Html(StatusCode::OK, nested_page(&target_url))
                } else {
                    Reply::Redirect(target_url)
                };
            }
            let Ok(url) = reqwest::Url::parse(&target_url) else {
                return invalid_target();
            };
            let Some(domain) = url.host_str() else {
                return invalid_target();
            };

            let purchase = match state.storage.lock().await.get_vpn_purchase_url() {
                Ok(url) => Some(url).filter(|url| crate::admin::valid_vpn_purchase_url(url)),
                Err(e) => {
                    tracing::warn!("读取 VPN 购买链接失败，隐藏购买按钮：{}", e);
                    None
                }
            };
            Reply::Html(
                StatusCode::OK,
                html::vpn_warning(
                    domain,
                    confirm_path,
                    board_url.as_deref(),
                    purchase.as_deref(),
                ),
            )
        }
        _ if confirm => Reply::not_found(),
        PageAction::ShowTransit { next_url, .. } => Reply::Html(
            StatusCode::OK,
            stay_page(StayKind::Transit, &next_url, progress),
        ),
        PageAction::ShowExitThenJump { target_url, .. } => {
            if !is_web_url(&target_url) {
                return invalid_target();
            }
            Reply::Html(
                StatusCode::OK,
                stay_page(StayKind::Exit, &target_url, progress),
            )
        }
        PageAction::ShowExitThenNest { target_url, .. } => {
            if !is_web_url(&target_url) {
                return invalid_target();
            }
            Reply::Html(
                StatusCode::OK,
                stay_page(StayKind::Nested, &target_url, progress),
            )
        }
        PageAction::Redirect { next_url } => Reply::Redirect(next_url),
        PageAction::NestImmediate { target_url, .. } => {
            if !is_web_url(&target_url) {
                return invalid_target();
            }
            Reply::Html(StatusCode::OK, nested_page(&target_url))
        }
    }
}

fn invalid_target() -> Reply {
    Reply::error(
        StatusCode::BAD_GATEWAY,
        "目标链接无效",
        "这条短链的目标不是有效的网页地址，请联系管理员。",
    )
}
