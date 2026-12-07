//! Plugin runtime: what runs after the server starts.
//!
//! - The monitor plugin probes every pooled root domain on a timer and reports colour and
//!   reason to the core. It never touches the dispatch switch.
//! - The Cloudflare plugin onboards root domains that are in a pool but not pooled yet, on a
//!   timer. The add flow is repeatable, so a domain whose NS is not switched yet is simply
//!   tried again until Cloudflare reports the zone active.
//!
//! Both timers always start. Every round first reads the current state: a plugin that the admin
//! has stopped, or whose configuration is missing, skips the round and the log says why. The
//! configuration is read at every round (admin settings, then environment variables), so a
//! change saved in the admin is used by the next round without a restart.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::task::JoinHandle;

use crate::core::Core;
pub use crate::plugins::ENV_BOCE_API_KEY;
use crate::plugins::{
    DnsAndCertStatus, PluginHost, PluginSettings, ENV_ACCOUNT_ID, ENV_API_TOKEN, ENV_SOURCE_IP,
};
use crate::storage::{DomainPool, Storage};

/// The core that the plugin tasks report to. It has its own storage connection.
pub type SharedCore = Arc<Mutex<Core>>;

pub const PLUGIN_MONITOR: &str = "monitor";
pub const PLUGIN_CLOUDFLARE: &str = "cloudflare";
pub const ENV_MONITOR_INTERVAL: &str = "TIAOTIAOMAO_MONITOR_INTERVAL_SECS";
pub const ENV_CLOUDFLARE_INTERVAL: &str = "TIAOTIAOMAO_CLOUDFLARE_SYNC_SECS";
/// 目标网址的定时检测间隔（秒），默认 5 分钟，最小 30
pub const ENV_TARGET_CHECK_INTERVAL: &str = "TIAOTIAOMAO_TARGET_CHECK_SECS";

/// Probing is billed per call, so the default is one round per hour
const DEFAULT_MONITOR_INTERVAL_SECS: u64 = 3600;
const MIN_MONITOR_INTERVAL_SECS: u64 = 60;
const DEFAULT_CLOUDFLARE_INTERVAL_SECS: u64 = 600;
const DEFAULT_TARGET_CHECK_SECS: u64 = 300;
pub const MIN_TARGET_CHECK_SECS: u64 = 30;
pub const MIN_CLOUDFLARE_INTERVAL_SECS: u64 = 30;

const POOLS: [DomainPool; 3] = [DomainPool::Entry, DomainPool::Transit, DomainPool::Exit];

/// Whether a plugin can run, and if not, why (in Chinese, for the log)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginStatus {
    Enabled,
    Disabled(String),
}

fn is_set(get: &impl Fn(&str) -> Option<String>, name: &str) -> bool {
    get(name).is_some_and(|v| !v.trim().is_empty())
}

pub fn monitor_status(get: impl Fn(&str) -> Option<String>) -> PluginStatus {
    if is_set(&get, ENV_BOCE_API_KEY) {
        PluginStatus::Enabled
    } else {
        PluginStatus::Disabled(format!(
            "未设置拨测接口密钥（后台设置或环境变量 {}），域名颜色不会更新（没有上报的域名按正常处理）",
            ENV_BOCE_API_KEY
        ))
    }
}

pub fn cloudflare_status(get: impl Fn(&str) -> Option<String>) -> PluginStatus {
    let missing: Vec<&str> = [ENV_API_TOKEN, ENV_ACCOUNT_ID, ENV_SOURCE_IP]
        .into_iter()
        .filter(|name| !is_set(&get, name))
        .collect();
    if !missing.is_empty() {
        return PluginStatus::Disabled(format!(
            "缺少配置 {}（后台设置或环境变量），新添加的根域名不会入池，也就不会被抽到",
            missing.join("、")
        ));
    }
    match crate::plugins::CloudflareConfig::from_lookup(get) {
        Ok(_) => PluginStatus::Enabled,
        Err(e) => PluginStatus::Disabled(format!("配置无效：{}", e)),
    }
}

/// Build the core with the real plugins. The plugins use blocking HTTP clients, which must not
/// be created (or dropped) on an async worker thread, so this runs on a blocking thread.
pub async fn init_core(storage: Storage) -> SharedCore {
    tokio::task::spawn_blocking(move || {
        Arc::new(Mutex::new(Core::with_storage(storage, PluginHost::new())))
    })
    .await
    .expect("无法初始化插件")
}

pub fn lock(core: &Mutex<Core>) -> MutexGuard<'_, Core> {
    core.lock().unwrap_or_else(|e| e.into_inner())
}

/// What one monitoring round did
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MonitorSummary {
    pub reported: usize,
    pub failed: usize,
}

/// Probe every pooled root domain in the three pools once and report colour and reason to the
/// core. Domains that are not pooled have no DNS yet, so probing them would cost money and only
/// produce a misleading red. A failed probe keeps the previous colour.
///
/// The core is locked per domain, not for the whole round, so other work can run in between.
pub fn monitor_pass(core: &Mutex<Core>) -> MonitorSummary {
    let domains: Vec<String> = {
        let core = lock(core);
        POOLS
            .iter()
            .flat_map(|pool| {
                core.storage()
                    .list_domains_by_pool(*pool)
                    .unwrap_or_default()
            })
            .filter(|record| record.pooled)
            .map(|record| record.root_domain)
            .collect()
    };

    let mut summary = MonitorSummary::default();
    for domain in domains {
        let mut guard = lock(core);
        match guard.plugin_host().monitor().check_domain(&domain) {
            Ok((color, reason)) => {
                match guard.handle_domain_status_report(domain.clone(), color, reason.clone()) {
                    Ok(()) => {
                        tracing::info!("拨测：{} 颜色 {}，{}", domain, color, reason);
                        summary.reported += 1;
                    }
                    Err(e) => {
                        tracing::warn!("拨测：{} 的结果没有保存：{}", domain, e);
                        summary.failed += 1;
                    }
                }
            }
            Err(e) => {
                tracing::warn!("拨测：{} 探测失败，保持上一次的颜色：{}", domain, e);
                summary.failed += 1;
            }
        }
    }
    summary
}

/// What one Cloudflare round did
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CloudflareSummary {
    pub pooled: usize,
    pub waiting_for_ns: usize,
    pub failed: usize,
}

fn status_zh(status: DnsAndCertStatus) -> &'static str {
    match status {
        DnsAndCertStatus::Success => "成功",
        DnsAndCertStatus::DnsFailed => "DNS 步骤失败",
        DnsAndCertStatus::SslFailed => "SSL 步骤失败",
        DnsAndCertStatus::NsNotSwitched => "NS 还没切换",
        DnsAndCertStatus::ConfigError => "配置有误",
    }
}

/// Run the Cloudflare add flow for every root domain that is in a pool but not pooled yet.
/// Domains whose last delete failed are left alone: they left the pool on purpose and only wait
/// for a delete retry.
pub fn cloudflare_pass(core: &Mutex<Core>) -> CloudflareSummary {
    let pending: Vec<String> = {
        let core = lock(core);
        let storage = core.storage();
        POOLS
            .iter()
            .flat_map(|pool| storage.list_domains_by_pool(*pool).unwrap_or_default())
            .filter(|record| !record.pooled)
            .filter(|record| {
                !matches!(
                    storage.get_cloudflare_metadata(&record.root_domain),
                    Ok(Some(meta)) if meta.status == "delete_failed"
                )
            })
            .map(|record| record.root_domain)
            .collect()
    };

    let mut summary = CloudflareSummary::default();
    for domain in pending {
        let outcome = lock(core).add_cloudflare_domain(&domain);
        if outcome.pooled {
            tracing::info!(
                "Cloudflare：{} 已完成 DNS、SSL 模式和边缘证书，入池",
                domain
            );
            summary.pooled += 1;
        } else if outcome.status == DnsAndCertStatus::NsNotSwitched {
            let ns = outcome.ns_records.unwrap_or_default().join("、");
            tracing::info!(
                "Cloudflare：{} 的 NS 还没切到 Cloudflare，请在注册商把 NS 改成 {}，切好后会自动继续",
                domain,
                ns
            );
            summary.waiting_for_ns += 1;
        } else {
            tracing::warn!(
                "Cloudflare：{} 没有入池（{}，停在 {}）：{}",
                domain,
                status_zh(outcome.status),
                outcome
                    .failed_step
                    .map(|s| s.label().to_string())
                    .unwrap_or_else(|| "无".to_string()),
                outcome.reason.unwrap_or_default()
            );
            summary.failed += 1;
        }
    }
    summary
}

fn interval_from_settings(
    settings: &PluginSettings,
    name: &str,
    default: u64,
    min: u64,
) -> Duration {
    let secs = match settings.lookup(name) {
        Some(v) => match v.trim().parse::<u64>() {
            Ok(n) if n >= min => n,
            _ => {
                tracing::warn!(
                    "{} 的值 {:?} 无效（要大于等于 {} 的整数秒），已改用默认值 {} 秒",
                    name,
                    v,
                    min,
                    default
                );
                default
            }
        },
        None => default,
    };
    Duration::from_secs(secs)
}

fn monitor_interval(settings: &PluginSettings) -> Duration {
    interval_from_settings(
        settings,
        ENV_MONITOR_INTERVAL,
        DEFAULT_MONITOR_INTERVAL_SECS,
        MIN_MONITOR_INTERVAL_SECS,
    )
}

fn cloudflare_interval(settings: &PluginSettings) -> Duration {
    interval_from_settings(
        settings,
        ENV_CLOUDFLARE_INTERVAL,
        DEFAULT_CLOUDFLARE_INTERVAL_SECS,
        MIN_CLOUDFLARE_INTERVAL_SECS,
    )
}

fn target_interval(settings: &PluginSettings) -> Duration {
    interval_from_settings(
        settings,
        ENV_TARGET_CHECK_INTERVAL,
        DEFAULT_TARGET_CHECK_SECS,
        MIN_TARGET_CHECK_SECS,
    )
}

/// What one target round did
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TargetSummary {
    pub checked: usize,
    pub down: usize,
}

/// 探测所有启用的目标网址，把最近一次结果写进 `target_status`。每条单独探测、单独保存，
/// 一条失败不影响其它条。
pub fn target_pass(core: &Mutex<Core>) -> TargetSummary {
    let targets = {
        let core = lock(core);
        core.storage().list_enabled_targets().unwrap_or_default()
    };
    let mut summary = TargetSummary::default();
    for target in targets {
        let at = crate::core::probe_now();
        let record = crate::core::probe(&target.link).into_record(target.id, at);
        summary.checked += 1;
        if record.status == crate::storage::TargetHealth::Down {
            summary.down += 1;
        }
        if let Err(e) = lock(core).storage_mut().save_target_status(&record) {
            tracing::warn!("目标网址 {} 的检测结果没有保存：{}", target.link, e);
        }
    }
    summary
}

/// Whether a round may run now: the admin has not stopped the plugin and its configuration is
/// complete. A round that may not run is logged and remembered for the plugin page.
fn round_allowed(
    core: &Mutex<Core>,
    plugin: &str,
    label: &str,
    status_of: fn(&PluginSettings) -> PluginStatus,
) -> bool {
    let (enabled, settings) = {
        let core = lock(core);
        (
            core.plugin_enabled(plugin),
            core.plugin_host().settings().clone(),
        )
    };
    if !enabled {
        tracing::info!("{}插件已在后台停用，这一轮跳过", label);
        settings.record_run(plugin, true, true, "插件已停用，这一轮跳过");
        return false;
    }
    if let PluginStatus::Disabled(reason) = status_of(&settings) {
        tracing::warn!("{}插件配置不完整，这一轮跳过：{}", label, reason);
        settings.record_run(
            plugin,
            false,
            true,
            format!("配置不完整，这一轮跳过：{}", reason),
        );
        return false;
    }
    true
}

fn monitor_status_now(settings: &PluginSettings) -> PluginStatus {
    monitor_status(|name| settings.lookup(name))
}

fn cloudflare_status_now(settings: &PluginSettings) -> PluginStatus {
    cloudflare_status(|name| settings.lookup(name))
}

/// One timer round of the monitor: `None` when it was skipped
pub fn monitor_round(core: &Mutex<Core>) -> Option<MonitorSummary> {
    if !round_allowed(core, PLUGIN_MONITOR, "拨测监测", monitor_status_now) {
        return None;
    }
    let summary = monitor_pass(core);
    tracing::info!(
        "拨测一轮完成：上报 {} 个，失败 {} 个",
        summary.reported,
        summary.failed
    );
    let settings = lock(core).plugin_host().settings().clone();
    settings.record_run(
        PLUGIN_MONITOR,
        summary.failed == 0,
        false,
        format!("上报 {} 个，失败 {} 个", summary.reported, summary.failed),
    );
    Some(summary)
}

/// One timer round of the Cloudflare plugin: `None` when it was skipped
pub fn cloudflare_round(core: &Mutex<Core>) -> Option<CloudflareSummary> {
    if !round_allowed(core, PLUGIN_CLOUDFLARE, "Cloudflare", cloudflare_status_now) {
        return None;
    }
    let summary = cloudflare_pass(core);
    let text = if summary == CloudflareSummary::default() {
        "没有待处理的根域名".to_string()
    } else {
        tracing::info!(
            "Cloudflare 一轮完成：入池 {} 个，等待切换 NS {} 个，失败 {} 个",
            summary.pooled,
            summary.waiting_for_ns,
            summary.failed
        );
        format!(
            "入池 {} 个，等待切换 NS {} 个，失败 {} 个",
            summary.pooled, summary.waiting_for_ns, summary.failed
        )
    };
    let settings = lock(core).plugin_host().settings().clone();
    settings.record_run(PLUGIN_CLOUDFLARE, summary.failed == 0, false, text);
    Some(summary)
}

/// Run `round` on a blocking thread, then wait the interval that is current at that moment, and
/// repeat; the first round runs at once. The plugins use blocking HTTP clients, so they must
/// stay off the async worker threads. The interval is read again after every round, so a new
/// value saved in the admin is used from the next wait on.
fn spawn_periodic<T, F>(
    name: &'static str,
    interval_of: fn(&PluginSettings) -> Duration,
    core: SharedCore,
    round: F,
) -> JoinHandle<()>
where
    T: Send + 'static,
    F: Fn(&Mutex<Core>) -> T + Send + Sync + Clone + 'static,
{
    let settings = lock(&core).plugin_host().settings().clone();
    tokio::spawn(async move {
        loop {
            let core = core.clone();
            let round = round.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || round(&core)).await {
                tracing::error!("{} 的定时任务异常退出：{}", name, e);
            }
            tokio::time::sleep(interval_of(&settings)).await;
        }
    })
}

/// Start the plugin timers. Both always start; a round of a plugin that is stopped or not
/// configured is skipped and logged.
pub fn start_plugins(core: SharedCore) -> Vec<JoinHandle<()>> {
    let settings = lock(&core).plugin_host().settings().clone();
    tracing::info!(
        "拨测监测插件定时任务已启动，每 {} 秒一轮；Cloudflare 插件每 {} 秒一轮（间隔可在后台改）；网址检测每 {} 秒一轮",
        monitor_interval(&settings).as_secs(),
        cloudflare_interval(&settings).as_secs(),
        target_interval(&settings).as_secs()
    );
    vec![
        spawn_periodic("拨测监测", monitor_interval, core.clone(), monitor_round),
        spawn_periodic(
            "Cloudflare",
            cloudflare_interval,
            core.clone(),
            cloudflare_round,
        ),
        spawn_periodic("网址检测", target_interval, core, target_pass),
    ]
}

#[cfg(test)]
mod tests;
