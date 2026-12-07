//! Handlers of `/api/v1` for short links and domains. They call the same checks and storage
//! functions as the admin, so the API and the admin page enforce one set of rules.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, Uri};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::api_v1::{ApiAuth, ApiBody, ApiError};
use super::handlers::{
    build_domain_views, build_url_view, build_url_views, create_url_view, update_url_view,
    AppState, UrlRequest, UrlView,
};
use crate::storage::{Bucket, DomainPool, UrlRecord};

/// Any other path under `/api/v1`: a JSON 404 in the API's error shape (a bad key still gets 401 first)
pub async fn unknown(_auth: ApiAuth, uri: Uri) -> ApiError {
    ApiError::not_found(format!("没有这个接口：{}", uri.path()))
}

pub(super) fn parse_id(raw: &str) -> Result<i64, ApiError> {
    raw.parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| ApiError::invalid(format!("编号「{}」不是有效的正整数", raw)))
}

/// Body of create and patch. On create a missing field fails the same check the admin form
/// fails (422); on patch a missing field keeps the stored value.
#[derive(Debug, Default, Deserialize)]
pub struct UrlBody {
    name: Option<String>,
    link: Option<String>,
    note: Option<String>,
    entry_domain: Option<String>,
    transit_layers: Option<i32>,
    exit_mode: Option<String>,
    transit_page_override: Option<String>,
    exit_page_override: Option<String>,
    categories: Option<Vec<i64>>,
    /// The whole target list, in the order the targets are tried
    targets: Option<Vec<super::handlers::TargetSpec>>,
    target_mode: Option<String>,
    open_mode: Option<String>,
    prefix_length: Option<i32>,
}

impl UrlBody {
    fn for_create(self) -> UrlRequest {
        UrlRequest {
            name: self.name.unwrap_or_default(),
            link: self.link.unwrap_or_default(),
            note: self.note,
            entry_domain: self.entry_domain.unwrap_or_default(),
            transit_layers: self.transit_layers,
            exit_mode: self.exit_mode,
            transit_page_override: self.transit_page_override,
            exit_page_override: self.exit_page_override,
            categories: self.categories,
            targets: self.targets,
            target_mode: self.target_mode,
            open_mode: self.open_mode,
            prefix_length: self.prefix_length,
        }
    }

    /// The stored link with this body laid over it. Categories and targets stay alone unless
    /// given: a patch that does not name them must not replace them.
    fn laid_over(self, cur: UrlRecord) -> UrlRequest {
        UrlRequest {
            name: self.name.unwrap_or(cur.name),
            link: self.link.unwrap_or(cur.link),
            note: self.note.or(cur.note),
            entry_domain: self.entry_domain.unwrap_or(cur.entry_domain),
            transit_layers: Some(self.transit_layers.unwrap_or(cur.transit_layers)),
            exit_mode: Some(self.exit_mode.unwrap_or_else(|| cur.exit_mode.to_string())),
            transit_page_override: Some(
                self.transit_page_override
                    .unwrap_or_else(|| cur.transit_page_override.to_string()),
            ),
            exit_page_override: Some(
                self.exit_page_override
                    .unwrap_or_else(|| cur.exit_page_override.to_string()),
            ),
            categories: self.categories,
            targets: self.targets,
            target_mode: Some(
                self.target_mode
                    .unwrap_or_else(|| cur.target_mode.to_string()),
            ),
            open_mode: Some(self.open_mode.unwrap_or_else(|| cur.open_mode.to_string())),
            prefix_length: Some(self.prefix_length.unwrap_or(cur.prefix_length)),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub category: Option<i64>,
    /// Search in the name, target link, note and short code
    pub q: Option<String>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
}

pub async fn list_urls(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    caller.require(crate::mcp::tools::READ_URLS)?;
    let public = state.public.clone();
    let ListQuery {
        category,
        q,
        page,
        page_size,
    } = query;
    let mut items = state
        .with_core(move |core| build_url_views(core.storage(), &public, category))
        .await?;
    if let Some(needle) = q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_lowercase)
    {
        items.retain(|url| {
            url.name.to_lowercase().contains(&needle)
                || url.link.to_lowercase().contains(&needle)
                || url
                    .note
                    .as_deref()
                    .is_some_and(|note| note.to_lowercase().contains(&needle))
                || url
                    .short_code
                    .as_deref()
                    .is_some_and(|code| code.to_lowercase().contains(&needle))
        });
    }
    let total = items.len();
    let page = page.unwrap_or(1).max(1);
    let page_size = page_size.unwrap_or(0).clamp(0, 200);
    if page_size > 0 {
        let start = page.saturating_sub(1).saturating_mul(page_size) as usize;
        items = items
            .into_iter()
            .skip(start)
            .take(page_size as usize)
            .collect();
    }
    Ok(Json(
        json!({ "total": total, "page": page, "page_size": page_size, "items": items }),
    ))
}

pub async fn create_url(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    ApiBody(body): ApiBody<UrlBody>,
) -> Result<(StatusCode, Json<UrlView>), ApiError> {
    caller.require(crate::mcp::tools::WRITE_URLS)?;
    let public = state.public.clone();
    let req = body.for_create();
    let view = state
        .with_core(move |core| create_url_view(core.storage_mut(), &public, &req))
        .await?;
    Ok((StatusCode::CREATED, Json(view)))
}

pub async fn get_url(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    Path(raw): Path<String>,
) -> Result<Json<UrlView>, ApiError> {
    caller.require(crate::mcp::tools::READ_URLS)?;
    let id = parse_id(&raw)?;
    let public = state.public.clone();
    let view = state
        .with_core(move |core| build_url_view(core.storage(), &public, id))
        .await?;
    Ok(Json(view))
}

pub async fn patch_url(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    Path(raw): Path<String>,
    ApiBody(body): ApiBody<UrlBody>,
) -> Result<Json<UrlView>, ApiError> {
    caller.require(crate::mcp::tools::WRITE_URLS)?;
    let id = parse_id(&raw)?;
    let public = state.public.clone();
    let view = state
        .with_core(move |core| {
            let storage = core.storage_mut();
            let req = body.laid_over(storage.get_url(id)?);
            update_url_view(storage, &public, id, &req)
        })
        .await?;
    Ok(Json(view))
}

#[derive(Debug, Deserialize)]
pub struct RotateBody {
    link: Option<String>,
}

/// Point the link at a new target. The number and the short code stay; the old target comes
/// back as `previous_link`.
pub async fn rotate_url(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    Path(raw): Path<String>,
    ApiBody(body): ApiBody<RotateBody>,
) -> Result<Json<Value>, ApiError> {
    caller.require(crate::mcp::tools::WRITE_URLS)?;
    let id = parse_id(&raw)?;
    let public = state.public.clone();
    let (view, previous) = state
        .with_core(move |core| {
            let storage = core.storage_mut();
            let current = storage.get_url(id)?;
            let previous = current.link.clone();
            let only_link = UrlBody {
                link: Some(body.link.unwrap_or_default()),
                ..UrlBody::default()
            };
            let req = only_link.laid_over(current);
            Ok((update_url_view(storage, &public, id, &req)?, previous))
        })
        .await?;
    let mut out = serde_json::to_value(view).unwrap_or(Value::Null);
    out["previous_link"] = json!(previous);
    out["rotated"] = json!(true);
    Ok(Json(out))
}

pub async fn delete_url(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    Path(raw): Path<String>,
) -> Result<Json<Value>, ApiError> {
    caller.require(crate::mcp::tools::WRITE_URLS)?;
    let id = parse_id(&raw)?;
    state
        .with_core(move |core| Ok(core.storage_mut().delete_url(id)?))
        .await?;
    Ok(Json(json!({ "deleted": true, "id": id })))
}

#[derive(Debug, Deserialize)]
pub struct StatsQuery {
    /// Kept as text so a bad value is a 422 `invalid`, not the framework's plain 400
    pub days: Option<String>,
}

/// Visits of one short link per day over the last `days` days (default 7, at most 366),
/// today included. Days are days of the operator's time zone.
pub async fn url_stats(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    Path(raw): Path<String>,
    Query(query): Query<StatsQuery>,
) -> Result<Json<Value>, ApiError> {
    caller.require(crate::mcp::tools::READ_STATS)?;
    let id = parse_id(&raw)?;
    let days = match query
        .days
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        None => 7,
        Some(text) => text
            .parse::<i64>()
            .ok()
            .filter(|d| (1..=366).contains(d))
            .ok_or_else(|| ApiError::invalid("days 必须是 1 到 366 之间的整数"))?,
    };
    let today = crate::stats::local_date(crate::stats::now_unix(), crate::stats::tz_offset_hours());
    let first = today - time::Duration::days(days - 1);
    let from = crate::stats::day_string(first);
    let to = crate::stats::day_string(today);
    let out = state
        .with_core(move |core| {
            let storage = core.storage();
            let url = storage.get_url(id)?;
            let counts = storage.url_daily_counts(id, &from, &to)?;
            let mut rows = Vec::new();
            let mut total = Bucket::default();
            let mut day = first;
            while day <= today {
                let key = crate::stats::day_string(day);
                let b = counts.get(&key).copied().unwrap_or_default();
                total.human += b.human;
                total.bot += b.bot;
                total.visitors += b.visitors;
                rows.push(json!({
                    "day": key,
                    "human": b.human,
                    "bot": b.bot,
                    "visitors": b.visitors,
                    "total": b.total(),
                }));
                day += time::Duration::days(1);
            }
            Ok(json!({
                "id": id,
                "name": url.name,
                "timezone": crate::stats::tz_label(crate::stats::tz_offset_hours()),
                "from": from,
                "to": to,
                "days": rows,
                "total": total,
            }))
        })
        .await?;
    Ok(Json(out))
}

#[derive(Debug, Deserialize)]
pub struct DomainsQuery {
    pub pool: Option<String>,
}

pub async fn list_domains(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    Query(query): Query<DomainsQuery>,
) -> Result<Json<Value>, ApiError> {
    caller.require(crate::mcp::tools::READ_DOMAINS)?;
    let pool = match query.pool.as_deref() {
        None | Some("") => None,
        Some(p) => Some(
            p.parse::<DomainPool>()
                .map_err(|_| ApiError::invalid("pool 只能是 entry、transit 或 exit"))?,
        ),
    };
    let items = state
        .with_core(move |core| build_domain_views(core.storage(), pool))
        .await?;
    Ok(Json(json!({ "total": items.len(), "items": items })))
}

/// Who the key is and what it may do. Needs no permission: every valid key may ask. It never
/// returns the key.
pub async fn context(ApiAuth(caller): ApiAuth) -> Json<Value> {
    Json(json!({
        "key_name": caller.name,
        "permissions": caller.permissions,
        "expires_at": caller.expires_at,
        "version": crate::update::CURRENT_VERSION,
    }))
}
