mod account;
mod api_docs;
mod api_docs_templates;
mod api_templates;
mod api_urls;
mod api_v1;
mod auth;
mod dashboard_templates;
mod domain_access;
pub mod handlers;
mod key_api;
mod mcp_http;
mod pages;
mod plugin_api;
mod plugin_templates;
mod plugin_view;
mod plugins;
mod routes;
mod session_store;
mod stats;
mod stats_api;
mod stats_templates;
mod targets_api;
mod templates;
#[cfg(test)]
mod tests;
mod update_api;
mod url_batch;
mod validate;

pub use auth::AdminAuth;
#[cfg(test)]
pub use auth::Credentials;
pub use routes::create_admin_router;
pub use session_store::SqliteSessionStore;
pub(crate) use validate::valid_vpn_purchase_url;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::storage::StorageError;

/// Admin error type. Every message is shown to the operator, so it is Chinese.
#[derive(Debug)]
pub enum AdminError {
    Storage(StorageError),
    Auth(String),
    InvalidInput(String),
    Conflict(String),
    /// The feature is turned off (the built-in update with `TIAOTIAOMAO_UPDATE_DISABLE=1`)
    Forbidden(String),
    /// A service this program depends on (GitHub) failed or sent something unusable
    Upstream(String),
    Internal(String),
}

impl From<StorageError> for AdminError {
    fn from(err: StorageError) -> Self {
        AdminError::Storage(err)
    }
}

/// The Chinese message for a storage error. Database details are logged, not shown.
pub fn storage_error_message(err: &StorageError) -> String {
    match err {
        StorageError::DomainNotFound(d) => format!("域名「{}」不存在", d),
        StorageError::UrlNotFound(_) => "这条短链不存在，可能已被删除".to_string(),
        StorageError::TargetNotFound(_) => "这个目标网址不存在，可能已被删除".to_string(),
        StorageError::CategoryNotFound(_) => "这个分类不存在，可能已被删除".to_string(),
        StorageError::DomainInAnotherPool(d) => {
            format!(
                "域名「{}」已经在另一个域名池里，一条根域名只能属于一个池",
                d
            )
        }
        StorageError::DomainAlreadyExists(d) => format!("域名「{}」已经在这个池里", d),
        StorageError::Database(e) => {
            tracing::error!("database error: {}", e);
            if e.to_string().contains("UNIQUE constraint failed") {
                "名称已存在，不能重复".to_string()
            } else {
                "数据库操作失败，请查看服务日志".to_string()
            }
        }
    }
}

fn storage_error_status(err: &StorageError) -> StatusCode {
    match err {
        StorageError::DomainNotFound(_)
        | StorageError::UrlNotFound(_)
        | StorageError::TargetNotFound(_)
        | StorageError::CategoryNotFound(_) => StatusCode::NOT_FOUND,
        StorageError::DomainInAnotherPool(_) | StorageError::DomainAlreadyExists(_) => {
            StatusCode::CONFLICT
        }
        StorageError::Database(e) if e.to_string().contains("UNIQUE constraint failed") => {
            StatusCode::CONFLICT
        }
        StorageError::Database(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

impl IntoResponse for AdminError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            AdminError::Storage(err) => (storage_error_status(&err), storage_error_message(&err)),
            AdminError::Auth(msg) => (StatusCode::UNAUTHORIZED, msg),
            AdminError::InvalidInput(msg) => (StatusCode::BAD_REQUEST, msg),
            AdminError::Conflict(msg) => (StatusCode::CONFLICT, msg),
            AdminError::Forbidden(msg) => (StatusCode::FORBIDDEN, msg),
            AdminError::Upstream(msg) => (StatusCode::BAD_GATEWAY, msg),
            AdminError::Internal(msg) => (StatusCode::INTERNAL_SERVER_ERROR, msg),
        };
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}
