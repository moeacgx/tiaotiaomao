//! Plugin management views: the cards of the plugin page and the settings fields of each
//! plugin, with where every value comes from (admin settings, environment, or unset).
//! The API handlers are in `plugin_api.rs`.
//!
//! A secret never leaves the server: its view carries only "已设置（末 4 位 xxxx）".

use std::net::IpAddr;

use serde::Serialize;

use crate::core::Core;
use crate::plugins::settings::mask_secret;
use crate::plugins::{
    PluginSettings, Source, ENV_ACCOUNT_ID, ENV_API_TOKEN, ENV_BOCE_API_KEY, ENV_SOURCE_IP,
};
use crate::runtime::{ENV_CLOUDFLARE_INTERVAL, PLUGIN_CLOUDFLARE, PLUGIN_MONITOR};

pub struct FieldSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub secret: bool,
    pub numeric: bool,
    /// The plugin cannot run without it
    pub required: bool,
}

pub const CLOUDFLARE_FIELDS: [FieldSpec; 4] = [
    FieldSpec {
        key: ENV_API_TOKEN,
        label: "API 令牌",
        hint: "在 Cloudflare 的「我的个人资料 → API 令牌」创建，要有 Zone、DNS 和 Zone 设置（SSL）的编辑权限",
        secret: true,
        numeric: false,
        required: true,
    },
    FieldSpec {
        key: ENV_ACCOUNT_ID,
        label: "账号 ID",
        hint: "新建 Zone 时用，在 Cloudflare 账号概览页可以复制",
        secret: false,
        numeric: false,
        required: true,
    },
    FieldSpec {
        key: ENV_SOURCE_IP,
        label: "源站 IP",
        hint: "被代理的 @ 和 * 记录指向的地址，IPv4 或 IPv6",
        secret: false,
        numeric: false,
        required: true,
    },
    FieldSpec {
        key: ENV_CLOUDFLARE_INTERVAL,
        label: "同步间隔（秒）",
        hint: "多久重试一次旧流程的待接入域名，整数，至少 30，不填按 600 秒",
        secret: false,
        numeric: true,
        required: false,
    },
];

pub const MONITOR_FIELDS: [FieldSpec; 1] = [FieldSpec {
    key: ENV_BOCE_API_KEY,
    label: "拨测接口密钥（BOCE_API_KEY）",
    hint: "拨测官方接口的密钥，按调用计费",
    secret: true,
    numeric: false,
    required: true,
}];

pub const PLUGINS: [(&str, &str, &str); 2] = [
    (
        PLUGIN_MONITOR,
        "域名拨测监测",
        "探测已入池的根域名能不能打开，只上报颜色和原因",
    ),
    (
        PLUGIN_CLOUDFLARE,
        "Cloudflare",
        "接入 DNS，SSL 设为灵活模式并确认边缘证书，都成功根域名才入池",
    ),
];

pub fn fields_for(plugin: &str) -> Option<&'static [FieldSpec]> {
    match plugin {
        PLUGIN_CLOUDFLARE => Some(&CLOUDFLARE_FIELDS),
        PLUGIN_MONITOR => Some(&MONITOR_FIELDS),
        _ => None,
    }
}

#[derive(Debug, Serialize)]
pub struct FieldView {
    pub key: String,
    pub label: String,
    pub hint: String,
    pub secret: bool,
    pub numeric: bool,
    pub required: bool,
    /// "admin", "env" or "unset"
    pub source: String,
    /// "后台设置", "环境变量" or "未设置"
    pub source_label: String,
    pub is_set: bool,
    /// Only the admin setting can be cleared; clearing falls back to the environment
    pub clearable: bool,
    /// A secret: "已设置（末 4 位 xxxx）". Anything else: the value itself.
    pub display: Option<String>,
    #[serde(skip)]
    pub auto_detect_source_ip: bool,
}

fn valid_source_ip(value: Option<&str>) -> bool {
    value.is_some_and(|ip| ip.parse::<IpAddr>().is_ok())
}

pub fn build_fields(settings: &PluginSettings, plugin: &str) -> Vec<FieldView> {
    fields_for(plugin)
        .unwrap_or(&[])
        .iter()
        .map(|spec| {
            let (value, source) = settings.resolve(spec.key);
            let auto_detect_source_ip = spec.key == ENV_SOURCE_IP
                && !valid_source_ip(value.as_deref())
                && !(source == Source::Admin
                    && valid_source_ip(settings.env_value(spec.key).as_deref()));
            let display = value.as_deref().map(|v| {
                if spec.secret {
                    mask_secret(v)
                } else {
                    v.to_string()
                }
            });
            FieldView {
                key: spec.key.to_string(),
                label: spec.label.to_string(),
                hint: spec.hint.to_string(),
                secret: spec.secret,
                numeric: spec.numeric,
                required: spec.required,
                source: match source {
                    Source::Admin => "admin",
                    Source::Env => "env",
                    Source::Unset => "unset",
                }
                .to_string(),
                source_label: source.label().to_string(),
                is_set: value.is_some(),
                clearable: source == Source::Admin,
                display,
                auto_detect_source_ip,
            }
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct RunView {
    pub at: i64,
    pub ok: bool,
    pub skipped: bool,
    pub summary: String,
}

#[derive(Debug, Serialize)]
pub struct PluginCard {
    pub name: String,
    pub label: String,
    pub description: String,
    pub enabled: bool,
    /// Every required value is set and valid
    pub configured: bool,
    /// "ready", "missing" or "disabled"
    pub status: String,
    pub status_label: String,
    /// Labels of the required values that are not set
    pub missing: Vec<String>,
    /// A value is set but cannot be used
    pub problem: Option<String>,
    pub last_run: Option<RunView>,
}

fn missing_labels(settings: &PluginSettings, plugin: &str) -> Vec<String> {
    fields_for(plugin)
        .unwrap_or(&[])
        .iter()
        .filter(|spec| spec.required && settings.lookup(spec.key).is_none())
        .map(|spec| spec.label.to_string())
        .collect()
}

fn problem_of(settings: &PluginSettings, plugin: &str) -> Option<String> {
    if plugin == PLUGIN_CLOUDFLARE {
        if let Some(ip) = settings.lookup(ENV_SOURCE_IP) {
            if ip.parse::<IpAddr>().is_err() {
                return Some("源站 IP 不是合法的 IPv4 或 IPv6 地址".to_string());
            }
        }
    }
    None
}

pub fn plugin_card(core: &Core, plugin: &str) -> Option<PluginCard> {
    let (name, label, description) = PLUGINS.iter().find(|p| p.0 == plugin)?;
    let settings = core.plugin_host().settings();
    let enabled = core.plugin_enabled(name);
    let missing = missing_labels(settings, name);
    let problem = problem_of(settings, name);
    let configured = missing.is_empty() && problem.is_none();
    let (status, status_label) = if !enabled {
        ("disabled", "已停用".to_string())
    } else if !missing.is_empty() {
        ("missing", format!("已启用，缺配置：{}", missing.join("、")))
    } else if let Some(p) = &problem {
        ("missing", format!("已启用，配置有问题：{}", p))
    } else {
        ("ready", "已启用，配置完整".to_string())
    };
    Some(PluginCard {
        name: name.to_string(),
        label: label.to_string(),
        description: description.to_string(),
        enabled,
        configured,
        status: status.to_string(),
        status_label,
        missing,
        problem,
        last_run: settings.last_run(name).map(|r| RunView {
            at: r.at,
            ok: r.ok,
            skipped: r.skipped,
            summary: r.summary,
        }),
    })
}

pub fn all_cards(core: &Core) -> Vec<PluginCard> {
    PLUGINS
        .iter()
        .filter_map(|p| plugin_card(core, p.0))
        .collect()
}
