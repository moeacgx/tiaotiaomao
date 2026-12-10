//! Admin API of plugin management: the cards, the settings of each plugin, the enable switch
//! and the Cloudflare token check.
//!
//! Priority of a value: admin setting, then environment variable, then missing. A secret is
//! never sent back (see `plugin_view.rs`) and never written to the log. An empty value in a
//! save request means "leave it as it is"; clearing is its own call and makes the plugin fall
//! back to the environment variable.

use std::collections::HashMap;
use std::net::IpAddr;

use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::admin::handlers::{ApiJson, AppState, Authed};
use crate::admin::plugin_view::{
    all_cards, build_fields, fields_for, plugin_card, FieldView, PluginCard,
};
use crate::admin::AdminError;
use crate::plugins::ENV_SOURCE_IP;
use crate::runtime::{ENV_CLOUDFLARE_INTERVAL, MIN_CLOUDFLARE_INTERVAL_SECS, PLUGIN_CLOUDFLARE};

fn unknown_plugin() -> AdminError {
    AdminError::InvalidInput("没有这个插件".to_string())
}

/// A request from a client built before the rename still names its keys `MULTIHOP_*`. The new
/// name wins when both are sent; nothing is silently dropped.
fn rename_old_keys(input: &HashMap<String, Option<String>>) -> HashMap<String, Option<String>> {
    let mut out: HashMap<String, Option<String>> = HashMap::with_capacity(input.len());
    for (key, value) in input {
        let name = crate::env_compat::renamed(key).unwrap_or_else(|| key.clone());
        out.entry(name).or_insert_with(|| value.clone());
    }
    out
}

/// Check what the admin typed. Returns the values to store (trimmed, non-empty), or every
/// problem in Chinese. Nothing is stored unless all values pass. A message never repeats a
/// secret. A request that still uses the pre-rename key (`MULTIHOP_SOURCE_IP`) is accepted and
/// stored under the current name.
pub fn validate_settings(
    plugin: &str,
    input: &HashMap<String, Option<String>>,
) -> Result<Vec<(&'static str, String)>, Vec<String>> {
    let specs = fields_for(plugin).ok_or_else(|| vec!["没有这个插件".to_string()])?;
    let mut input = rename_old_keys(input);
    let mut errors = Vec::new();
    let mut unknown: Vec<&String> = input
        .keys()
        .filter(|k| !specs.iter().any(|s| s.key == k.as_str()))
        .collect();
    unknown.sort();
    for key in unknown {
        errors.push(format!("不认识的设置项「{}」", key));
    }

    let mut accepted = Vec::new();
    for spec in specs {
        let Some(Some(raw)) = input.remove(spec.key) else {
            continue;
        };
        let value = raw.trim();
        if value.is_empty() {
            continue;
        }
        match spec.key {
            ENV_SOURCE_IP => {
                if value.parse::<IpAddr>().is_err() {
                    errors.push(format!("源站 IP「{}」不是合法的 IPv4 或 IPv6 地址", value));
                    continue;
                }
            }
            ENV_CLOUDFLARE_INTERVAL => match value.parse::<i64>() {
                Err(_) => {
                    errors.push("同步间隔必须是整数（秒）".to_string());
                    continue;
                }
                Ok(n) if n < MIN_CLOUDFLARE_INTERVAL_SECS as i64 => {
                    errors.push(format!("同步间隔至少 {} 秒", MIN_CLOUDFLARE_INTERVAL_SECS));
                    continue;
                }
                Ok(_) => {}
            },
            _ => {}
        }
        accepted.push((spec.key, value.to_string()));
    }
    if errors.is_empty() {
        Ok(accepted)
    } else {
        Err(errors)
    }
}

#[derive(Debug, Serialize)]
pub struct PluginsResponse {
    pub plugins: Vec<PluginCard>,
}

pub async fn list_plugins(
    _auth: Authed,
    State(state): State<AppState>,
) -> Result<Json<PluginsResponse>, AdminError> {
    let plugins = state.with_core(|core| Ok(all_cards(core))).await?;
    Ok(Json(PluginsResponse { plugins }))
}

#[derive(Debug, Deserialize)]
pub struct EnabledRequest {
    pub enabled: bool,
}

pub async fn set_plugin_enabled(
    _auth: Authed,
    State(state): State<AppState>,
    Path(plugin): Path<String>,
    ApiJson(req): ApiJson<EnabledRequest>,
) -> Result<Json<PluginCard>, AdminError> {
    let card = state
        .with_core(move |core| {
            if fields_for(&plugin).is_none() {
                return Err(unknown_plugin());
            }
            core.storage_mut()
                .set_plugin_enabled(&plugin, req.enabled)?;
            tracing::info!(
                "插件 {} 已在后台{}",
                plugin,
                if req.enabled { "启用" } else { "停用" }
            );
            plugin_card(core, &plugin).ok_or_else(unknown_plugin)
        })
        .await?;
    Ok(Json(card))
}

#[derive(Debug, Serialize)]
pub struct SettingsResponse {
    pub plugin: String,
    pub card: PluginCard,
    pub fields: Vec<FieldView>,
    /// Keys written by this call (empty for a plain read)
    pub saved: Vec<String>,
}

fn settings_response(
    core: &crate::core::Core,
    plugin: &str,
    saved: Vec<String>,
) -> Result<SettingsResponse, AdminError> {
    Ok(SettingsResponse {
        plugin: plugin.to_string(),
        card: plugin_card(core, plugin).ok_or_else(unknown_plugin)?,
        fields: build_fields(core.plugin_host().settings(), plugin),
        saved,
    })
}

pub async fn get_plugin_settings(
    _auth: Authed,
    State(state): State<AppState>,
    Path(plugin): Path<String>,
) -> Result<Json<SettingsResponse>, AdminError> {
    let out = state
        .with_core(move |core| settings_response(core, &plugin, Vec::new()))
        .await?;
    Ok(Json(out))
}

#[derive(Debug, Deserialize)]
pub struct SaveRequest {
    pub settings: HashMap<String, Option<String>>,
}

pub async fn save_plugin_settings(
    _auth: Authed,
    State(state): State<AppState>,
    Path(plugin): Path<String>,
    ApiJson(req): ApiJson<SaveRequest>,
) -> Result<Json<SettingsResponse>, AdminError> {
    let accepted = validate_settings(&plugin, &req.settings)
        .map_err(|errors| AdminError::InvalidInput(errors.join("；")))?;
    let out = state
        .with_core(move |core| {
            let mut saved = Vec::new();
            for (key, value) in &accepted {
                core.set_plugin_setting(&plugin, key, Some(value))?;
                saved.push(key.to_string());
            }
            if !saved.is_empty() {
                // the names only, never the values
                tracing::info!("插件 {} 的后台设置已保存：{}", plugin, saved.join("、"));
            }
            settings_response(core, &plugin, saved)
        })
        .await?;
    Ok(Json(out))
}

/// Clear one admin setting: the plugin reads the environment variable again
pub async fn clear_plugin_setting(
    _auth: Authed,
    State(state): State<AppState>,
    Path((plugin, key)): Path<(String, String)>,
) -> Result<Json<SettingsResponse>, AdminError> {
    let out = state
        .with_core(move |core| {
            let known = fields_for(&plugin)
                .map(|specs| specs.iter().any(|s| s.key == key))
                .unwrap_or(false);
            if !known {
                return Err(AdminError::InvalidInput("没有这个设置项".to_string()));
            }
            core.set_plugin_setting(&plugin, &key, None)?;
            tracing::info!("插件 {} 的后台设置 {} 已清除，改读环境变量", plugin, key);
            settings_response(core, &plugin, Vec::new())
        })
        .await?;
    Ok(Json(out))
}

#[derive(Debug, Serialize)]
pub struct VerifyResponse {
    pub ok: bool,
    /// Chinese text; the raw answer of Cloudflare is never shown
    pub message: String,
}

/// Ask Cloudflare (GET /user/tokens/verify) whether the token in use is valid
pub async fn verify_cloudflare(
    _auth: Authed,
    State(state): State<AppState>,
) -> Result<Json<VerifyResponse>, AdminError> {
    let out = state
        .with_core(|core| {
            Ok(match core.plugin_host().cloudflare().verify_connection() {
                Ok(()) => VerifyResponse {
                    ok: true,
                    message: "连接成功：Cloudflare 接受了当前的 API 令牌".to_string(),
                },
                Err(e) => {
                    tracing::warn!("Cloudflare 测试连接失败：{:?}", e);
                    VerifyResponse {
                        ok: false,
                        message: format!("连接失败：{}", e.message()),
                    }
                }
            })
        })
        .await?;
    Ok(Json(out))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetectSourceIpRequest {}

#[derive(Serialize)]
pub struct DetectSourceIpResponse {
    ip: IpAddr,
}

pub async fn detect_source_ip(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(_): ApiJson<DetectSourceIpRequest>,
) -> Result<Response, AdminError> {
    let ip = state.source_ip_detector.detect().await.ok_or_else(|| {
        AdminError::Upstream("无法获取服务器的公网出口地址，请重试或手动填写。".to_string())
    })?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(DetectSourceIpResponse { ip }),
    )
        .into_response())
}

#[allow(dead_code)]
const _CLOUDFLARE: &str = PLUGIN_CLOUDFLARE;
