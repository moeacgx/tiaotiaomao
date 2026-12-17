//! The public JSON API under `/api/v1`. Only API keys open it: an admin session cookie does
//! nothing here. Every error is `{error:{code,message}}` with one of the codes `unauthorized`,
//! `forbidden`, `not_found`, `invalid`, `bad_json` (and `conflict` or `internal` when they apply).
//! A key never appears in a log line or in an error message.
//!
//! Every request passes `gate` first. The gate checks the key, keeps a write that carries an
//! `Idempotency-Key` from running twice, and writes the call log. The remote MCP (`/mcp`) makes
//! its tool calls through this same router, so the permissions, the replay rule and the log are
//! the same for both doors.

use axum::{
    async_trait,
    extract::{FromRequest, FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde::de::DeserializeOwned;

use super::handlers::AppState;
use super::{storage_error_message, storage_error_status, AdminError};
use crate::storage::StorageError;

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "缺少或错误的 API 密钥（也可能已禁用或已过期），请在请求头里带上 Authorization: Bearer <密钥> 或 X-API-Key: <密钥>",
        )
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid", message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({ "error": { "code": self.code, "message": self.message } })),
        )
            .into_response()
    }
}

impl From<StorageError> for ApiError {
    fn from(err: StorageError) -> Self {
        let status = storage_error_status(&err);
        let code = match status {
            StatusCode::NOT_FOUND => "not_found",
            StatusCode::CONFLICT => "conflict",
            _ => "internal",
        };
        // database details are logged by storage_error_message, never sent out
        Self::new(status, code, storage_error_message(&err))
    }
}

impl From<AdminError> for ApiError {
    fn from(err: AdminError) -> Self {
        match err {
            AdminError::Storage(e) => e.into(),
            AdminError::InvalidInput(m) => Self::invalid(m),
            AdminError::Conflict(m) => Self::new(StatusCode::CONFLICT, "conflict", m),
            AdminError::Auth(_) => Self::unauthorized(),
            AdminError::Forbidden(m) => Self::new(StatusCode::FORBIDDEN, "forbidden", m),
            AdminError::Upstream(m) => Self::new(StatusCode::BAD_GATEWAY, "upstream", m),
            AdminError::Internal(m) => Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", m),
        }
    }
}

/// The key a request presents: `Authorization: Bearer <key>`, else `X-API-Key: <key>`
fn presented_key(headers: &HeaderMap) -> Option<String> {
    if let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let value = value.trim();
        if value
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("bearer "))
        {
            let key = value[7..].trim();
            if !key.is_empty() {
                return Some(key.to_string());
            }
        }
    }
    headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// Who is calling, once the key has been accepted
#[derive(Debug, Clone)]
pub struct Caller {
    pub key_id: i64,
    pub name: String,
    pub permissions: Vec<String>,
    pub expires_at: Option<i64>,
}

impl Caller {
    /// 403 `forbidden` unless the key holds `permission`
    pub fn require(&self, permission: &str) -> Result<(), ApiError> {
        if self.permissions.iter().any(|p| p == permission) {
            return Ok(());
        }
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            format!(
                "这把密钥没有「{}」权限。请在后台「API 与 MCP」的「调用密钥」里新建带这项权限的密钥",
                permission
            ),
        ))
    }
}

/// Which door a call came in by. The remote MCP sets it on the requests it makes to the API
/// itself; a client cannot, because it is not a header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Api,
    Mcp,
}

/// The tool a remote MCP call runs, for the call log
#[derive(Debug, Clone)]
pub struct ToolName(pub String);

/// Check the key a request presents. A disabled, expired or unknown key is the same 401.
pub async fn authenticate(state: &AppState, headers: &HeaderMap) -> Result<Caller, ApiError> {
    let key = presented_key(headers).ok_or_else(ApiError::unauthorized)?;
    let accepted = state
        .with_core(move |core| Ok(core.storage_mut().verify_api_key(&key)?))
        .await?;
    accepted
        .map(|a| Caller {
            key_id: a.id,
            name: a.name,
            permissions: a.permissions,
            expires_at: a.expires_at,
        })
        .ok_or_else(ApiError::unauthorized)
}

/// Extractor: the caller the gate accepted
pub struct ApiAuth(pub Caller);

#[async_trait]
impl<S: Send + Sync> FromRequestParts<S> for ApiAuth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Caller>()
            .cloned()
            .map(ApiAuth)
            .ok_or_else(ApiError::unauthorized)
    }
}

/// Keyed writes run one at a time, so two calls with one request id cannot both run
static REPLAY_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Largest request or answer the gate holds in memory
const MAX_BODY: usize = 8 * 1024 * 1024;

const CONFLICT_MESSAGE: &str = "request_id 已用于另一个操作：同一把密钥下，相同的 request_id 只能用来重试同一个操作（参数要一样）。新的操作请换一个 request_id";

/// `Idempotency-Key` of a write: 1 to 64 characters
fn idempotency_key(headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    let Some(value) = headers.get("idempotency-key") else {
        return Ok(None);
    };
    let text = value.to_str().unwrap_or("");
    if text.trim().is_empty() || text.chars().count() > 64 {
        return Err(ApiError::invalid(
            "Idempotency-Key（MCP 里是 request_id）必须是 1 到 64 个字符的字符串",
        ));
    }
    Ok(Some(text.to_string()))
}

/// The short link number in a path like `/api/v1/urls/12/rotate`
fn url_id_of(path: &str) -> Option<i64> {
    let mut parts = path.split('/');
    parts.find(|p| *p == "urls")?;
    parts.next()?.parse().ok()
}

fn fingerprint(method: &axum::http::Method, uri: &axum::http::Uri, body: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    // the same JSON in another order or spacing is the same ask
    let canonical = match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(value) => value.to_string(),
        Err(_) => String::from_utf8_lossy(body).into_owned(),
    };
    let ask = format!(
        "{}\n{}\n{}",
        method,
        uri.path_and_query().map(|p| p.as_str()).unwrap_or(""),
        canonical
    );
    format!("{:x}", Sha256::digest(ask.as_bytes()))
}

fn replayed(replay: crate::storage::Replay) -> Response {
    let mut response = Response::new(axum::body::Body::from(replay.body));
    *response.status_mut() = StatusCode::from_u16(replay.status).unwrap_or(StatusCode::OK);
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
        .headers_mut()
        .insert("idempotent-replay", HeaderValue::from_static("true"));
    response
}

/// Run a write once per (key, request id): the first call runs and its answer is kept; the same
/// ask again gets that answer, another ask under the same id is refused.
async fn run_once(
    state: &AppState,
    caller: &Caller,
    request_id: &str,
    req: Request,
    next: Next,
) -> Response {
    use axum::body::{to_bytes, Body};
    // 编辑密钥撤销写权限后，重试也必须遵守当前授权。
    if let Err(error) = caller.require(crate::mcp::tools::WRITE_URLS) {
        return error.into_response();
    }
    let _one_at_a_time = REPLAY_LOCK.lock().await;
    let (parts, body) = req.into_parts();
    let Ok(bytes) = to_bytes(body, MAX_BODY).await else {
        return ApiError::invalid("请求体太大").into_response();
    };
    let fingerprint = fingerprint(&parts.method, &parts.uri, &bytes);
    let (key_id, id) = (caller.key_id, request_id.to_string());
    let seen = state
        .with_core(move |core| Ok(core.storage().find_replay(key_id, &id)?))
        .await;
    match seen {
        Err(e) => return ApiError::from(e).into_response(),
        Ok(Some(replay)) if replay.fingerprint == fingerprint => return replayed(replay),
        Ok(Some(_)) => {
            return ApiError::new(StatusCode::CONFLICT, "conflict", CONFLICT_MESSAGE)
                .into_response()
        }
        Ok(None) => {}
    }
    let response = next
        .run(Request::from_parts(parts, Body::from(bytes)))
        .await;
    // only a write that worked is remembered: a refused one did nothing, so a corrected retry
    // may use the same id
    if !response.status().is_success() {
        return response;
    }
    let (rparts, rbody) = response.into_parts();
    let rbytes = to_bytes(rbody, MAX_BODY).await.unwrap_or_default();
    let replay = crate::storage::Replay {
        fingerprint,
        status: rparts.status.as_u16(),
        body: String::from_utf8_lossy(&rbytes).into_owned(),
    };
    let id = request_id.to_string();
    if let Err(e) = state
        .with_core(move |core| Ok(core.storage_mut().remember_replay(key_id, &id, &replay)?))
        .await
    {
        tracing::warn!("无法记住这次写入的 request_id：{:?}", e);
    }
    Response::from_parts(rparts, Body::from(rbytes))
}

/// The door of `/api/v1`, for calls from outside and for the ones the remote MCP makes: it
/// checks the key (the remote MCP has done so already), keeps a write with a request id from
/// running twice, and logs the call. The log holds metadata only.
pub async fn gate(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    use axum::body::{to_bytes, Body};
    use axum::extract::MatchedPath;
    let started = std::time::Instant::now();
    let caller = match req.extensions().get::<Caller>().cloned() {
        Some(caller) => caller,
        None => match authenticate(&state, req.headers()).await {
            Ok(caller) => caller,
            Err(e) => return e.into_response(),
        },
    };
    let channel = req
        .extensions()
        .get::<Channel>()
        .copied()
        .unwrap_or(Channel::Api);
    let operation = match req.extensions().get::<ToolName>() {
        Some(tool) => tool.0.clone(),
        None => format!(
            "{} {}",
            req.method(),
            req.extensions()
                .get::<MatchedPath>()
                .map(|m| m.as_str())
                .unwrap_or_else(|| req.uri().path())
        ),
    };
    let path = req.uri().path().to_string();
    let is_write = !matches!(
        *req.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    );
    let request_id = if is_write {
        match idempotency_key(req.headers()) {
            Ok(id) => id,
            Err(e) => return e.into_response(),
        }
    } else {
        None
    };
    req.extensions_mut().insert(caller.clone());

    let response = match &request_id {
        Some(id) => run_once(&state, &caller, id, req, next).await,
        None => next.run(req).await,
    };

    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, MAX_BODY).await.unwrap_or_default();
    let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let ok = parts.status.is_success();
    let call = crate::storage::ApiCall {
        key_id: caller.key_id,
        key_name: caller.name,
        channel: if channel == Channel::Mcp {
            "mcp"
        } else {
            "api"
        },
        operation,
        url_id: url_id_of(&path).or_else(|| data["id"].as_i64()),
        ok,
        error: if ok {
            None
        } else {
            Some(
                data["error"]["message"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("状态码 {}", parts.status.as_u16())),
            )
        },
        request_id,
        duration_ms: started.elapsed().as_millis() as i64,
    };
    if let Err(e) = state
        .with_core(move |core| Ok(core.storage_mut().record_api_call(&call)?))
        .await
    {
        tracing::warn!("无法写入调用记录：{:?}", e);
    }
    Response::from_parts(parts, Body::from(bytes))
}

/// JSON body extractor whose rejection is the `bad_json` error
pub struct ApiBody<T>(pub T);

#[async_trait]
impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiBody<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(ApiBody(value)),
            Err(_) => Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "bad_json",
                "请求体不是合法的 JSON，请设置 Content-Type: application/json 并检查字段类型",
            )),
        }
    }
}
