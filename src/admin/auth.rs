use argon2::password_hash::{rand_core::OsRng, SaltString};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use rand::distributions::{Distribution, Uniform};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

use super::{AdminError, SqliteSessionStore};

/// 单个管理员的用户名与 Argon2 哈希。
#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub(super) password_hash: String,
}

impl Credentials {
    /// Create credentials from plain password
    pub fn from_password(username: String, password: &str) -> Result<Self, String> {
        let salt = SaltString::generate(&mut OsRng);
        let argon2 = Argon2::default();
        let password_hash = argon2
            .hash_password(password.as_bytes(), &salt)
            .map_err(|e| format!("Failed to hash password: {}", e))?
            .to_string();

        Ok(Self {
            username,
            password_hash,
        })
    }

    /// Verify a password against the stored hash
    pub fn verify_password(&self, password: &str) -> bool {
        let parsed_hash = match PasswordHash::new(&self.password_hash) {
            Ok(hash) => hash,
            Err(_) => return false,
        };

        Argon2::default()
            .verify_password(password.as_bytes(), &parsed_hash)
            .is_ok()
    }
}

pub(super) struct VersionedCredentials {
    pub credentials: Credentials,
    pub version: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum VerifyError {
    Invalid,
    Throttled,
    Unavailable,
}

/// Login attempt record for rate limiting
#[derive(Debug)]
struct LoginAttempt {
    count: u32,
    first_attempt: Instant,
    blocked_until: Option<Instant>,
}

/// Admin authentication manager
#[derive(Clone)]
pub struct AdminAuth {
    bootstrap: Option<Arc<Credentials>>,
    /// Track failed login attempts by username for rate limiting
    failed_attempts: Arc<RwLock<HashMap<String, LoginAttempt>>>,
}

impl AdminAuth {
    /// Create new auth manager
    pub fn new(credentials: Option<Credentials>) -> Self {
        Self {
            bootstrap: credentials.map(Arc::new),
            failed_attempts: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn from_env(sessions: &SqliteSessionStore) -> Result<Self, AdminError> {
        if sessions.account().await?.is_some() {
            return Ok(Self::new(None));
        }
        let username = std::env::var("ADMIN_USERNAME").unwrap_or_else(|_| "admin".to_string());
        let password = match std::env::var("ADMIN_PASSWORD") {
            Ok(password) if !password.is_empty() => password,
            _ => {
                let password = generate_startup_password();
                let credentials = Credentials::from_password(username.clone(), &password)
                    .map_err(|_| AdminError::Internal("无法对管理员密码做哈希".to_string()))?;
                let account = VersionedCredentials {
                    credentials,
                    version: 0,
                };
                if sessions.replace_account(account).await? {
                    tracing::warn!(
                        username = %username,
                        password = %password,
                        "首次启动已生成管理员密码，请从服务日志中查看并登录后台，登录后在账号设置中修改密码"
                    );
                    return Ok(Self::new(None));
                }
                if sessions.account().await?.is_some() {
                    return Ok(Self::new(None));
                }
                return Err(AdminError::Internal(
                    "管理员账号初始化冲突，请重启服务".to_string(),
                ));
            }
        };
        let credentials = Credentials::from_password(username, &password)
            .map_err(|_| AdminError::Internal("无法对管理员密码做哈希".to_string()))?;
        Ok(Self::new(Some(credentials)))
    }

    pub(super) async fn account(
        &self,
        sessions: &SqliteSessionStore,
    ) -> Result<VersionedCredentials, AdminError> {
        if let Some(account) = sessions.account().await? {
            return Ok(account);
        }
        let credentials = self
            .bootstrap
            .as_deref()
            .cloned()
            .ok_or_else(|| AdminError::Internal("管理员账号尚未配置".to_string()))?;
        Ok(VersionedCredentials {
            credentials,
            version: 0,
        })
    }

    /// 登录和账号修改共用限速。密码验证在阻塞线程执行，不持有数据库锁。
    pub(super) async fn verify(
        &self,
        credentials: &Credentials,
        username: &str,
        password: String,
    ) -> Result<(), VerifyError> {
        let blocked_until = self
            .failed_attempts
            .read()
            .await
            .get(username)
            .and_then(|attempt| attempt.blocked_until);
        if blocked_until.is_some_and(|until| Instant::now() < until) {
            return Err(VerifyError::Throttled);
        }

        let valid = if credentials.username == username {
            let credentials = credentials.clone();
            tokio::task::spawn_blocking(move || credentials.verify_password(&password))
                .await
                .map_err(|_| VerifyError::Unavailable)?
        } else {
            false
        };
        if !valid {
            self.record_failed_attempt(username).await;
            return Err(VerifyError::Invalid);
        }

        // Success - clear failed attempts
        self.failed_attempts.write().await.remove(username);
        Ok(())
    }

    /// Record a failed login attempt and apply rate limiting
    async fn record_failed_attempt(&self, username: &str) {
        let mut attempts = self.failed_attempts.write().await;
        let now = Instant::now();

        let attempt = attempts
            .entry(username.to_string())
            .or_insert(LoginAttempt {
                count: 0,
                first_attempt: now,
                blocked_until: None,
            });

        // Reset if more than 15 minutes have passed since first attempt
        if now.duration_since(attempt.first_attempt) > Duration::from_secs(15 * 60) {
            attempt.count = 1;
            attempt.first_attempt = now;
            attempt.blocked_until = None;
        } else {
            attempt.count += 1;

            // Block after 5 failed attempts within 15 minutes
            if attempt.count >= 5 {
                attempt.blocked_until = Some(now + Duration::from_secs(5 * 60));
                // Block for 5 minutes
            }
        }
    }
}

const STARTUP_PASSWORD_LENGTH: usize = 24;
const STARTUP_PASSWORD_CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";

fn generate_startup_password() -> String {
    let mut rng = rand::rngs::OsRng;
    let indexes = Uniform::from(0..STARTUP_PASSWORD_CHARS.len());
    (0..STARTUP_PASSWORD_LENGTH)
        .map(|_| STARTUP_PASSWORD_CHARS[indexes.sample(&mut rng)] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_password_hashing_and_verification() {
        let creds = Credentials::from_password("admin".to_string(), "secret123").unwrap();

        assert!(creds.verify_password("secret123"));
        assert!(!creds.verify_password("wrong"));
        assert!(!creds.verify_password(""));
    }

    #[test]
    fn startup_password_is_random_and_login_safe() {
        let first = generate_startup_password();
        let second = generate_startup_password();

        assert_eq!(first.chars().count(), STARTUP_PASSWORD_LENGTH);
        assert_eq!(second.chars().count(), STARTUP_PASSWORD_LENGTH);
        assert_ne!(first, second);
        assert!(first
            .bytes()
            .all(|byte| STARTUP_PASSWORD_CHARS.contains(&byte)));
    }

    #[tokio::test]
    async fn test_auth_verification() {
        let creds = Credentials::from_password("admin".to_string(), "secret123").unwrap();
        let auth = AdminAuth::new(None);

        assert!(auth
            .verify(&creds, "admin", "secret123".into())
            .await
            .is_ok());
        assert_eq!(
            auth.verify(&creds, "admin", "wrong".into()).await,
            Err(VerifyError::Invalid)
        );
        assert_eq!(
            auth.verify(&creds, "wronguser", "secret123".into()).await,
            Err(VerifyError::Invalid)
        );
    }

    #[tokio::test]
    async fn test_rate_limiting() {
        let creds = Credentials::from_password("admin".to_string(), "secret123").unwrap();
        let auth = AdminAuth::new(None);

        // Make 5 failed attempts
        for _ in 0..5 {
            let _ = auth.verify(&creds, "admin", "wrong".into()).await;
        }

        // 6th attempt should be blocked
        let result = auth.verify(&creds, "admin", "wrong".into()).await;
        assert_eq!(result, Err(VerifyError::Throttled));

        // Even correct password should be blocked
        let result = auth.verify(&creds, "admin", "secret123".into()).await;
        assert_eq!(result, Err(VerifyError::Throttled));
    }

    #[tokio::test]
    async fn test_successful_login_clears_attempts() {
        let creds = Credentials::from_password("admin".to_string(), "secret123").unwrap();
        let auth = AdminAuth::new(None);

        // Make 3 failed attempts
        for _ in 0..3 {
            let _ = auth.verify(&creds, "admin", "wrong".into()).await;
        }

        // Successful login
        assert!(auth
            .verify(&creds, "admin", "secret123".into())
            .await
            .is_ok());

        // Should be able to try again without being blocked
        assert!(auth
            .verify(&creds, "admin", "secret123".into())
            .await
            .is_ok());
    }
}
