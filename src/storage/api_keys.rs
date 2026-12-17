//! API keys for the public `/api/v1`, the remote `/mcp` and the `multihop mcp` command. A key is
//! `mh_` plus 32 random letters and digits. Only its SHA-256 is stored: the plain text is shown
//! once, when the key is made, and can never be read back.
//!
//! 调用权限和过期时间可以单独修改。
//! 权限字段引入前的密钥迁移为全部权限、长期有效。

use rand::distributions::Alphanumeric;
use rand::Rng;
use rusqlite::{Connection, OptionalExtension, Result as SqlResult};
use sha2::{Digest, Sha256};

use super::{Storage, StorageResult};

pub const KEY_PREFIX: &str = "mh_";
const KEY_RANDOM_LEN: usize = 32;
/// How many leading characters of a key stay readable, to tell keys apart in the list
const SHOWN_PREFIX_LEN: usize = 7;

/// Every permission a key can hold. Reading and writing short links are separate on purpose:
/// a write permission has to be chosen.
pub const ALL_PERMISSIONS: [&str; 4] = ["urls:read", "urls:write", "stats:read", "domains:read"];

/// The default of the `permissions` column: what keys from before permissions existed get
const ALL_PERMISSIONS_TEXT: &str = "urls:read,urls:write,stats:read,domains:read";

/// A key as the admin lists it. It carries neither the hash nor the plain text.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ApiKeyRecord {
    pub id: i64,
    pub name: String,
    pub prefix: String,
    pub permissions: Vec<String>,
    /// Unix seconds; none means the key never expires
    pub expires_at: Option<i64>,
    /// Unix seconds
    pub created_at: i64,
    /// Unix seconds of the last request that used the key
    pub last_used_at: Option<i64>,
    pub disabled: bool,
}

/// Who a request is, once its key has been accepted
#[derive(Debug, Clone)]
pub struct KeyAuth {
    pub id: i64,
    pub name: String,
    pub permissions: Vec<String>,
    pub expires_at: Option<i64>,
}

pub fn init_tables(conn: &Connection) -> SqlResult<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS api_keys (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            prefix TEXT NOT NULL,
            key_hash TEXT NOT NULL UNIQUE,
            created_at INTEGER NOT NULL,
            last_used_at INTEGER,
            disabled INTEGER NOT NULL DEFAULT 0 CHECK(disabled IN (0, 1))
        )",
        [],
    )?;
    migrate_api_keys(conn)?;
    super::api_calls::init_tables(conn)?;
    Ok(())
}

/// A table made before permissions existed gets the two columns; the rows it holds come out with
/// every permission and no expiry.
fn migrate_api_keys(conn: &Connection) -> SqlResult<()> {
    let columns: Vec<String> = {
        let mut stmt = conn.prepare("PRAGMA table_info(api_keys)")?;
        let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
        names.collect::<SqlResult<Vec<_>>>()?
    };
    if !columns.iter().any(|c| c == "permissions") {
        conn.execute(
            &format!(
                "ALTER TABLE api_keys ADD COLUMN permissions TEXT NOT NULL DEFAULT '{}'",
                ALL_PERMISSIONS_TEXT
            ),
            [],
        )?;
    }
    if !columns.iter().any(|c| c == "expires_at") {
        conn.execute("ALTER TABLE api_keys ADD COLUMN expires_at INTEGER", [])?;
    }
    Ok(())
}

/// Lower-case hex SHA-256 of a key
pub fn hash_key(key: &str) -> String {
    format!("{:x}", Sha256::digest(key.as_bytes()))
}

pub fn generate_key() -> String {
    let random: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(KEY_RANDOM_LEN)
        .map(char::from)
        .collect();
    format!("{}{}", KEY_PREFIX, random)
}

fn split_permissions(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

impl Storage {
    /// Make a key. The plain text is returned here and nowhere else. `permissions` must already
    /// be checked against `ALL_PERMISSIONS`.
    pub fn create_api_key(
        &mut self,
        name: &str,
        permissions: &[String],
        expires_at: Option<i64>,
    ) -> StorageResult<(ApiKeyRecord, String)> {
        let key = generate_key();
        let prefix: String = key.chars().take(SHOWN_PREFIX_LEN).collect();
        let created_at = crate::stats::now_unix();
        self.conn.execute(
            "INSERT INTO api_keys (name, prefix, key_hash, created_at, permissions, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (
                name,
                &prefix,
                hash_key(&key),
                created_at,
                permissions.join(","),
                expires_at,
            ),
        )?;
        let record = ApiKeyRecord {
            id: self.conn.last_insert_rowid(),
            name: name.to_string(),
            prefix,
            permissions: permissions.to_vec(),
            expires_at,
            created_at,
            last_used_at: None,
            disabled: false,
        };
        Ok((record, key))
    }

    pub fn list_api_keys(&self) -> StorageResult<Vec<ApiKeyRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, prefix, permissions, expires_at, created_at, last_used_at, disabled
             FROM api_keys ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ApiKeyRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    prefix: row.get(2)?,
                    permissions: split_permissions(&row.get::<_, String>(3)?),
                    expires_at: row.get(4)?,
                    created_at: row.get(5)?,
                    last_used_at: row.get(6)?,
                    disabled: row.get(7)?,
                })
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    /// 只更新明确提交的字段。外层 None 保留有效期，Some(None) 明确清除到期时间。
    pub fn update_api_key(
        &mut self,
        id: i64,
        name: Option<&str>,
        permissions: Option<&[String]>,
        expires_at: Option<Option<i64>>,
    ) -> StorageResult<bool> {
        let rows = self.conn.execute(
            "UPDATE api_keys SET name = COALESCE(?2, name),
                permissions = COALESCE(?3, permissions),
                expires_at = CASE WHEN ?4 THEN ?5 ELSE expires_at END
             WHERE id = ?1",
            (
                id,
                name,
                permissions.map(|list| list.join(",")),
                expires_at.is_some(),
                expires_at.flatten(),
            ),
        )?;
        Ok(rows > 0)
    }

    /// False when there is no such key
    pub fn set_api_key_disabled(&mut self, id: i64, disabled: bool) -> StorageResult<bool> {
        let rows = self.conn.execute(
            "UPDATE api_keys SET disabled = ?2 WHERE id = ?1",
            (id, disabled),
        )?;
        Ok(rows > 0)
    }

    /// False when there is no such key. The call log keeps its rows (they carry the key's name);
    /// the replay memory of the key goes.
    pub fn delete_api_key(&mut self, id: i64) -> StorageResult<bool> {
        let rows = self
            .conn
            .execute("DELETE FROM api_keys WHERE id = ?1", [id])?;
        self.conn
            .execute("DELETE FROM api_idempotency WHERE key_id = ?1", [id])?;
        Ok(rows > 0)
    }

    /// The key behind `key` when it is known, enabled and not expired; its last use is recorded.
    /// A disabled or expired key is the same as an unknown one.
    pub fn verify_api_key(&mut self, key: &str) -> StorageResult<Option<KeyAuth>> {
        if !key.starts_with(KEY_PREFIX) {
            return Ok(None);
        }
        let found = self
            .conn
            .query_row(
                "SELECT id, name, disabled, permissions, expires_at FROM api_keys
                 WHERE key_hash = ?1",
                [hash_key(key)],
                |row| {
                    Ok((
                        KeyAuth {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            permissions: split_permissions(&row.get::<_, String>(3)?),
                            expires_at: row.get(4)?,
                        },
                        row.get::<_, bool>(2)?,
                    ))
                },
            )
            .optional()?;
        let now = crate::stats::now_unix();
        match found {
            Some((auth, false)) if auth.expires_at.is_none_or(|at| at > now) => {
                self.conn.execute(
                    "UPDATE api_keys SET last_used_at = ?2 WHERE id = ?1",
                    (auth.id, now),
                )?;
                Ok(Some(auth))
            }
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<String> {
        ALL_PERMISSIONS.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn a_key_has_the_agreed_shape() {
        let key = generate_key();
        assert!(key.starts_with("mh_"));
        assert_eq!(key.len(), 35);
        assert!(key[3..].chars().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(key, generate_key());
    }

    #[test]
    fn only_the_hash_is_stored() {
        let mut storage = Storage::in_memory().unwrap();
        let (record, key) = storage.create_api_key("agent", &all(), None).unwrap();
        assert_eq!(record.prefix, &key[..7]);
        let stored: String = storage
            .conn
            .query_row(
                "SELECT key_hash FROM api_keys WHERE id = ?1",
                [record.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, hash_key(&key));
        assert_ne!(stored, key);
        let everything: String = storage
            .conn
            .query_row(
                "SELECT name || prefix || key_hash || permissions FROM api_keys",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!everything.contains(&key));
    }

    #[test]
    fn an_enabled_key_is_accepted_with_its_permissions_and_its_use_is_recorded() {
        let mut storage = Storage::in_memory().unwrap();
        let perms = vec!["urls:read".to_string()];
        let (record, key) = storage.create_api_key("agent", &perms, None).unwrap();
        assert_eq!(storage.list_api_keys().unwrap()[0].last_used_at, None);
        let auth = storage.verify_api_key(&key).unwrap().unwrap();
        assert_eq!((auth.id, auth.permissions), (record.id, perms));
        assert!(storage.list_api_keys().unwrap()[0].last_used_at.is_some());
    }

    #[test]
    fn disabled_expired_deleted_and_unknown_keys_are_refused() {
        let mut storage = Storage::in_memory().unwrap();
        let (record, key) = storage.create_api_key("agent", &all(), None).unwrap();
        assert!(storage.set_api_key_disabled(record.id, true).unwrap());
        assert!(storage.verify_api_key(&key).unwrap().is_none());
        // a refused key is not counted as used
        assert_eq!(storage.list_api_keys().unwrap()[0].last_used_at, None);
        assert!(storage.set_api_key_disabled(record.id, false).unwrap());
        assert!(storage.verify_api_key(&key).unwrap().is_some());
        assert!(storage.verify_api_key("mh_wrong").unwrap().is_none());
        assert!(storage.verify_api_key("").unwrap().is_none());

        let past = crate::stats::now_unix() - 5;
        let (_, old) = storage.create_api_key("old", &all(), Some(past)).unwrap();
        assert!(storage.verify_api_key(&old).unwrap().is_none());
        let soon = crate::stats::now_unix() + 3600;
        let (_, fresh) = storage.create_api_key("new", &all(), Some(soon)).unwrap();
        assert!(storage.verify_api_key(&fresh).unwrap().is_some());

        assert!(storage.delete_api_key(record.id).unwrap());
        assert!(storage.verify_api_key(&key).unwrap().is_none());
        assert!(!storage.delete_api_key(record.id).unwrap());
        assert!(!storage.set_api_key_disabled(record.id, true).unwrap());
    }

    #[test]
    fn keys_from_before_permissions_come_out_with_every_permission_and_no_expiry() {
        let conn = Connection::open_in_memory().unwrap();
        let key = generate_key();
        conn.execute_batch(&format!(
            "CREATE TABLE api_keys (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                prefix TEXT NOT NULL,
                key_hash TEXT NOT NULL UNIQUE,
                created_at INTEGER NOT NULL,
                last_used_at INTEGER,
                disabled INTEGER NOT NULL DEFAULT 0 CHECK(disabled IN (0, 1))
            );
            INSERT INTO api_keys (name, prefix, key_hash, created_at)
                VALUES ('legacy', 'mh_old', '{}', 1);",
            hash_key(&key)
        ))
        .unwrap();
        init_tables(&conn).unwrap();
        // running it again must not fail on the columns that now exist
        init_tables(&conn).unwrap();
        let mut storage = Storage { conn };
        let listed = storage.list_api_keys().unwrap();
        assert_eq!(listed[0].permissions, all());
        assert_eq!(listed[0].expires_at, None);
        let auth = storage.verify_api_key(&key).unwrap().unwrap();
        assert_eq!(auth.permissions, all());
    }
}
