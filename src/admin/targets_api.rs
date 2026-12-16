//! 「网址状态」页的接口：列出所有目标网址的检测结果，重测单个或全部。
//! 页面和接口读的是同一份候选地址检测结果。

use axum::extract::{Path, Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::handlers::{AppState, Authed};
use super::AdminError;
use crate::storage::{TargetHealth, TargetStatusRecord};

/// 一行检测结果，页面和接口共用
#[derive(Debug, Serialize)]
pub struct TargetStatusView {
    pub id: i64,
    pub candidate_id: i64,
    pub url_id: i64,
    pub url_name: String,
    pub link: String,
    pub weight: i32,
    pub enabled: bool,
    pub vpn_required: bool,
    /// available / slow / down / unknown
    pub status: String,
    pub status_label: String,
    pub http_status: Option<i32>,
    pub latency_ms: Option<i64>,
    pub checked_at: Option<i64>,
    pub error: Option<String>,
}

fn to_view(row: &crate::storage::TargetRow) -> TargetStatusView {
    let (status, http_status, latency_ms, checked_at, error) = match &row.status {
        Some(s) => (
            s.status,
            s.http_status,
            s.latency_ms,
            Some(s.checked_at / 1_000_000_000),
            s.error.clone(),
        ),
        None => (TargetHealth::None, None, None, None, None),
    };
    TargetStatusView {
        id: row.target.id,
        candidate_id: row.candidate_id,
        url_id: row.url_id,
        url_name: row.url_name.clone(),
        link: row.target.link.clone(),
        weight: row.target.weight,
        enabled: row.target.enabled,
        vpn_required: row.target.vpn_required,
        status: status.as_str().to_string(),
        status_label: status.label().to_string(),
        http_status,
        latency_ms,
        checked_at,
        error,
    }
}

/// 所有目标网址的检测结果，可按状态筛选
pub async fn list_status(
    _auth: Authed,
    State(state): State<AppState>,
    Query(query): Query<StatusQuery>,
) -> Result<Json<Value>, AdminError> {
    let filter = query.status.clone().filter(|s| !s.is_empty());
    let views = state
        .with_core(move |core| {
            let rows = core.storage().target_rows()?;
            Ok(rows.iter().map(to_view).collect::<Vec<_>>())
        })
        .await?;
    let items: Vec<TargetStatusView> = match filter.as_deref() {
        None => views,
        Some(status) => views.into_iter().filter(|v| v.status == status).collect(),
    };
    Ok(Json(json!({ "total": items.len(), "items": items })))
}

#[derive(Debug, Deserialize)]
pub struct StatusQuery {
    pub status: Option<String>,
}

/// 在阻塞线程上探测一批目标，再把结果写回库里
async fn probe_and_save(
    state: &AppState,
    links: Vec<crate::storage::Candidate>,
) -> Result<Vec<TargetStatusRecord>, AdminError> {
    if links.is_empty() {
        return Ok(Vec::new());
    }
    let checked: Vec<TargetStatusRecord> = tokio::task::spawn_blocking(move || {
        links.iter().map(crate::core::probe_candidate).collect()
    })
    .await
    .map_err(|_| AdminError::Internal("检测任务异常中断，请重试".to_string()))?;
    let records = checked.clone();
    state
        .with_core(move |core| {
            for record in &records {
                core.storage_mut().save_target_status(record)?;
            }
            Ok(())
        })
        .await?;
    Ok(checked)
}

#[derive(Deserialize)]
pub struct CheckQuery {
    candidate: Option<i64>,
}

/// 手动重测一个候选，旧页面省略编号时重测主地址。
pub async fn check_one(
    _auth: Authed,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<CheckQuery>,
) -> Result<Json<Value>, AdminError> {
    let candidate = state
        .with_core(move |core| Ok(core.storage().get_candidate(id, query.candidate)?))
        .await?;
    let candidate_id = candidate.id;
    probe_and_save(&state, vec![candidate]).await?;
    let view = state
        .with_core(move |core| {
            let rows = core.storage().target_rows()?;
            Ok(rows
                .iter()
                .find(|row| row.candidate_id == candidate_id)
                .map(to_view))
        })
        .await?;
    match view {
        Some(view) => Ok(Json(serde_json::to_value(view).unwrap_or(Value::Null))),
        None => Err(crate::storage::StorageError::TargetNotFound(id).into()),
    }
}

/// 手动重测全部启用的目标
pub async fn check_all(
    _auth: Authed,
    State(state): State<AppState>,
) -> Result<Json<Value>, AdminError> {
    let links = state
        .with_core(|core| Ok(core.storage().enabled_candidates()?))
        .await?;
    let total = links.len();
    let results = probe_and_save(&state, links).await?;
    let down = results
        .iter()
        .filter(|r| r.status == TargetHealth::Down)
        .count();
    Ok(Json(json!({ "checked": total, "down": down })))
}
