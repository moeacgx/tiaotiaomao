//! Shared state, request extractors and the JSON API of the admin backend.
//! The Cloudflare and monitor endpoints are in `plugins.rs`, the pages in `pages.rs`.

use axum::{
    async_trait,
    extract::{FromRequest, FromRequestParts, Path, Query, Request, State},
    http::request::Parts,
    Json,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tower_sessions::Session;

use crate::admin::validate;
use crate::admin::{storage_error_message, AdminAuth, AdminError};
use crate::core::Core;
use crate::runtime::SharedCore;
use crate::server::PublicConfig;
use crate::storage::{
    CategoryRecord, DomainPool, ExitMode, PageOverride, RootDomainRecord, Storage, SwitchesRecord,
    UrlRecord,
};

use super::plugins::MonitorJob;

/// Shared application state
#[derive(Clone)]
pub struct AppState {
    /// The core with its storage and plugin host, shared with the plugin timers of
    /// `runtime.rs`. It is a blocking mutex: handlers reach it only through `with_core`, which
    /// runs on a blocking thread, so a slow plugin call never stalls the async workers and the
    /// lock is never held across an await.
    pub core: SharedCore,
    pub auth: AdminAuth,
    /// How public addresses are written (scheme and port), the same setting the jump flow uses
    pub public: Arc<PublicConfig>,
    pub monitor_job: Arc<std::sync::Mutex<MonitorJob>>,
    pub(super) domain_probe: super::domain_access::DomainProbe,
    /// Refuse to start a check while `BOCE_API_KEY` is unset. Tests with a mock vendor turn it off.
    pub require_boce_key: bool,
    /// Cloudflare 设置页用来查询服务器公网出口的独立客户端。
    pub(super) source_ip_detector: crate::plugins::cloudflare::SourceIpDetector,
    /// The built-in update: where releases come from, which file is replaced
    pub update: Arc<crate::update::Updater>,
    /// 后台登录会话的存储；正式运行时落在程序自己的库文件里，重启不掉线
    pub sessions: crate::admin::SqliteSessionStore,
}

impl AppState {
    pub fn new(
        core: SharedCore,
        auth: AdminAuth,
        public: Arc<PublicConfig>,
        sessions: crate::admin::SqliteSessionStore,
    ) -> Self {
        Self {
            core,
            auth,
            public,
            monitor_job: Arc::new(std::sync::Mutex::new(MonitorJob::default())),
            domain_probe: super::domain_access::DomainProbe::default(),
            require_boce_key: true,
            source_ip_detector: crate::plugins::cloudflare::SourceIpDetector::new(),
            update: Arc::new(crate::update::Updater::from_env()),
            sessions,
        }
    }

    /// Tests swap in an updater that reads a local fake release and replaces a temp file
    #[cfg(test)]
    pub fn with_updater(mut self, updater: crate::update::Updater) -> Self {
        self.update = Arc::new(updater);
        self
    }

    /// Run `work` with the core locked, on a blocking thread
    pub async fn with_core<T, F>(&self, work: F) -> Result<T, AdminError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Core) -> Result<T, AdminError> + Send + 'static,
    {
        let core = self.core.clone();
        tokio::task::spawn_blocking(move || work(&mut crate::runtime::lock(&core)))
            .await
            .map_err(|_| AdminError::Conflict("操作异常中断，请刷新页面确认结果".to_string()))?
    }

    /// Tests use a mock monitor vendor, so they do not need the real API key
    #[cfg(test)]
    pub fn without_boce_key_check(mut self) -> Self {
        self.require_boce_key = false;
        self
    }
}

pub const SESSION_USER_KEY: &str = "user";

/// Whether the session belongs to a logged-in admin
pub async fn is_authenticated(session: &Session) -> bool {
    matches!(session.get::<String>(SESSION_USER_KEY).await, Ok(Some(_)))
}

/// Check if user is authenticated from session
pub async fn require_auth(session: &Session) -> Result<(), AdminError> {
    if is_authenticated(session).await {
        Ok(())
    } else {
        Err(AdminError::Auth("请先登录".to_string()))
    }
}

/// Extractor that rejects the request with 401 before the body is read when nobody is logged in
pub struct Authed;

#[async_trait]
impl<S: Send + Sync> FromRequestParts<S> for Authed {
    type Rejection = AdminError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let session = Session::from_request_parts(parts, state)
            .await
            .map_err(|_| AdminError::Auth("会话不可用，请重新登录".to_string()))?;
        require_auth(&session).await?;
        Ok(Authed)
    }
}

/// JSON body extractor whose rejection is a Chinese JSON error
pub struct ApiJson<T>(pub T);

#[async_trait]
impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = AdminError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(ApiJson(value)),
            Err(_) => Err(AdminError::InvalidInput(
                "请求内容格式不正确，请检查填写的各项".to_string(),
            )),
        }
    }
}

// ============================================================================
// Domain pools
// ============================================================================

/// A root domain as the admin sees it: the pool record plus monitor and Cloudflare state
#[derive(Debug, Serialize)]
pub struct DomainView {
    pub root_domain: String,
    pub pool: String,
    pub prefix: Option<String>,
    pub note: Option<String>,
    pub color: Option<String>,
    pub reason: Option<String>,
    pub pooled: bool,
    /// Unix seconds of the last monitor check
    pub last_checked: Option<i64>,
    /// Status code of the last Cloudflare add attempt
    pub cloudflare_status: Option<String>,
}

pub fn build_domain_views(
    storage: &Storage,
    pool: Option<DomainPool>,
) -> Result<Vec<DomainView>, AdminError> {
    let records = match pool {
        Some(pool) => storage.list_domains_by_pool(pool)?,
        None => storage.list_all_domains()?,
    };
    let checked = storage.last_check_times()?;
    let cloudflare: HashMap<String, String> = storage
        .list_cloudflare_metadata()?
        .into_iter()
        .map(|m| (m.root_domain, m.status))
        .collect();
    Ok(records
        .into_iter()
        .map(|r: RootDomainRecord| DomainView {
            last_checked: checked.get(&r.root_domain).copied(),
            cloudflare_status: cloudflare.get(&r.root_domain).cloned(),
            root_domain: r.root_domain,
            pool: r.pool.to_string(),
            prefix: r.prefix,
            note: r.note,
            color: r.color.map(|c| c.to_string()),
            reason: r.reason,
            pooled: r.pooled,
        })
        .collect())
}

#[derive(Debug, Deserialize)]
pub struct ListDomainsQuery {
    pub pool: Option<String>,
}

pub async fn list_domains(
    _auth: Authed,
    State(state): State<AppState>,
    Query(query): Query<ListDomainsQuery>,
) -> Result<Json<Vec<DomainView>>, AdminError> {
    let pool =
        match query.pool.as_deref() {
            None | Some("") => None,
            Some(p) => Some(p.parse::<DomainPool>().map_err(|_| {
                AdminError::InvalidInput("域名池只能是入口、中转或出口".to_string())
            })?),
        };
    let views = state
        .with_core(move |core| build_domain_views(core.storage(), pool))
        .await?;
    Ok(Json(views))
}

#[derive(Debug, Deserialize, Serialize)]
pub struct AddDomainRequest {
    pub root_domain: String,
    pub pool: String,
    pub prefix: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AddDomainResult {
    pub root_domain: String,
    pub success: bool,
    pub error: Option<String>,
}

fn add_one_domain(storage: &mut Storage, req: &AddDomainRequest) -> AddDomainResult {
    let outcome = validate::new_domain_record(
        &req.root_domain,
        &req.pool,
        req.prefix.as_deref(),
        req.note.as_deref(),
    )
    .and_then(|record| {
        let root = record.root_domain.clone();
        storage
            .register_domain_for_access(record)
            .map(|_| root)
            .map_err(|e| storage_error_message(&e))
    });
    match outcome {
        Ok(root) => AddDomainResult {
            root_domain: root,
            success: true,
            error: None,
        },
        Err(message) => AddDomainResult {
            root_domain: req.root_domain.trim().to_string(),
            success: false,
            error: Some(message),
        },
    }
}

pub async fn add_domain(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(req): ApiJson<AddDomainRequest>,
) -> Result<Json<AddDomainResult>, AdminError> {
    let result = state
        .with_core(move |core| Ok(add_one_domain(core.storage_mut(), &req)))
        .await?;
    match result.error {
        Some(message) => Err(if message.contains("已经在") {
            AdminError::Conflict(message)
        } else {
            AdminError::InvalidInput(message)
        }),
        None => Ok(Json(result)),
    }
}

#[derive(Debug, Deserialize)]
pub struct BatchAddDomainsRequest {
    pub domains: Vec<AddDomainRequest>,
}

#[derive(Debug, Serialize)]
pub struct BatchAddDomainsResult {
    pub results: Vec<AddDomainResult>,
    pub added: usize,
    pub failed: usize,
}

/// Every line is judged on its own: a bad line never stops the others
pub async fn batch_add_domains(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(req): ApiJson<BatchAddDomainsRequest>,
) -> Result<Json<BatchAddDomainsResult>, AdminError> {
    if req.domains.is_empty() {
        return Err(AdminError::InvalidInput(
            "没有可添加的域名，请先填写".to_string(),
        ));
    }
    let results: Vec<AddDomainResult> = state
        .with_core(move |core| {
            Ok(req
                .domains
                .iter()
                .map(|d| add_one_domain(core.storage_mut(), d))
                .collect())
        })
        .await?;
    let added = results.iter().filter(|r| r.success).count();
    Ok(Json(BatchAddDomainsResult {
        failed: results.len() - added,
        added,
        results,
    }))
}

#[derive(Debug, Deserialize)]
pub struct DeleteDomainsRequest {
    pub domains: Vec<String>,
    /// Remove only the pool record and leave the Cloudflare records alone
    #[serde(default)]
    pub only_record: bool,
}

#[derive(Debug, Serialize)]
pub struct DeleteDomainResult {
    pub root_domain: String,
    pub removed: bool,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DeleteDomainsResult {
    pub success: bool,
    pub deleted_count: usize,
    pub results: Vec<DeleteDomainResult>,
}

fn delete_one_domain(core: &mut Core, root_domain: &str, only_record: bool) -> DeleteDomainResult {
    let done = |removed: bool, error: Option<String>| DeleteDomainResult {
        root_domain: root_domain.to_string(),
        removed,
        error,
    };
    if let Err(e) = core.storage().get_domain(root_domain) {
        return done(false, Some(storage_error_message(&e)));
    }
    let has_cloudflare = !only_record
        && matches!(
            core.storage().get_cloudflare_metadata(root_domain),
            Ok(Some(_))
        );
    if has_cloudflare {
        let outcome = core.delete_cloudflare_domain(root_domain);
        return if outcome.removed {
            done(true, None)
        } else {
            done(
                false,
                Some(format!(
                    "Cloudflare 记录没有删干净，域名已保留，可以稍后重试。详情：{}",
                    outcome.reason.unwrap_or_default()
                )),
            )
        };
    }
    match core
        .storage_mut()
        .delete_domains(&[root_domain.to_string()])
    {
        Ok(_) => done(true, None),
        Err(e) => done(false, Some(storage_error_message(&e))),
    }
}

/// Delete several root domains, each on its own. A domain that has Cloudflare records gets them
/// removed through the plugin first (see `docs/plugins/cloudflare.md`); the pool record only
/// goes when that worked.
pub async fn delete_domains(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(req): ApiJson<DeleteDomainsRequest>,
) -> Result<Json<DeleteDomainsResult>, AdminError> {
    if req.domains.is_empty() {
        return Err(AdminError::InvalidInput("请先选择要删除的域名".to_string()));
    }
    let only_record = req.only_record;
    let domains = req.domains;
    // the Cloudflare calls block; with_core keeps them off the async workers
    let results = state
        .with_core(move |core| {
            Ok(domains
                .iter()
                .map(|d| delete_one_domain(core, d.trim(), only_record))
                .collect::<Vec<_>>())
        })
        .await?;
    let deleted_count = results.iter().filter(|r| r.removed).count();
    Ok(Json(DeleteDomainsResult {
        success: deleted_count == results.len(),
        deleted_count,
        results,
    }))
}

#[derive(Debug, Deserialize)]
pub struct UpdateDomainRequest {
    pub note: Option<String>,
}

/// Change the note of a root domain. The pool and the entry prefix stay as they are.
pub async fn update_domain(
    _auth: Authed,
    State(state): State<AppState>,
    Path(root_domain): Path<String>,
    ApiJson(req): ApiJson<UpdateDomainRequest>,
) -> Result<Json<serde_json::Value>, AdminError> {
    let note = validate::clean_note(req.note.as_deref()).map_err(AdminError::InvalidInput)?;
    state
        .with_core(move |core| Ok(core.storage_mut().update_domain_note(&root_domain, note)?))
        .await?;
    Ok(Json(serde_json::json!({ "success": true })))
}

// ============================================================================
// URLs
// ============================================================================

#[derive(Debug, Serialize)]
pub struct CategoryRef {
    pub id: i64,
    pub name: String,
}

/// One target address of a short link, as the admin sees it
#[derive(Debug, Serialize)]
pub struct TargetView {
    pub id: i64,
    pub mirrors: Vec<String>,
    pub link: String,
    pub weight: i32,
    pub enabled: bool,
    pub vpn_required: bool,
    pub sort_order: i32,
}

/// A short link as the admin sees it
#[derive(Debug, Serialize)]
pub struct UrlView {
    pub id: i64,
    pub name: String,
    pub link: String,
    pub note: Option<String>,
    /// The entry host the link was made for: `前缀.入口根域名`
    pub entry_domain: String,
    /// Whether that entry's root domain is pooled. Until it is, the short link does not open.
    pub entry_pooled: bool,
    /// Issued by the system when the link was created; it never changes
    pub short_code: Option<String>,
    /// The address people open, written the way the jump flow reads it:
    /// `{协议}://前缀.入口域名[:端口]/短码`
    pub short_url: Option<String>,
    /// Short links issued under earlier entries; they keep working
    pub earlier_short_urls: Vec<String>,
    pub transit_layers: i32,
    pub exit_mode: String,
    pub transit_page_override: String,
    pub exit_page_override: String,
    pub categories: Vec<CategoryRef>,
    /// Targets in the order they are tried
    pub targets: Vec<TargetView>,
    /// single / auto / board
    pub target_mode: String,
    /// direct / prefix
    pub open_mode: String,
    pub prefix_length: i32,
}

/// The lookups that are the same for every row of a list of short links
struct UrlLookups {
    codes: HashMap<i64, Vec<(String, String)>>,
    categories: HashMap<i64, Vec<CategoryRecord>>,
    /// Entry host (`前缀.根域名`) -> whether the root domain is pooled
    entry_pooled: HashMap<String, bool>,
    targets: HashMap<i64, Vec<crate::storage::TargetRecord>>,
}

fn url_lookups(storage: &Storage) -> Result<UrlLookups, AdminError> {
    let entry_pooled = storage
        .list_domains_by_pool(DomainPool::Entry)?
        .into_iter()
        .filter_map(|d| {
            d.prefix
                .map(|p| (format!("{}.{}", p, d.root_domain), d.pooled))
        })
        .collect();
    let mut targets: HashMap<i64, Vec<crate::storage::TargetRecord>> = HashMap::new();
    for target in storage.all_targets()? {
        targets.entry(target.url_id).or_default().push(target);
    }
    Ok(UrlLookups {
        codes: storage.all_short_codes()?,
        categories: storage.url_category_map()?,
        entry_pooled,
        targets,
    })
}

fn to_url_view(url: UrlRecord, public: &PublicConfig, lookups: &mut UrlLookups) -> UrlView {
    let id = url.id.unwrap_or_default();
    let codes = lookups.codes.remove(&id).unwrap_or_default();
    let current = codes.iter().find(|(host, _)| *host == url.entry_domain);
    let short_code = current.map(|(_, code)| code.clone());
    let short_url = current.map(|(host, code)| public.entry_url(host, code));
    let earlier_short_urls = codes
        .iter()
        .filter(|(host, _)| *host != url.entry_domain)
        .map(|(host, code)| public.entry_url(host, code))
        .collect();
    UrlView {
        id,
        short_code,
        short_url,
        earlier_short_urls,
        entry_pooled: lookups
            .entry_pooled
            .get(&url.entry_domain)
            .copied()
            .unwrap_or(false),
        categories: lookups
            .categories
            .remove(&id)
            .unwrap_or_default()
            .into_iter()
            .map(|c| CategoryRef {
                id: c.id.unwrap_or_default(),
                name: c.name,
            })
            .collect(),
        targets: lookups
            .targets
            .remove(&id)
            .unwrap_or_default()
            .into_iter()
            .map(|t| TargetView {
                id: t.id,
                mirrors: t.mirrors(),
                link: t.link,
                weight: t.weight,
                enabled: t.enabled,
                vpn_required: t.vpn_required,
                sort_order: t.sort_order,
            })
            .collect(),
        name: url.name,
        link: url.link,
        note: url.note,
        entry_domain: url.entry_domain,
        transit_layers: url.transit_layers,
        exit_mode: url.exit_mode.to_string(),
        transit_page_override: url.transit_page_override.to_string(),
        exit_page_override: url.exit_page_override.to_string(),
        target_mode: url.target_mode.to_string(),
        open_mode: url.open_mode.to_string(),
        prefix_length: url.prefix_length,
    }
}

pub fn build_url_views(
    storage: &Storage,
    public: &PublicConfig,
    only_category: Option<i64>,
) -> Result<Vec<UrlView>, AdminError> {
    let urls = match only_category {
        Some(id) => {
            storage.get_category(id)?;
            storage.get_category_urls(id)?
        }
        None => storage.list_urls()?,
    };
    let mut lookups = url_lookups(storage)?;
    Ok(urls
        .into_iter()
        .map(|u| to_url_view(u, public, &mut lookups))
        .collect())
}

pub fn build_url_view(
    storage: &Storage,
    public: &PublicConfig,
    id: i64,
) -> Result<UrlView, AdminError> {
    let url = storage.get_url(id)?;
    let mut lookups = url_lookups(storage)?;
    Ok(to_url_view(url, public, &mut lookups))
}

#[derive(Debug, Deserialize)]
pub struct ListUrlsQuery {
    pub category: Option<i64>,
}

pub async fn list_urls(
    _auth: Authed,
    State(state): State<AppState>,
    Query(query): Query<ListUrlsQuery>,
) -> Result<Json<Vec<UrlView>>, AdminError> {
    let public = state.public.clone();
    let views = state
        .with_core(move |core| build_url_views(core.storage(), &public, query.category))
        .await?;
    Ok(Json(views))
}

pub async fn get_url(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<UrlView>, AdminError> {
    let public = state.public.clone();
    let view = state
        .with_core(move |core| build_url_view(core.storage(), &public, id))
        .await?;
    Ok(Json(view))
}

/// One target as the form sends it. `id` is set when the row already existed, so its probe
/// result survives the save; the array order is the order the targets are tried in.
#[derive(Debug, Deserialize)]
pub struct TargetSpec {
    #[serde(default)]
    pub id: Option<i64>,
    pub mirrors: Option<Vec<String>>,
    pub link: String,
    #[serde(default)]
    pub weight: Option<i32>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub vpn_required: Option<bool>,
}

/// Body of create and update. On update a missing `categories` leaves the categories alone.
/// There is no short code in it: the system issues the code when the link is created, and the
/// code never changes (`docs/spec.md`).
#[derive(Debug, Deserialize)]
pub struct UrlRequest {
    pub name: String,
    pub link: String,
    pub note: Option<String>,
    pub entry_domain: String,
    pub transit_layers: Option<i32>,
    pub exit_mode: Option<String>,
    pub transit_page_override: Option<String>,
    pub exit_page_override: Option<String>,
    pub categories: Option<Vec<i64>>,
    /// The whole target list. Missing on update means "keep the stored targets".
    pub targets: Option<Vec<TargetSpec>>,
    pub target_mode: Option<String>,
    pub open_mode: Option<String>,
    pub prefix_length: Option<i32>,
}

fn parse_choice<T: std::str::FromStr>(
    value: Option<&str>,
    default: &str,
    what: &str,
) -> Result<T, AdminError> {
    value
        .filter(|v| !v.is_empty())
        .unwrap_or(default)
        .parse::<T>()
        .map_err(|_| AdminError::InvalidInput(format!("{}的取值不正确", what)))
}

/// The entry of a short link must be a host of the entry pool: `前缀.入口根域名`, where the
/// prefix is the one set on that root domain. This is the host the jump flow answers on.
pub(super) fn check_entry_domain(
    entries: &[RootDomainRecord],
    input: &str,
) -> Result<String, AdminError> {
    let entry_domain = input.trim().trim_end_matches('.').to_ascii_lowercase();
    if entry_domain.is_empty() {
        return Err(AdminError::InvalidInput("请选择入口域名".to_string()));
    }
    let known = entries.iter().any(|e| {
        e.prefix
            .as_deref()
            .is_some_and(|p| format!("{}.{}", p, e.root_domain) == entry_domain)
    });
    if !known {
        return Err(AdminError::InvalidInput(format!(
            "入口域名「{}」不在入口池里。入口域名只能是入口池里「前缀.根域名」的形式，请先到域名池添加入口域名，再选择它",
            entry_domain
        )));
    }
    Ok(entry_domain)
}

pub(super) fn validate_url_request(
    storage: &Storage,
    id: Option<i64>,
    req: &UrlRequest,
) -> Result<UrlRecord, AdminError> {
    let name = validate::name(&req.name, "名称").map_err(AdminError::InvalidInput)?;
    let link = validate::target_link(&req.link).map_err(AdminError::InvalidInput)?;
    let note = validate::clean_note(req.note.as_deref()).map_err(AdminError::InvalidInput)?;
    let transit_layers =
        validate::transit_layers(req.transit_layers).map_err(AdminError::InvalidInput)?;
    let entries = storage.list_domains_by_pool(DomainPool::Entry)?;
    let entry_domain = check_entry_domain(&entries, &req.entry_domain)?;
    Ok(UrlRecord {
        id,
        name,
        link,
        note,
        entry_domain,
        transit_layers,
        exit_mode: parse_choice::<ExitMode>(req.exit_mode.as_deref(), "direct", "出口方式")?,
        transit_page_override: parse_choice::<PageOverride>(
            req.transit_page_override.as_deref(),
            "follow",
            "中转页面设置",
        )?,
        exit_page_override: parse_choice::<PageOverride>(
            req.exit_page_override.as_deref(),
            "follow",
            "出口页面设置",
        )?,
        target_mode: parse_choice::<crate::storage::TargetMode>(
            req.target_mode.as_deref(),
            "single",
            "打开方式",
        )?,
        open_mode: parse_choice::<crate::storage::OpenMode>(
            req.open_mode.as_deref(),
            "direct",
            "跳转方式",
        )?,
        prefix_length: validate::prefix_length(req.prefix_length)
            .map_err(AdminError::InvalidInput)?,
    })
}

/// The target list a save writes: the rows the form sent, or the single target from `link`.
fn validate_targets(
    storage: &Storage,
    record: &UrlRecord,
    req: &UrlRequest,
) -> Result<Vec<crate::storage::TargetInput>, AdminError> {
    let existing = match record.id {
        Some(id) => storage.list_targets(id)?,
        None => Vec::new(),
    };
    let prefix = record.open_mode == crate::storage::OpenMode::Prefix;
    let specs: Vec<crate::storage::TargetInput> = match &req.targets {
        Some(list) => {
            if list.is_empty() {
                return Err(AdminError::InvalidInput("至少填一条目标网址".to_string()));
            }
            let mut out = Vec::with_capacity(list.len());
            // 先为带编号的目标留位，旧客户端按链接及出现顺序继承同一条记录。
            let mut reserved = std::collections::HashSet::new();
            let by_id: HashMap<_, _> = existing.iter().map(|row| (row.id, row)).collect();
            for id in list.iter().filter_map(|spec| spec.id) {
                if !reserved.insert(id) || !by_id.contains_key(&id) {
                    return Err(AdminError::InvalidInput(
                        "目标编号重复或已失效，请重新打开编辑页".into(),
                    ));
                }
            }
            let mut previous = HashMap::new();
            for row in &existing {
                if !reserved.contains(&row.id) {
                    previous
                        .entry(row.link.as_str())
                        .or_insert_with(std::collections::VecDeque::new)
                        .push_back(row);
                }
            }
            let mut matched = Vec::with_capacity(list.len());
            for spec in list {
                let old = match spec.id {
                    Some(id) => by_id.get(&id).copied(),
                    None => previous
                        .get_mut(spec.link.trim())
                        .and_then(|rows| rows.pop_front()),
                };
                matched.push(old);
            }
            // 无编号的旧客户端同时改地址时，只有一条未匹配线路才能确定原归属。
            if list.len() == existing.len() && list.iter().all(|spec| spec.mirrors.is_none()) {
                let mut missing = matched.iter_mut().filter(|row| row.is_none());
                if let (Some(slot), None) = (missing.next(), missing.next()) {
                    *slot = previous.values().find_map(|rows| rows.front().copied());
                } else if previous
                    .values()
                    .flatten()
                    .any(|row| row.candidates.len() > 1)
                {
                    return Err(AdminError::InvalidInput(
                        "同时修改多个地址时请带上目标编号，以保留备用域名".into(),
                    ));
                }
            }
            for (index, (spec, old)) in list.iter().zip(matched).enumerate() {
                let link = validate::target_link(&spec.link).map_err(|message| {
                    AdminError::InvalidInput(format!("第 {} 条目标网址{}", index + 1, message))
                })?;
                let hosts = spec
                    .mirrors
                    .clone()
                    .unwrap_or_else(|| old.map(|row| row.mirrors()).unwrap_or_default());
                let enabled = spec
                    .enabled
                    .or_else(|| old.map(|row| row.enabled))
                    .unwrap_or(true);
                let mirrors = validate::target_mirrors(&link, &hosts, enabled && prefix).map_err(
                    |message| {
                        AdminError::InvalidInput(format!("第 {} 条目标网址{}", index + 1, message))
                    },
                )?;
                out.push(crate::storage::TargetInput {
                    id: old.map(|row| row.id),
                    mirrors,
                    link,
                    weight: validate::target_weight(
                        spec.weight.or_else(|| old.map(|row| row.weight)),
                    )
                    .map_err(AdminError::InvalidInput)?,
                    enabled,
                    vpn_required: spec.vpn_required,
                });
            }
            out
        }
        None if !existing.is_empty() => existing
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let link = if index == 0 { &record.link } else { &row.link };
                let mirrors = validate::target_mirrors(link, &row.mirrors(), row.enabled && prefix)
                    .map_err(AdminError::InvalidInput)?;
                Ok(crate::storage::TargetInput {
                    id: Some(row.id),
                    link: link.clone(),
                    mirrors,
                    weight: row.weight,
                    enabled: row.enabled,
                    vpn_required: None,
                })
            })
            .collect::<Result<_, AdminError>>()?,
        None => vec![crate::storage::TargetInput {
            id: None,
            mirrors: Vec::new(),
            link: record.link.clone(),
            weight: 100,
            enabled: true,
            vpn_required: None,
        }],
    };

    // 随机二级前缀只能加在根域名前面。服务端也拒绝：启用的线路里有一条不是根域名就不行。
    if prefix {
        let blockers: Vec<&str> = specs
            .iter()
            .filter(|t| t.enabled && validate::root_domain_target(&t.link).is_none())
            .map(|t| t.link.as_str())
            .collect();
        if !blockers.is_empty() {
            return Err(AdminError::InvalidInput(format!(
                "随机二级前缀只能用在根域名上，下面这些启用的线路不是根域名（有子域名或带路径）：{}。请改成根域名，或改用直接打开",
                blockers.join("、")
            )));
        }
    }
    Ok(specs)
}

/// Validate and create a short link with its categories and targets; shared by the admin and
/// `/api/v1`
pub(super) fn create_url_view(
    storage: &mut Storage,
    public: &PublicConfig,
    req: &UrlRequest,
) -> Result<UrlView, AdminError> {
    let record = validate_url_request(storage, None, req)?;
    let targets = validate_targets(storage, &record, req)?;
    if let Some(ids) = &req.categories {
        check_categories_exist(storage, ids)?;
    }
    let id = storage.save_url(record, Some(&targets), req.categories.as_deref())?;
    build_url_view(storage, public, id)
}

/// Validate and save a changed short link; shared by the admin and `/api/v1`
pub(super) fn update_url_view(
    storage: &mut Storage,
    public: &PublicConfig,
    id: i64,
    req: &UrlRequest,
) -> Result<UrlView, AdminError> {
    storage.get_url(id)?;
    let record = validate_url_request(storage, Some(id), req)?;
    // 没有带 targets 时保留原来的列表，不能把已有多条目标清成一条
    let validated = validate_targets(storage, &record, req)?;
    let targets = req.targets.as_ref().map(|_| validated.as_slice());
    if let Some(ids) = &req.categories {
        check_categories_exist(storage, ids)?;
    }
    // moving to another entry makes the storage layer issue a code under the new one
    storage.save_url(record, targets, req.categories.as_deref())?;
    build_url_view(storage, public, id)
}

fn check_categories_exist(storage: &Storage, ids: &[i64]) -> Result<(), AdminError> {
    for id in ids {
        storage.get_category(*id)?;
    }
    Ok(())
}

pub async fn create_url(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(req): ApiJson<UrlRequest>,
) -> Result<Json<serde_json::Value>, AdminError> {
    let public = state.public.clone();
    let created = state
        .with_core(move |core| create_url_view(core.storage_mut(), &public, &req))
        .await?;
    Ok(Json(serde_json::json!({
        "id": created.id,
        "short_code": created.short_code,
        "short_url": created.short_url,
        "entry_pooled": created.entry_pooled,
    })))
}

pub async fn update_url(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<UrlRequest>,
) -> Result<Json<serde_json::Value>, AdminError> {
    let public = state.public.clone();
    let updated = state
        .with_core(move |core| update_url_view(core.storage_mut(), &public, id, &req))
        .await?;
    // 编辑只更新短链配置。前端沿用原列表的访问统计，避免为一行重算全站统计。
    Ok(Json(serde_json::json!({
        "success": true,
        "id": updated.id,
        "categories": updated.categories,
        "row_html": super::templates::url_row(&updated, 0, 0),
        "card_html": super::templates::url_card(&updated, 0, 0),
        "short_code": updated.short_code,
        "short_url": updated.short_url,
        "entry_pooled": updated.entry_pooled,
    })))
}

pub async fn delete_url(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, AdminError> {
    state
        .with_core(move |core| Ok(core.storage_mut().delete_url(id)?))
        .await?;
    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(Debug, Deserialize)]
pub struct UrlCategoryRequest {
    pub category_id: i64,
}

pub async fn add_url_to_category(
    _auth: Authed,
    State(state): State<AppState>,
    Path(url_id): Path<i64>,
    ApiJson(req): ApiJson<UrlCategoryRequest>,
) -> Result<Json<serde_json::Value>, AdminError> {
    state
        .with_core(move |core| {
            let storage = core.storage_mut();
            storage.get_url(url_id)?;
            storage.get_category(req.category_id)?;
            Ok(storage.add_url_to_category(url_id, req.category_id)?)
        })
        .await?;
    Ok(Json(serde_json::json!({ "success": true })))
}

pub async fn remove_url_from_category(
    _auth: Authed,
    State(state): State<AppState>,
    Path((url_id, category_id)): Path<(i64, i64)>,
) -> Result<Json<serde_json::Value>, AdminError> {
    state
        .with_core(move |core| {
            Ok(core
                .storage_mut()
                .remove_url_from_category(url_id, category_id)?)
        })
        .await?;
    Ok(Json(serde_json::json!({ "success": true })))
}

pub async fn get_url_categories(
    _auth: Authed,
    State(state): State<AppState>,
    Path(url_id): Path<i64>,
) -> Result<Json<Vec<CategoryRecord>>, AdminError> {
    let categories = state
        .with_core(move |core| {
            core.storage().get_url(url_id)?;
            Ok(core.storage().get_url_categories(url_id)?)
        })
        .await?;
    Ok(Json(categories))
}

// ============================================================================
// Categories
// ============================================================================

#[derive(Debug, Serialize)]
pub struct CategoryView {
    pub id: i64,
    pub name: String,
    pub note: Option<String>,
    pub url_count: i64,
}

pub fn build_category_views(storage: &Storage) -> Result<Vec<CategoryView>, AdminError> {
    let counts = storage.category_url_counts()?;
    Ok(storage
        .list_categories()?
        .into_iter()
        .map(|c| {
            let id = c.id.unwrap_or_default();
            CategoryView {
                id,
                name: c.name,
                note: c.note,
                url_count: counts.get(&id).copied().unwrap_or(0),
            }
        })
        .collect())
}

#[derive(Debug, Deserialize)]
pub struct CategoryRequest {
    pub name: String,
    pub note: Option<String>,
}

pub async fn create_category(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(req): ApiJson<CategoryRequest>,
) -> Result<Json<serde_json::Value>, AdminError> {
    let name = validate::name(&req.name, "分类名称").map_err(AdminError::InvalidInput)?;
    let note = validate::clean_note(req.note.as_deref()).map_err(AdminError::InvalidInput)?;
    let id = state
        .with_core(move |core| {
            core.storage_mut()
                .create_category(name, note)
                .map_err(category_name_error)
        })
        .await?;
    Ok(Json(serde_json::json!({ "id": id })))
}

/// A duplicate category name is the only unique constraint a category can hit
fn category_name_error(err: crate::storage::StorageError) -> AdminError {
    match &err {
        crate::storage::StorageError::Database(e)
            if e.to_string().contains("UNIQUE constraint failed") =>
        {
            AdminError::Conflict("已经有同名的分类，请换一个名称".to_string())
        }
        _ => AdminError::Storage(err),
    }
}

pub async fn list_categories(
    _auth: Authed,
    State(state): State<AppState>,
) -> Result<Json<Vec<CategoryView>>, AdminError> {
    let views = state
        .with_core(|core| build_category_views(core.storage()))
        .await?;
    Ok(Json(views))
}

pub async fn update_category(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<CategoryRequest>,
) -> Result<Json<serde_json::Value>, AdminError> {
    let name = validate::name(&req.name, "分类名称").map_err(AdminError::InvalidInput)?;
    let note = validate::clean_note(req.note.as_deref()).map_err(AdminError::InvalidInput)?;
    state
        .with_core(move |core| {
            core.storage_mut()
                .update_category(id, name, note)
                .map_err(category_name_error)
        })
        .await?;
    Ok(Json(serde_json::json!({ "success": true })))
}

pub async fn delete_category(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, AdminError> {
    state
        .with_core(move |core| Ok(core.storage_mut().delete_category(id)?))
        .await?;
    Ok(Json(serde_json::json!({ "success": true })))
}

pub async fn get_category_urls(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<UrlView>>, AdminError> {
    let public = state.public.clone();
    let views = state
        .with_core(move |core| build_url_views(core.storage(), &public, Some(id)))
        .await?;
    Ok(Json(views))
}

// ============================================================================
// Switches
// ============================================================================

#[derive(Serialize)]
pub struct SwitchesView {
    #[serde(flatten)]
    switches: SwitchesRecord,
    vpn_purchase_url: String,
}

fn switches_view(storage: &Storage) -> Result<SwitchesView, AdminError> {
    Ok(SwitchesView {
        switches: storage.get_switches()?,
        vpn_purchase_url: storage.get_vpn_purchase_url()?,
    })
}

pub async fn get_switches(
    _auth: Authed,
    State(state): State<AppState>,
) -> Result<Json<SwitchesView>, AdminError> {
    let switches = state
        .with_core(|core| switches_view(core.storage()))
        .await?;
    Ok(Json(switches))
}

/// Only the switches that are present change
#[derive(Debug, Deserialize)]
pub struct UpdateSwitchesRequest {
    pub dispatch: Option<bool>,
    pub transit_page: Option<bool>,
    pub exit_page: Option<bool>,
    pub vpn_purchase_url: Option<String>,
}

pub async fn update_switches(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(req): ApiJson<UpdateSwitchesRequest>,
) -> Result<Json<SwitchesView>, AdminError> {
    let purchase_url = req.vpn_purchase_url.map(|url| url.trim().to_owned());
    let url = purchase_url.as_deref().unwrap_or_default();
    if !url.is_empty() && !validate::valid_vpn_purchase_url(url) {
        return Err(AdminError::InvalidInput(
            "请填写以 http:// 或 https:// 开头的完整域名网址，去掉账号信息。".into(),
        ));
    }
    let switches = state
        .with_core(move |core| {
            core.storage_mut().patch_switches(
                req.dispatch,
                req.transit_page,
                req.exit_page,
                purchase_url.as_deref(),
            )?;
            switches_view(core.storage())
        })
        .await?;
    Ok(Json(switches))
}
