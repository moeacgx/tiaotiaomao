use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use tower_sessions::Session;

use super::auth::{Credentials, VerifyError};
use super::handlers::{ApiJson, AppState, Authed};
use super::session_store::SESSION_VERSION_KEY;
use super::{pages, templates, AdminError};

pub(super) async fn page(State(state): State<AppState>, session: Session) -> Response {
    render(state, session, false).await
}

/// 旧页面的脚本未接管时，浏览器会提交表单 POST。只反馈错误，不读取表单或写入凭据。
pub(super) async fn reject_form(State(state): State<AppState>, session: Session) -> Response {
    render(state, session, true).await
}

async fn render(state: AppState, session: Session, rejected: bool) -> Response {
    let Some(username) = pages::current_user(&session).await else {
        return Redirect::to("/admin/login").into_response();
    };
    let body = if rejected {
        r#"<div class="alert alert-warning" role="alert">账号修改未保存。请返回设置页，等保存按钮可用后重试。</div>
<a class="btn btn-primary" href="/admin/account">返回账号设置</a>"#
            .to_string()
    } else {
        templates::account_body(&username)
    };
    let mut response = (
        [(header::CACHE_CONTROL, "no-store")],
        Html(templates::layout(
            "账号设置",
            "account",
            &username,
            &body,
            state.update.enabled,
        )),
    )
        .into_response();
    if rejected {
        *response.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
        response
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("PUT"));
    }
    response
}

#[derive(Deserialize)]
pub(super) struct UsernameForm {
    username: String,
    current_password: String,
}

#[derive(Deserialize)]
pub(super) struct PasswordForm {
    current_password: String,
    new_password: String,
    confirm_password: String,
}

enum Change {
    Username(String),
    Password(String),
}

pub(super) async fn change_username(
    _auth: Authed,
    State(state): State<AppState>,
    session: Session,
    ApiJson(form): ApiJson<UsernameForm>,
) -> Result<Response, AdminError> {
    let username = form.username.trim();
    if username.is_empty()
        || username.chars().count() > 64
        || username.chars().any(char::is_control)
    {
        return Ok(field_error(
            "username",
            "请输入 1 到 64 个字符，用户名不能包含控制字符",
        ));
    }
    change(
        state,
        session,
        form.current_password,
        Change::Username(username.to_owned()),
    )
    .await
}

pub(super) async fn change_password(
    _auth: Authed,
    State(state): State<AppState>,
    session: Session,
    ApiJson(form): ApiJson<PasswordForm>,
) -> Result<Response, AdminError> {
    if form.new_password.is_empty() {
        return Ok(field_error("new_password", "请输入新密码"));
    }
    // 登录页使用单行密码框，浏览器会移除换行符。
    if form.new_password.contains(['\r', '\n']) {
        return Ok(field_error("new_password", "新密码不能包含换行符"));
    }
    if form.new_password != form.confirm_password {
        return Ok(field_error("confirm_password", "两次输入的新密码不一致"));
    }
    if form.new_password == form.current_password {
        return Ok(field_error("new_password", "新密码必须和当前密码不同"));
    }
    change(
        state,
        session,
        form.current_password,
        Change::Password(form.new_password),
    )
    .await
}

async fn change(
    state: AppState,
    session: Session,
    current_password: String,
    change: Change,
) -> Result<Response, AdminError> {
    let version = session
        .get::<i64>(SESSION_VERSION_KEY)
        .await
        .map_err(|_| expired_session())?
        .unwrap_or(0);
    let mut account = state.auth.account(&state.sessions).await?;
    if version != account.version {
        return Err(expired_session());
    }
    match state
        .auth
        .verify(
            &account.credentials,
            &account.credentials.username,
            current_password,
        )
        .await
    {
        Ok(()) => {}
        Err(VerifyError::Invalid) => return Ok(field_error("current_password", "当前密码不正确")),
        Err(VerifyError::Throttled) => {
            return Ok((
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({"error": "密码验证失败次数过多，请稍后重试"})),
            )
                .into_response());
        }
        Err(VerifyError::Unavailable) => {
            return Err(AdminError::Internal(
                "暂时无法验证密码，请稍后重试".to_string(),
            ));
        }
    }
    match change {
        Change::Username(username) => {
            if username == account.credentials.username {
                return Ok(field_error("username", "请输入不同于当前用户名的新用户名"));
            }
            account.credentials.username = username;
        }
        Change::Password(password) => {
            let username = account.credentials.username;
            let hash_error = || AdminError::Internal("暂时无法保存新密码，请稍后重试".to_string());
            account.credentials = tokio::task::spawn_blocking(move || {
                Credentials::from_password(username, &password)
            })
            .await
            .map_err(|_| hash_error())?
            .map_err(|_| hash_error())?;
        }
    }

    if !state.sessions.replace_account(account).await? {
        return Err(expired_session());
    }
    // 版本校验已吊销全部旧会话。清掉本设备的 Cookie，让它直接进入重新登录流程。
    let _ = session.flush().await;
    Ok(Json(json!({"ok": true})).into_response())
}

fn field_error(field: &str, message: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"field": field, "error": message})),
    )
        .into_response()
}

fn expired_session() -> AdminError {
    AdminError::Auth("登录已过期，请重新登录".to_string())
}
