//! 后台登录会话的存储。
//!
//! 会话存在程序自己的 SQLite 库里（表 `admin_sessions`），不再放在内存里。服务重启——包括
//! 内置更新引起的那次重启——之后，同一张 cookie 仍然能进后台，管理员不用重新输密码。
//!
//! 一次请求只做一条 SQL，读写都放到阻塞线程池里，tokio 的 worker 不会被 SQLite 的锁拖住。

use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use time::OffsetDateTime;
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store::{self, Error as StoreError, SessionStore};

use super::auth::{Credentials, VersionedCredentials};
use super::AdminError;

/// 会话表名，启动时由 `storage::schema` 建好
const TABLE: &str = "admin_sessions";
pub(super) const SESSION_VERSION_KEY: &str = "credential_version";

/// SQLite 里的会话存储。多个实例指向同一个库文件时共享同一份数据，这正是重启后仍然有效的
/// 原因；指向不同库文件的实例互不影响。
#[derive(Clone)]
pub struct SqliteSessionStore {
    conn: Arc<Mutex<Connection>>,
}

impl fmt::Debug for SqliteSessionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteSessionStore").finish_non_exhaustive()
    }
}

impl SqliteSessionStore {
    /// 打开（或新建）库文件里的会话表，并顺手清掉已经过期的行。
    pub fn open(path: impl AsRef<Path>) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        Self::from_connection(conn)
    }

    /// 测试用：每个实例一份独立的空库。
    #[cfg(test)]
    pub fn in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> rusqlite::Result<Self> {
        // 后台、跳转、插件各有自己的连接，写的时候等一会儿而不是立刻失败
        conn.busy_timeout(Duration::from_secs(5))?;
        // 旧版本的库里还没有这张表，启动时补上；已有的表和数据不动
        crate::storage::initialize_schema(&conn)?;
        conn.execute(
            &format!("DELETE FROM {} WHERE expires_at <= ?1", TABLE),
            [OffsetDateTime::now_utc().unix_timestamp()],
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub(super) async fn account(&self) -> Result<Option<VersionedCredentials>, AdminError> {
        self.run(|conn| {
            conn.query_row(
                "SELECT username, password_hash, version FROM admin_account WHERE id = 1",
                [],
                |row| {
                    Ok(VersionedCredentials {
                        credentials: Credentials {
                            username: row.get(0)?,
                            password_hash: row.get(1)?,
                        },
                        version: row.get(2)?,
                    })
                },
            )
            .optional()
        })
        .await
        .map_err(account_store_error)
    }

    /// 只提交基于当前版本的变更。凭据和会话版本在同一次事务中生效。
    pub(super) async fn replace_account(
        &self,
        account: VersionedCredentials,
    ) -> Result<bool, AdminError> {
        self.run(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let version = tx
                .query_row("SELECT version FROM admin_account WHERE id = 1", [], |row| {
                    row.get::<_, i64>(0)
                })
                .optional()?
                .unwrap_or(0);
            if version != account.version {
                return Ok(false);
            }
            let next = version.checked_add(1).ok_or(rusqlite::Error::InvalidQuery)?;
            tx.execute(
                "INSERT INTO admin_account (id, username, password_hash, version) VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET username = excluded.username,
                    password_hash = excluded.password_hash, version = excluded.version",
                (account.credentials.username, account.credentials.password_hash, next),
            )?;
            tx.commit()?;
            Ok(true)
        })
        .await
        .map_err(account_store_error)
    }

    /// 当前存了多少条会话（测试用：确认退出登录真的删掉了那一行）
    #[cfg(test)]
    pub fn count(&self) -> rusqlite::Result<i64> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row(&format!("SELECT COUNT(*) FROM {}", TABLE), [], |row| {
            row.get(0)
        })
    }

    /// 在阻塞线程里拿着连接做一次 SQL，锁不跨 await
    async fn run<T, F>(&self, work: F) -> session_store::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            work(&mut guard)
        })
        .await
        .map_err(|err| StoreError::Backend(err.to_string()))?
        .map_err(|err| StoreError::Backend(err.to_string()))
    }
}

fn account_store_error(err: StoreError) -> AdminError {
    tracing::error!(error = %err, "管理员账号数据库操作失败");
    AdminError::Internal("暂时无法读取或保存管理员账号，请稍后重试".to_string())
}

fn encode(record: &Record) -> session_store::Result<String> {
    serde_json::to_string(&record.data).map_err(|err| StoreError::Encode(err.to_string()))
}

fn timestamp(record: &Record) -> i64 {
    record.expiry_date.unix_timestamp()
}

/// `SessionStore` 在 tower-sessions 0.12 里是用 `async_trait` 宏写的，方法展开成返回装箱
/// future。这里手写同样形状的签名，就不必为了一个宏再加一个依赖。
type StoreFuture<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = session_store::Result<T>> + Send + 'a>>;

impl SessionStore for SqliteSessionStore {
    fn create<'a, 'b, 'async_trait>(
        &'a self,
        record: &'b mut Record,
    ) -> StoreFuture<'async_trait, ()>
    where
        'a: 'async_trait,
        'b: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let data = encode(record)?;
            loop {
                let id = record.id.to_string();
                let expires_at = timestamp(record);
                let payload = data.clone();
                let inserted = self
                    .run(move |conn| {
                        conn.execute(
                            &format!(
                                "INSERT INTO {} (id, data, expires_at) VALUES (?1, ?2, ?3)
                                 ON CONFLICT(id) DO NOTHING",
                                TABLE
                            ),
                            rusqlite::params![id, payload, expires_at],
                        )
                        .map(|changed| changed == 1)
                    })
                    .await?;
                if inserted {
                    return Ok(());
                }
                // 撞了 id 就换一个再来，和内存存储的做法一样
                record.id = Id::default();
            }
        })
    }

    fn save<'a, 'b, 'async_trait>(&'a self, record: &'b Record) -> StoreFuture<'async_trait, ()>
    where
        'a: 'async_trait,
        'b: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let id = record.id.to_string();
            let data = encode(record)?;
            let expires_at = timestamp(record);
            self.run(move |conn| {
                conn.execute(
                    &format!(
                        "INSERT INTO {} (id, data, expires_at) VALUES (?1, ?2, ?3)
                         ON CONFLICT(id) DO UPDATE SET data = excluded.data, expires_at = excluded.expires_at",
                        TABLE
                    ),
                    rusqlite::params![id, data, expires_at],
                )
                .map(|_| ())
            })
            .await
        })
    }

    fn load<'a, 'b, 'async_trait>(
        &'a self,
        session_id: &'b Id,
    ) -> StoreFuture<'async_trait, Option<Record>>
    where
        'a: 'async_trait,
        'b: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let id = session_id.to_string();
            let now = OffsetDateTime::now_utc().unix_timestamp();
            let row: Option<(String, i64, i64)> = self
                .run(move |conn| {
                    let found = conn
                        .query_row(
                            &format!(
                                "SELECT data, expires_at,
                                    COALESCE((SELECT version FROM admin_account WHERE id = 1), 0)
                                 FROM {} WHERE id = ?1",
                                TABLE
                            ),
                            [&id],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                        )
                        .optional()?;
                    // 过期就删掉，按未登录处理
                    if matches!(found, Some((_, expires_at, _)) if expires_at <= now) {
                        conn.execute(&format!("DELETE FROM {} WHERE id = ?1", TABLE), [&id])?;
                        return Ok(None);
                    }
                    Ok(found)
                })
                .await?;

            let Some((data, expires_at, version)) = row else {
                return Ok(None);
            };
            let data: std::collections::HashMap<String, serde_json::Value> =
                serde_json::from_str(&data).map_err(|err| StoreError::Decode(err.to_string()))?;
            // 没有版本字段的旧会话仅在首次修改凭据前有效。旧请求即使写回，也不能恢复登录。
            let session_version = match data.get(SESSION_VERSION_KEY) {
                Some(value) => value.as_i64(),
                None => Some(0),
            };
            if session_version != Some(version) {
                return Ok(None);
            }
            let expiry_date = match OffsetDateTime::from_unix_timestamp(expires_at) {
                Ok(value) => value,
                // 存进去的时间戳读不回来，只能按过期处理
                Err(_) => return Ok(None),
            };
            Ok(Some(Record {
                id: *session_id,
                data,
                expiry_date,
            }))
        })
    }

    fn delete<'a, 'b, 'async_trait>(&'a self, session_id: &'b Id) -> StoreFuture<'async_trait, ()>
    where
        'a: 'async_trait,
        'b: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let id = session_id.to_string();
            self.run(move |conn| {
                conn.execute(&format!("DELETE FROM {} WHERE id = ?1", TABLE), [&id])
                    .map(|_| ())
            })
            .await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;
    use time::Duration;

    fn temp_db(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "tiaotiaomao-sessions-{}-{}.db",
            std::process::id(),
            name
        ));
        remove_db(&path);
        path
    }

    fn remove_db(path: &Path) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    fn record(user: &str, seconds_from_now: i64) -> Record {
        let mut data = HashMap::new();
        data.insert("user".to_string(), json!(user));
        Record {
            id: Id::default(),
            data,
            expiry_date: OffsetDateTime::now_utc() + Duration::seconds(seconds_from_now),
        }
    }

    /// 保存后用新建的 store 实例加载，就像服务重启后换了新进程
    #[tokio::test]
    async fn session_survives_a_new_store_instance_on_the_same_file() {
        let path = temp_db("restart");
        let mut saved = record("admin", 3600);
        let id = saved.id;
        {
            let store = SqliteSessionStore::open(&path).unwrap();
            store.create(&mut saved).await.unwrap();
        }

        let reopened = SqliteSessionStore::open(&path).unwrap();
        let loaded = reopened.load(&id).await.unwrap().expect("重启后会话仍在");
        assert_eq!(loaded.id, id);
        assert_eq!(loaded.data, saved.data);
        // expires_at 是 Unix 秒，亚秒的部分不存
        assert_eq!(
            loaded.expiry_date.unix_timestamp(),
            saved.expiry_date.unix_timestamp()
        );
        remove_db(&path);
    }

    #[tokio::test]
    async fn an_expired_session_loads_as_logged_out_and_is_deleted() {
        let path = temp_db("expired");
        let store = SqliteSessionStore::open(&path).unwrap();
        let expired = record("admin", -60);
        store.save(&expired).await.unwrap();
        assert_eq!(store.count().unwrap(), 1);

        assert!(store.load(&expired.id).await.unwrap().is_none());
        assert_eq!(store.count().unwrap(), 0, "过期的那一行应该被删掉");
        remove_db(&path);
    }

    /// 退出登录：tower-sessions 的 flush 会调用 delete，这里确认那一行真的没了
    #[tokio::test]
    async fn delete_removes_the_row() {
        let path = temp_db("logout");
        let store = SqliteSessionStore::open(&path).unwrap();
        let mut live = record("admin", 3600);
        store.create(&mut live).await.unwrap();
        assert_eq!(store.count().unwrap(), 1);

        store.delete(&live.id).await.unwrap();
        assert_eq!(store.count().unwrap(), 0);
        assert!(store.load(&live.id).await.unwrap().is_none());
        remove_db(&path);
    }

    /// 同一个 id 反复保存只覆盖，不新增行
    #[tokio::test]
    async fn saving_the_same_id_twice_overwrites() {
        let path = temp_db("overwrite");
        let store = SqliteSessionStore::open(&path).unwrap();
        let mut session = record("admin", 3600);
        store.create(&mut session).await.unwrap();

        session.data.insert("user".to_string(), json!("another"));
        session.expiry_date = OffsetDateTime::now_utc() + Duration::seconds(7200);
        store.save(&session).await.unwrap();

        assert_eq!(store.count().unwrap(), 1);
        let loaded = store.load(&session.id).await.unwrap().unwrap();
        assert_eq!(loaded.data, session.data);
        assert_eq!(
            loaded.expiry_date.unix_timestamp(),
            session.expiry_date.unix_timestamp()
        );
        remove_db(&path);
    }

    /// 两个库文件互不影响：另一台机器或另一个库看不到这条会话
    #[tokio::test]
    async fn different_files_do_not_share_sessions() {
        let first = temp_db("file-a");
        let second = temp_db("file-b");
        let store_a = SqliteSessionStore::open(&first).unwrap();
        let store_b = SqliteSessionStore::open(&second).unwrap();

        let mut session = record("admin", 3600);
        store_a.create(&mut session).await.unwrap();

        assert!(store_b.load(&session.id).await.unwrap().is_none());
        assert_eq!(store_b.count().unwrap(), 0);
        assert!(store_a.load(&session.id).await.unwrap().is_some());
        remove_db(&first);
        remove_db(&second);
    }

    /// 旧版本的库（没有 admin_sessions 表）启动时自动建表，原有数据不动
    #[tokio::test]
    async fn an_old_database_gains_the_table_and_keeps_its_rows() {
        let path = temp_db("old");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE urls (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL);
                 INSERT INTO urls (name) VALUES ('升级前就有的短链');",
            )
            .unwrap();
        }

        let store = SqliteSessionStore::open(&path).unwrap();
        let mut session = record("admin", 3600);
        store.create(&mut session).await.unwrap();
        assert!(store.load(&session.id).await.unwrap().is_some());

        let conn = Connection::open(&path).unwrap();
        let name: String = conn
            .query_row("SELECT name FROM urls WHERE id = 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(name, "升级前就有的短链", "旧库里的数据不能丢");
        let table: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'admin_sessions'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(table, 1);
        remove_db(&path);
    }

    /// 启动时把过期行清掉
    #[tokio::test]
    async fn startup_removes_expired_rows() {
        let path = temp_db("startup-cleanup");
        {
            let store = SqliteSessionStore::open(&path).unwrap();
            store.save(&record("admin", -60)).await.unwrap();
            store.save(&record("admin", -86400)).await.unwrap();
            store.save(&record("admin", 3600)).await.unwrap();
            assert_eq!(store.count().unwrap(), 3);
        }

        let reopened = SqliteSessionStore::open(&path).unwrap();
        assert_eq!(reopened.count().unwrap(), 1);
        remove_db(&path);
    }
}
