//! Storage operations the admin backend needs on top of the core data layer: short code
//! listing, category maintenance, the monitor check log and read-only listings.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Result as SqlResult};

use super::{CategoryRecord, CloudflareMetadata, RootDomainRecord, Storage};
use super::{StorageError, StorageResult};

/// How many monitor check rows are kept. Older rows are dropped on every insert.
const MONITOR_LOG_LIMIT: i64 = 500;

/// One row of the monitor check log
#[derive(Debug, Clone, serde::Serialize)]
pub struct MonitorCheck {
    pub id: i64,
    pub root_domain: String,
    /// Unix seconds
    pub checked_at: i64,
    /// False when the check itself failed (the stored color was left alone)
    pub ok: bool,
    pub color: Option<String>,
    pub message: String,
}

pub fn init_tables(conn: &Connection) -> SqlResult<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS monitor_checks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            root_domain TEXT NOT NULL,
            checked_at INTEGER NOT NULL,
            ok INTEGER NOT NULL CHECK(ok IN (0, 1)),
            color TEXT,
            message TEXT NOT NULL
        )",
        [],
    )?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_monitor_checks_domain ON monitor_checks(root_domain)",
        [],
    )?;
    Ok(())
}

fn row_to_domain(row: &rusqlite::Row<'_>) -> SqlResult<RootDomainRecord> {
    Ok(RootDomainRecord {
        root_domain: row.get(0)?,
        pool: row.get::<_, String>(1)?.parse().unwrap(),
        prefix: row.get(2)?,
        note: row.get(3)?,
        color: row
            .get::<_, Option<String>>(4)?
            .and_then(|s| s.parse().ok()),
        reason: row.get(5)?,
        pooled: row.get(6)?,
    })
}

impl Storage {
    /// Every root domain of the three pools: entry first, then transit, then exit
    pub fn list_all_domains(&self) -> StorageResult<Vec<RootDomainRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT root_domain, pool, prefix, note, color, reason, pooled FROM root_domains
             ORDER BY CASE pool WHEN 'entry' THEN 0 WHEN 'transit' THEN 1 ELSE 2 END, root_domain",
        )?;
        let rows = stmt
            .query_map([], row_to_domain)?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    /// Change the note of a root domain. The pool and the entry prefix never change.
    pub fn update_domain_note(
        &mut self,
        root_domain: &str,
        note: Option<String>,
    ) -> StorageResult<()> {
        let rows = self.conn.execute(
            "UPDATE root_domains SET note = ?2 WHERE root_domain = ?1",
            (root_domain, note),
        )?;
        if rows == 0 {
            return Err(StorageError::DomainNotFound(root_domain.to_string()));
        }
        Ok(())
    }

    /// Rename a category or change its note
    pub fn update_category(
        &mut self,
        id: i64,
        name: String,
        note: Option<String>,
    ) -> StorageResult<()> {
        let rows = self.conn.execute(
            "UPDATE categories SET name = ?2, note = ?3 WHERE id = ?1",
            (id, name, note),
        )?;
        if rows == 0 {
            return Err(StorageError::CategoryNotFound(id));
        }
        Ok(())
    }

    /// Delete a category. The URLs in it stay; only the links to the category go.
    pub fn delete_category(&mut self, id: i64) -> StorageResult<()> {
        self.conn
            .execute("DELETE FROM url_categories WHERE category_id = ?1", [id])?;
        let rows = self
            .conn
            .execute("DELETE FROM categories WHERE id = ?1", [id])?;
        if rows == 0 {
            return Err(StorageError::CategoryNotFound(id));
        }
        Ok(())
    }

    /// Number of URLs in each category, keyed by category ID
    pub fn category_url_counts(&self) -> StorageResult<HashMap<i64, i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT category_id, COUNT(*) FROM url_categories GROUP BY category_id")?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows.into_iter().collect())
    }

    /// Category IDs of every URL, keyed by URL ID
    pub fn url_category_map(&self) -> StorageResult<HashMap<i64, Vec<CategoryRecord>>> {
        let mut stmt = self.conn.prepare(
            "SELECT uc.url_id, c.id, c.name, c.note FROM url_categories uc
             INNER JOIN categories c ON c.id = uc.category_id ORDER BY c.name",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    CategoryRecord {
                        id: Some(row.get(1)?),
                        name: row.get(2)?,
                        note: row.get(3)?,
                    },
                ))
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        let mut map: HashMap<i64, Vec<CategoryRecord>> = HashMap::new();
        for (url_id, category) in rows {
            map.entry(url_id).or_default().push(category);
        }
        Ok(map)
    }

    /// 复核预览与批量写入共用事务，读到的版本发生冲突时整批回滚。
    pub(crate) fn with_url_transaction<E: From<StorageError>>(
        &mut self,
        edit: impl FnOnce(&Self) -> Result<(), E>,
    ) -> Result<(), E> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::from)?;
        edit(self)?;
        tx.commit().map_err(StorageError::from)?;
        Ok(())
    }

    /// Replace the categories of a URL with exactly this set
    pub(crate) fn set_url_categories(
        &self,
        url_id: i64,
        category_ids: &[i64],
    ) -> StorageResult<()> {
        self.conn
            .execute("DELETE FROM url_categories WHERE url_id = ?1", [url_id])?;
        for category_id in category_ids {
            self.conn.execute(
                "INSERT OR IGNORE INTO url_categories (url_id, category_id) VALUES (?1, ?2)",
                (url_id, category_id),
            )?;
        }
        Ok(())
    }

    /// Every (entry host, short code) pair, grouped by URL ID. A URL has one pair per entry it
    /// ever had, oldest first; they all keep working (see `docs/spec.md`).
    pub fn all_short_codes(&self) -> StorageResult<HashMap<i64, Vec<(String, String)>>> {
        let mut stmt = self
            .conn
            .prepare("SELECT url_id, entry_host, short_code FROM short_codes ORDER BY rowid")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    (row.get::<_, String>(1)?, row.get::<_, String>(2)?),
                ))
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        let mut map: HashMap<i64, Vec<(String, String)>> = HashMap::new();
        for (url_id, pair) in rows {
            map.entry(url_id).or_default().push(pair);
        }
        Ok(map)
    }

    /// Cloudflare state of every root domain that has any
    pub fn list_cloudflare_metadata(&self) -> StorageResult<Vec<CloudflareMetadata>> {
        let domains: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT root_domain FROM cloudflare_metadata ORDER BY root_domain")?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<SqlResult<Vec<_>>>()?;
            rows
        };
        let mut out = Vec::with_capacity(domains.len());
        for domain in domains {
            if let Some(meta) = self.get_cloudflare_metadata(&domain)? {
                out.push(meta);
            }
        }
        Ok(out)
    }

    /// Append one monitor check to the log
    pub fn record_monitor_check(
        &mut self,
        root_domain: &str,
        ok: bool,
        color: Option<&str>,
        message: &str,
    ) -> StorageResult<()> {
        self.conn.execute(
            "INSERT INTO monitor_checks (root_domain, checked_at, ok, color, message)
             VALUES (?1, CAST(strftime('%s', 'now') AS INTEGER), ?2, ?3, ?4)",
            (root_domain, ok, color, message),
        )?;
        self.conn.execute(
            "DELETE FROM monitor_checks WHERE id <= (SELECT MAX(id) FROM monitor_checks) - ?1",
            [MONITOR_LOG_LIMIT],
        )?;
        Ok(())
    }

    /// The newest monitor checks, newest first
    pub fn recent_monitor_checks(&self, limit: i64) -> StorageResult<Vec<MonitorCheck>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, root_domain, checked_at, ok, color, message FROM monitor_checks
             ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([limit], |row| {
                Ok(MonitorCheck {
                    id: row.get(0)?,
                    root_domain: row.get(1)?,
                    checked_at: row.get(2)?,
                    ok: row.get(3)?,
                    color: row.get(4)?,
                    message: row.get(5)?,
                })
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    /// When each root domain was last checked (unix seconds)
    pub fn last_check_times(&self) -> StorageResult<HashMap<String, i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT root_domain, MAX(checked_at) FROM monitor_checks GROUP BY root_domain",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows.into_iter().collect())
    }

    // ============================================================================
    // Plugin settings
    // ============================================================================

    /// Every saved plugin setting, by key (the keys of the two plugins do not overlap)
    pub fn list_all_plugin_settings(&self) -> StorageResult<HashMap<String, String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT key, value FROM plugin_settings")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows.into_iter().collect())
    }

    /// Set a plugin setting value. If key exists, update; otherwise insert.
    pub fn set_plugin_setting(
        &mut self,
        plugin: &str,
        key: &str,
        value: String,
    ) -> StorageResult<()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        self.conn.execute(
            "INSERT OR REPLACE INTO plugin_settings (plugin, key, value, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            (plugin, key, value, now),
        )?;
        Ok(())
    }

    /// Delete a plugin setting
    pub fn delete_plugin_setting(&mut self, plugin: &str, key: &str) -> StorageResult<()> {
        self.conn.execute(
            "DELETE FROM plugin_settings WHERE plugin = ?1 AND key = ?2",
            (plugin, key),
        )?;
        Ok(())
    }

    /// Get plugin enabled state
    pub fn get_plugin_enabled(&self, plugin: &str) -> StorageResult<bool> {
        let enabled: i64 = self
            .conn
            .query_row(
                "SELECT enabled FROM plugin_state WHERE plugin = ?1",
                [plugin],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(1);
        Ok(enabled != 0)
    }

    /// Set plugin enabled state
    pub fn set_plugin_enabled(&mut self, plugin: &str, enabled: bool) -> StorageResult<()> {
        let enabled_int = if enabled { 1 } else { 0 };
        self.conn.execute(
            "INSERT OR REPLACE INTO plugin_state (plugin, enabled) VALUES (?1, ?2)",
            (plugin, enabled_int),
        )?;
        Ok(())
    }
}
