//! Admin endpoints for API keys and the call log: list, make (with permissions and an optional
//! expiry), enable or disable, delete, and read the log. The plain text of a key is in the answer
//! of `create_key` and nowhere else; the list never carries it.

use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::handlers::{ApiJson, AppState, Authed};
use super::{validate, AdminError};
use crate::storage::{ApiCallFilter, ApiKeyRecord, ALL_PERMISSIONS};

const KEY_GONE: &str = "这把密钥不存在，可能已被删除";

/// What a key made without choosing permissions gets: reading only. Writing has to be chosen.
const DEFAULT_PERMISSIONS: [&str; 3] = ["urls:read", "stats:read", "domains:read"];

pub async fn list_keys(
    _auth: Authed,
    State(state): State<AppState>,
) -> Result<Json<Vec<ApiKeyRecord>>, AdminError> {
    let keys = state
        .with_core(|core| Ok(core.storage().list_api_keys()?))
        .await?;
    Ok(Json(keys))
}

#[derive(Debug, Deserialize)]
pub struct CreateKeyRequest {
    pub name: String,
    /// Missing means the read permissions only
    pub permissions: Option<Vec<String>>,
    /// Unix seconds; missing means the key never expires
    pub expires_at: Option<i64>,
}

fn check_permissions(requested: Option<Vec<String>>) -> Result<Vec<String>, AdminError> {
    let chosen: Vec<String> = match requested {
        None => DEFAULT_PERMISSIONS.iter().map(|p| p.to_string()).collect(),
        Some(list) => list,
    };
    if let Some(bad) = chosen
        .iter()
        .find(|p| !ALL_PERMISSIONS.contains(&p.as_str()))
    {
        return Err(AdminError::InvalidInput(format!(
            "不认识的权限「{}」，可选：{}",
            bad,
            ALL_PERMISSIONS.join("、")
        )));
    }
    // fixed order, no repeats
    let ordered: Vec<String> = ALL_PERMISSIONS
        .iter()
        .copied()
        .filter(|p| chosen.iter().any(|c| c.as_str() == *p))
        .map(str::to_string)
        .collect();
    if ordered.is_empty() {
        return Err(AdminError::InvalidInput("至少要选一项权限".to_string()));
    }
    Ok(ordered)
}

fn check_expiry(expires_at: Option<i64>) -> Result<(), AdminError> {
    if expires_at.is_some_and(|at| at <= crate::stats::now_unix()) {
        return Err(AdminError::InvalidInput("过期时间必须晚于现在".to_string()));
    }
    Ok(())
}

pub async fn create_key(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(req): ApiJson<CreateKeyRequest>,
) -> Result<Json<Value>, AdminError> {
    let name = validate::name(&req.name, "密钥名称").map_err(AdminError::InvalidInput)?;
    let permissions = check_permissions(req.permissions)?;
    let expires_at = req.expires_at;
    check_expiry(expires_at)?;
    let (record, key) = state
        .with_core(move |core| {
            Ok(core
                .storage_mut()
                .create_api_key(&name, &permissions, expires_at)?)
        })
        .await?;
    Ok(Json(json!({
        "id": record.id,
        "name": record.name,
        "prefix": record.prefix,
        "permissions": record.permissions,
        "expires_at": record.expires_at,
        "created_at": record.created_at,
        "key": key,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateKeyRequest {
    name: Option<String>,
    permissions: Option<Vec<String>>,
    #[serde(default, deserialize_with = "read_expiry")]
    expires_at: Option<Option<i64>>,
}

// 只有请求明确包含 expires_at 时才进入这里，JSON null 表示改为长期有效。
fn read_expiry<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(deserializer).map(Some)
}

pub async fn update_key(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<UpdateKeyRequest>,
) -> Result<Json<Value>, AdminError> {
    let name = req
        .name
        .as_deref()
        .map(|name| validate::name(name, "密钥名称"))
        .transpose()
        .map_err(AdminError::InvalidInput)?;
    let permissions = req
        .permissions
        .map(|list| check_permissions(Some(list)))
        .transpose()?;
    if let Some(expiry) = req.expires_at {
        check_expiry(expiry)?;
    } else if name.is_none() && permissions.is_none() {
        return Err(AdminError::InvalidInput("请选择要修改的内容".to_string()));
    }
    let found = state
        .with_core(move |core| {
            Ok(core.storage_mut().update_api_key(
                id,
                name.as_deref(),
                permissions.as_deref(),
                req.expires_at,
            )?)
        })
        .await?;
    if !found {
        return Err(AdminError::InvalidInput(KEY_GONE.to_string()));
    }
    Ok(Json(json!({ "success": true })))
}

#[derive(Debug, Deserialize)]
pub struct DisabledRequest {
    pub disabled: bool,
}

pub async fn set_disabled(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<DisabledRequest>,
) -> Result<Json<Value>, AdminError> {
    let found = state
        .with_core(move |core| Ok(core.storage_mut().set_api_key_disabled(id, req.disabled)?))
        .await?;
    if !found {
        return Err(AdminError::InvalidInput(KEY_GONE.to_string()));
    }
    Ok(Json(json!({ "success": true })))
}

pub async fn delete_key(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, AdminError> {
    let found = state
        .with_core(move |core| Ok(core.storage_mut().delete_api_key(id)?))
        .await?;
    if !found {
        return Err(AdminError::InvalidInput(KEY_GONE.to_string()));
    }
    Ok(Json(json!({ "success": true })))
}

#[derive(Debug, Deserialize)]
pub struct CallsQuery {
    pub key_id: Option<i64>,
    /// `mcp` or `api`
    pub channel: Option<String>,
    /// `ok` or `fail`
    pub result: Option<String>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
}

/// One page of the call log, newest first. Metadata only: no key and no request body.
pub async fn list_calls(
    _auth: Authed,
    State(state): State<AppState>,
    Query(query): Query<CallsQuery>,
) -> Result<Json<Value>, AdminError> {
    let channel = match query.channel.as_deref() {
        None | Some("") => None,
        Some(c @ ("mcp" | "api")) => Some(c.to_string()),
        Some(_) => {
            return Err(AdminError::InvalidInput(
                "通道只能是 mcp 或 api".to_string(),
            ))
        }
    };
    let ok = match query.result.as_deref() {
        None | Some("") => None,
        Some("ok") => Some(true),
        Some("fail") => Some(false),
        Some(_) => {
            return Err(AdminError::InvalidInput(
                "结果只能是 ok 或 fail".to_string(),
            ))
        }
    };
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(20).clamp(1, 100);
    let filter = ApiCallFilter {
        key_id: query.key_id,
        channel,
        ok,
    };
    let (total, items) = state
        .with_core(move |core| Ok(core.storage().list_api_calls(&filter, page, page_size)?))
        .await?;
    Ok(Json(json!({
        "total": total,
        "page": page,
        "page_size": page_size,
        "items": items,
    })))
}
