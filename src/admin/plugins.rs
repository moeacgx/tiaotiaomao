//! Admin API of the two plugins: the monitor (settings status, manual check, results) and
//! Cloudflare (settings status, per-domain state, add to the pool).
//!
//! The credentials of the plugins come from the admin settings first and from environment
//! variables second (see `docs/plugins/monitor.md` and `docs/plugins/cloudflare.md`). They are
//! read through the settings handle of the core's plugin host; the pages only show whether they
//! are set, never a secret. The settings API is in `plugin_api.rs`.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::admin::handlers::{build_domain_views, ApiJson, AppState, Authed, DomainView};
use crate::admin::{storage_error_message, AdminError};
use crate::plugins::{DnsAndCertStatus, PluginSettings};
use crate::storage::{DomainPool, MonitorCheck};

use crate::plugins::{ENV_ACCOUNT_ID, ENV_API_TOKEN, ENV_SOURCE_IP};
use crate::runtime::ENV_BOCE_API_KEY;

const CLOUDFLARE_ENV: [&str; 3] = [ENV_API_TOKEN, ENV_ACCOUNT_ID, ENV_SOURCE_IP];

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ============================================================================
// Monitor
// ============================================================================

/// Progress of the manual check that is running (or ran last)
#[derive(Debug, Clone, Default, Serialize)]
pub struct MonitorJob {
    pub running: bool,
    pub total: usize,
    pub done: usize,
    /// Checks that failed (the stored color was left alone)
    pub failed: usize,
    pub current: Option<String>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

/// Marks the job finished when the worker ends, also when it panics
struct JobGuard(Arc<std::sync::Mutex<MonitorJob>>);

impl Drop for JobGuard {
    fn drop(&mut self) {
        let mut job = self.0.lock().unwrap_or_else(|p| p.into_inner());
        job.running = false;
        job.current = None;
        job.finished_at = Some(now_secs());
    }
}

#[derive(Debug, Serialize)]
pub struct MonitorOverview {
    /// Whether the key is set (admin setting or `BOCE_API_KEY`). The value is never sent.
    pub key_configured: bool,
    pub job: MonitorJob,
}

pub async fn monitor_status(
    _auth: Authed,
    State(state): State<AppState>,
) -> Result<Json<MonitorOverview>, AdminError> {
    let key_configured = state
        .with_core(|core| {
            Ok(core
                .plugin_host()
                .settings()
                .lookup(ENV_BOCE_API_KEY)
                .is_some())
        })
        .await?;
    Ok(Json(MonitorOverview {
        key_configured,
        job: state
            .monitor_job
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone(),
    }))
}

#[derive(Debug, Serialize)]
pub struct MonitorResults {
    /// The color each root domain has now
    pub domains: Vec<DomainView>,
    /// The newest checks, including the ones that failed
    pub log: Vec<MonitorCheck>,
}

pub async fn monitor_results(
    _auth: Authed,
    State(state): State<AppState>,
) -> Result<Json<MonitorResults>, AdminError> {
    let results = state
        .with_core(|core| {
            Ok(MonitorResults {
                domains: build_domain_views(core.storage(), None)?,
                log: core.storage().recent_monitor_checks(100)?,
            })
        })
        .await?;
    Ok(Json(results))
}

#[derive(Debug, Default, Deserialize)]
pub struct MonitorRunRequest {
    /// Check only this pool
    pub pool: Option<String>,
    /// Check only these root domains
    pub domains: Option<Vec<String>>,
}

/// The Chinese text for a failed check. The raw error is logged, not shown: it can carry
/// details of the vendor's answer.
fn check_error_message(raw: &str) -> String {
    tracing::warn!("monitor check failed: {}", raw);
    if raw.contains("MissingApiKey") {
        "未配置拨测接口密钥（请在拨测监测页设置，或设置环境变量 BOCE_API_KEY），颜色保持不变"
            .to_string()
    } else if raw.contains("Timeout") {
        "拨测接口超时，没有拿到结果，颜色保持不变".to_string()
    } else if raw.contains("NoData") {
        "拨测接口没有返回数据，颜色保持不变".to_string()
    } else {
        "拨测接口调用失败，颜色保持不变".to_string()
    }
}

/// One manual check, on a blocking thread. It uses the monitor plugin of the core's plugin host,
/// the same instance the timer of `runtime.rs` uses. The core is locked per domain, not for the
/// whole run, so the pages stay usable between two domains.
fn run_monitor_job(state: AppState, domains: Vec<String>) {
    let _guard = JobGuard(state.monitor_job.clone());
    for domain in domains {
        state
            .monitor_job
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .current = Some(domain.clone());

        let mut failed = false;
        {
            let mut core = crate::runtime::lock(&state.core);
            match core.plugin_host().monitor().check_domain(&domain) {
                Ok((color, reason)) => {
                    // the core stores color and reason; it does not touch the dispatch switch
                    let stored =
                        core.handle_domain_status_report(domain.clone(), color, reason.clone());
                    match stored {
                        Ok(()) => {
                            let _ = core.storage_mut().record_monitor_check(
                                &domain,
                                true,
                                Some(&color.to_string()),
                                &reason,
                            );
                        }
                        Err(e) => {
                            failed = true;
                            let _ = core.storage_mut().record_monitor_check(
                                &domain,
                                false,
                                None,
                                &storage_error_message(&e),
                            );
                        }
                    }
                }
                Err(e) => {
                    failed = true;
                    let _ = core.storage_mut().record_monitor_check(
                        &domain,
                        false,
                        None,
                        &check_error_message(&e),
                    );
                }
            }
        }

        let mut job = state.monitor_job.lock().unwrap_or_else(|p| p.into_inner());
        job.done += 1;
        if failed {
            job.failed += 1;
        }
    }
}

/// Start one manual check in the background and return at once. The page polls the status.
pub async fn run_monitor(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(req): ApiJson<MonitorRunRequest>,
) -> Result<Json<serde_json::Value>, AdminError> {
    if state.require_boce_key {
        let key_set = state
            .with_core(|core| {
                Ok(core
                    .plugin_host()
                    .settings()
                    .lookup(ENV_BOCE_API_KEY)
                    .is_some())
            })
            .await?;
        if !key_set {
            return Err(AdminError::InvalidInput(
                "还没有配置拨测接口密钥：请先在本页的设置里填写，保存后马上可以检测".to_string(),
            ));
        }
    }

    let pool =
        match req.pool.as_deref() {
            None | Some("") | Some("all") => None,
            Some(p) => Some(p.parse::<DomainPool>().map_err(|_| {
                AdminError::InvalidInput("域名池只能是入口、中转或出口".to_string())
            })?),
        };
    let wanted = req.domains.filter(|l| !l.is_empty());
    let domains: Vec<String> = state
        .with_core(move |core| {
            let storage = core.storage();
            if let Some(list) = wanted {
                for d in &list {
                    storage.get_domain(d)?;
                }
                Ok(list)
            } else {
                Ok(build_domain_views(storage, pool)?
                    .into_iter()
                    .map(|d| d.root_domain)
                    .collect())
            }
        })
        .await?;
    if domains.is_empty() {
        return Err(AdminError::InvalidInput(
            "没有可检测的域名，请先在域名池添加".to_string(),
        ));
    }

    {
        let mut job = state.monitor_job.lock().unwrap_or_else(|p| p.into_inner());
        if job.running {
            return Err(AdminError::Conflict(
                "已经有一次检测在进行，请等它结束".to_string(),
            ));
        }
        *job = MonitorJob {
            running: true,
            total: domains.len(),
            started_at: Some(now_secs()),
            ..MonitorJob::default()
        };
    }

    let total = domains.len();
    let worker_state = state.clone();
    tokio::task::spawn_blocking(move || run_monitor_job(worker_state, domains));
    Ok(Json(serde_json::json!({ "started": true, "total": total })))
}

// ============================================================================
// Cloudflare
// ============================================================================

#[derive(Debug, Serialize)]
pub struct CloudflareConfigView {
    /// All four variables are set and valid, so adding a domain can start
    pub ready: bool,
    pub variables: Vec<CloudflareVariable>,
    /// A or AAAA, from the source address
    pub record_type: Option<String>,
    /// What is wrong, in Chinese; empty when ready
    pub problems: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CloudflareVariable {
    pub name: String,
    pub label: String,
    pub set: bool,
    /// The value for the variables that are not secret; never the token
    pub value: Option<String>,
}

fn cloudflare_config_view(settings: &PluginSettings) -> CloudflareConfigView {
    let labels = ["API 令牌", "账号 ID", "源站地址"];
    let mut problems = Vec::new();
    let variables: Vec<CloudflareVariable> = CLOUDFLARE_ENV
        .iter()
        .zip(labels)
        .enumerate()
        .map(|(i, (name, label))| {
            let value = settings.lookup(name);
            let set = value.is_some();
            if !set {
                problems.push(format!("还没有设置{}（{}）", label, name));
            }
            CloudflareVariable {
                name: name.to_string(),
                label: label.to_string(),
                set,
                // the token and the account ID are not echoed
                value: if i >= 2 { value } else { None },
            }
        })
        .collect();

    let source_ip = settings.lookup(CLOUDFLARE_ENV[2]);
    let record_type = match source_ip.as_deref().map(str::parse::<IpAddr>) {
        Some(Ok(IpAddr::V4(_))) => Some("A".to_string()),
        Some(Ok(IpAddr::V6(_))) => Some("AAAA".to_string()),
        Some(Err(_)) => {
            problems.push("源站地址不是合法的 IPv4 或 IPv6 地址".to_string());
            None
        }
        None => None,
    };
    CloudflareConfigView {
        ready: problems.is_empty(),
        variables,
        record_type,
        problems,
    }
}

pub fn cf_status_label(code: &str) -> &'static str {
    match code {
        "success" => "已成功",
        "dns_failed" => "解析记录失败",
        // `cert_failed` is the old name of `ssl_failed`; rows saved before the rename still show
        "ssl_failed" | "cert_failed" => "SSL 或证书失败",
        "ns_not_switched" => "等待切换 NS",
        "config_error" => "配置有误",
        "in_progress" => "处理中",
        "delete_failed" => "删除失败",
        "unknown" => "状态未知",
        _ => "状态未知",
    }
}

pub fn cf_step_label(step: &str) -> String {
    match step {
        "zone" => "Zone",
        "@ record" => "@ 记录",
        "* record" => "* 记录",
        // rows saved by the old flow may still name this step
        "origin certificate" => "旧流程的证书步骤",
        "SSL mode" => "SSL 模式",
        "edge certificate" => "边缘证书",
        other => other,
    }
    .to_string()
}

#[derive(Debug, Serialize)]
pub struct CloudflareDomainView {
    pub root_domain: String,
    pub pool: String,
    pub pooled: bool,
    /// Status code of the last attempt; none when the domain was never sent to Cloudflare
    pub status: Option<String>,
    pub status_label: String,
    pub failed_step: Option<String>,
    pub last_error: Option<String>,
    pub ns_records: Vec<String>,
    pub zone_id: Option<String>,
    pub at_record: bool,
    pub wildcard_record: bool,
    pub cert_configured: bool,
    pub ns_switched: bool,
    /// The SSL mode Cloudflare confirmed; empty for domains connected in the strict days
    pub ssl_mode: Option<String>,
    /// Connected to Cloudflare but the SSL mode is not flexible: the page offers the button
    pub needs_flexible: bool,
}

pub fn build_cloudflare_domains(
    storage: &crate::storage::Storage,
) -> Result<Vec<CloudflareDomainView>, AdminError> {
    let metadata: HashMap<String, crate::storage::CloudflareMetadata> = storage
        .list_cloudflare_metadata()?
        .into_iter()
        .map(|m| (m.root_domain.clone(), m))
        .collect();
    Ok(storage
        .list_all_domains()?
        .into_iter()
        .map(|d| {
            let meta = metadata.get(&d.root_domain);
            CloudflareDomainView {
                pool: d.pool.to_string(),
                pooled: d.pooled,
                status: meta.map(|m| m.status.clone()),
                status_label: meta
                    .map(|m| {
                        if m.status == "success" && !d.pooled {
                            "插件步骤已完成，待回源验证".to_string()
                        } else {
                            cf_status_label(&m.status).to_string()
                        }
                    })
                    .unwrap_or_else(|| "还没有接入".to_string()),
                failed_step: meta.and_then(|m| m.failed_step.as_deref().map(cf_step_label)),
                last_error: meta.and_then(|m| m.last_error.clone()),
                ns_records: meta.map(|m| m.ns_records.clone()).unwrap_or_default(),
                zone_id: meta.map(|m| m.zone_id.clone()),
                at_record: meta.map(|m| m.at_record_id.is_some()).unwrap_or(false),
                wildcard_record: meta
                    .map(|m| m.wildcard_record_id.is_some())
                    .unwrap_or(false),
                cert_configured: meta.map(|m| m.cert_configured).unwrap_or(false),
                ns_switched: meta.map(|m| m.ns_switched).unwrap_or(false),
                ssl_mode: meta.and_then(|m| m.ssl_mode.clone()),
                // connected to Cloudflare, not waiting for a delete retry, SSL mode not confirmed as flexible
                needs_flexible: meta
                    .map(|m| {
                        m.status != "delete_failed" && m.ssl_mode.as_deref() != Some("flexible")
                    })
                    .unwrap_or(false),
                root_domain: d.root_domain,
            }
        })
        .collect())
}

#[derive(Debug, Serialize)]
pub struct CloudflareOverview {
    pub config: CloudflareConfigView,
    pub domains: Vec<CloudflareDomainView>,
}

pub fn cloudflare_overview(core: &crate::core::Core) -> Result<CloudflareOverview, AdminError> {
    Ok(CloudflareOverview {
        config: cloudflare_config_view(core.plugin_host().settings()),
        domains: build_cloudflare_domains(core.storage())?,
    })
}

pub async fn cloudflare_status(
    _auth: Authed,
    State(state): State<AppState>,
) -> Result<Json<CloudflareOverview>, AdminError> {
    let overview = state.with_core(|core| cloudflare_overview(core)).await?;
    Ok(Json(overview))
}

#[derive(Debug, Deserialize)]
pub struct CloudflareAddRequest {
    pub domains: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CloudflareAddResult {
    pub root_domain: String,
    /// True only when the domain is now in the pool
    pub pooled: bool,
    pub status: String,
    pub status_label: String,
    pub failed_step: Option<String>,
    /// What happened and what to do next
    pub message: String,
    /// The plugin's own text, usually English from the Cloudflare API
    pub detail: Option<String>,
    pub ns_records: Vec<String>,
}

fn status_code(status: DnsAndCertStatus) -> &'static str {
    match status {
        DnsAndCertStatus::Success => "success",
        DnsAndCertStatus::DnsFailed => "dns_failed",
        DnsAndCertStatus::SslFailed => "ssl_failed",
        DnsAndCertStatus::NsNotSwitched => "ns_not_switched",
        DnsAndCertStatus::ConfigError => "config_error",
    }
}

pub(super) fn add_result(outcome: crate::core::CloudflareAddOutcome) -> CloudflareAddResult {
    let code = status_code(outcome.status);
    let step = outcome.failed_step.map(|s| cf_step_label(s.label()));
    let message = if outcome.pooled {
        "DNS、SSL 模式和边缘证书都已就绪，已进入域名池".to_string()
    } else {
        match outcome.status {
            DnsAndCertStatus::NsNotSwitched => {
                "Zone 还没有生效。请到域名注册商把 NS 改成下面的地址，等生效后再点「接入」重试"
                    .to_string()
            }
            DnsAndCertStatus::ConfigError => {
                "Cloudflare 的环境变量缺失或无效，或域名不合格，什么都没有做".to_string()
            }
            DnsAndCertStatus::DnsFailed => format!(
                "解析记录这一步失败（{}），没有入池，修好后可以重试",
                step.clone().unwrap_or_else(|| "Zone".to_string())
            ),
            DnsAndCertStatus::SslFailed => format!(
                "{}这一步失败，没有入池，修好后可以重试",
                step.clone().unwrap_or_else(|| "SSL 模式".to_string())
            ),
            DnsAndCertStatus::Success => {
                "Cloudflare 一侧已成功，但保存结果失败，没有入池".to_string()
            }
        }
    };
    CloudflareAddResult {
        root_domain: outcome.root_domain,
        pooled: outcome.pooled,
        status: code.to_string(),
        status_label: cf_status_label(code).to_string(),
        failed_step: step,
        message,
        detail: outcome.reason,
        ns_records: outcome.ns_records.unwrap_or_default(),
    }
}

/// Send root domains to Cloudflare: zone, `@` and `*` records, certificates. Each domain is
/// judged on its own; only a full success puts it into the pool.
pub async fn cloudflare_add(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(req): ApiJson<CloudflareAddRequest>,
) -> Result<Json<Vec<CloudflareAddResult>>, AdminError> {
    if req.domains.is_empty() {
        return Err(AdminError::InvalidInput(
            "请先选择要接入 Cloudflare 的域名".to_string(),
        ));
    }
    let mut results = Vec::with_capacity(req.domains.len());
    for domain in req.domains {
        let domain = domain.trim().to_string();
        let root = domain.clone();
        let legacy = state
            .with_core(move |core| {
                if !core.plugin_enabled(crate::runtime::PLUGIN_CLOUDFLARE) {
                    return Err(AdminError::InvalidInput("Cloudflare 插件已停用。".into()));
                }
                if core.storage().uses_legacy_access(&root)? {
                    Ok(Some(add_result(core.add_cloudflare_domain(&root))))
                } else {
                    Ok(None)
                }
            })
            .await;
        let result = match legacy {
            Ok(Some(result)) => Ok(result),
            Ok(None) => super::domain_access::run_access(
                &state,
                domain.clone(),
                super::domain_access::Method::Cloudflare,
            )
            .await
            .map(|result| result.cloudflare.expect("Cloudflare 接入应带有插件结果")),
            Err(error) => Err(error),
        };
        results.push(result.unwrap_or_else(|error| CloudflareAddResult {
            root_domain: domain,
            pooled: false,
            status: "config_error".to_string(),
            status_label: cf_status_label("config_error").to_string(),
            failed_step: None,
            message: match error {
                AdminError::Storage(ref error) => storage_error_message(error),
                AdminError::InvalidInput(message) | AdminError::Conflict(message) => message,
                _ => "接入未能完成，请稍后重试。".to_string(),
            },
            detail: None,
            ns_records: Vec::new(),
        }));
    }
    Ok(Json(results))
}

#[derive(Debug, Serialize)]
pub struct SslFlexibleResult {
    pub root_domain: String,
    pub ssl_mode: String,
    pub message: String,
}

/// Set the SSL mode of one connected root domain to flexible and read it back. Only the SSL mode
/// is touched: no zone, record or certificate step is redone. A failure comes back as a Chinese
/// reason and the stored state stays as it was.
pub async fn cloudflare_ssl_flexible(
    _auth: Authed,
    State(state): State<AppState>,
    axum::extract::Path(domain): axum::extract::Path<String>,
) -> Result<Json<SslFlexibleResult>, AdminError> {
    let domain = domain.trim().to_string();
    let result = state
        .with_core(move |core| {
            core.storage().get_domain(&domain)?;
            core.set_cloudflare_ssl_flexible(&domain)
                .map_err(|reason| {
                    tracing::warn!("Cloudflare：{} 改为灵活模式失败：{}", domain, reason);
                    AdminError::Conflict(reason)
                })?;
            tracing::info!("Cloudflare：{} 的 SSL 模式已改为灵活", domain);
            Ok(SslFlexibleResult {
                message: format!("{} 的 SSL 模式已改为灵活，并已读回确认", domain),
                root_domain: domain,
                ssl_mode: "flexible".to_string(),
            })
        })
        .await?;
    Ok(Json(result))
}
