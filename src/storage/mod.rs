mod admin_ext;
mod api_calls;
mod api_keys;
mod schema;
mod targets;
mod types;
mod visit_ext;
mod visits;

pub use crate::plugins::DomainColor;
pub use admin_ext::MonitorCheck;
pub use api_calls::{ApiCall, ApiCallFilter, Replay};
#[cfg(test)]
pub use api_keys::hash_key;
pub use api_keys::{ApiKeyRecord, ALL_PERMISSIONS};
pub use schema::initialize_schema;
pub use targets::{target_host, with_target_host, TargetInput, TargetRow};
pub use types::*;
pub use visit_ext::{EventFilter, VisitEventRow};
pub use visits::{Bucket, PeriodStats, VisitKind, VisitRecord};

use rusqlite::{Connection, OptionalExtension, Result as SqlResult};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("Domain not found: {0}")]
    DomainNotFound(String),
    #[error("URL not found: {0}")]
    UrlNotFound(i64),
    #[error("Target not found: {0}")]
    TargetNotFound(i64),
    #[error("Category not found: {0}")]
    CategoryNotFound(i64),
    #[error("Domain already exists in another pool: {0}")]
    DomainInAnotherPool(String),
    #[error("Domain already exists: {0}")]
    DomainAlreadyExists(String),
}

pub type StorageResult<T> = Result<T, StorageError>;

/// Storage layer using SQLite
pub struct Storage {
    conn: Connection,
}

#[allow(dead_code)] // Public API used in tests
impl Storage {
    /// Open or create storage at the given path
    ///
    /// The server opens several connections to the same file (admin, visits, plugins), so the
    /// connection waits for a competing writer instead of failing at once, and uses WAL so that
    /// readers do not block the writer.
    pub fn open(path: impl AsRef<Path>) -> StorageResult<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |row| {
            row.get::<_, String>(0)
        })?;
        schema::initialize_schema(&conn)?;
        Ok(Self { conn })
    }

    /// Open in-memory database for testing
    pub fn in_memory() -> StorageResult<Self> {
        let conn = Connection::open_in_memory()?;
        schema::initialize_schema(&conn)?;
        Ok(Self { conn })
    }

    /// Add a root domain to a specific pool
    /// Entry prefix is immutable - will not be updated if domain already exists
    pub fn add_domain(&mut self, domain: RootDomainRecord) -> StorageResult<()> {
        self.insert_domain(domain, "legacy")
    }

    pub fn register_domain_for_access(&mut self, domain: RootDomainRecord) -> StorageResult<()> {
        self.insert_domain(domain, "manual")
    }

    fn insert_domain(&mut self, domain: RootDomainRecord, access_mode: &str) -> StorageResult<()> {
        // Check if domain already exists in any pool
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT pool FROM root_domains WHERE root_domain = ?1",
                [&domain.root_domain],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(existing_pool) = existing {
            if existing_pool != domain.pool.to_string() {
                return Err(StorageError::DomainInAnotherPool(domain.root_domain));
            }
            // Domain already exists in same pool - return error to preserve prefix
            return Err(StorageError::DomainAlreadyExists(domain.root_domain));
        }

        // Insert new
        self.conn.execute(
            "INSERT INTO root_domains (root_domain, pool, prefix, note, color, reason, pooled, access_mode)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            (
                &domain.root_domain,
                domain.pool.to_string(),
                &domain.prefix,
                &domain.note,
                domain.color.as_ref().map(|c| c.to_string()),
                &domain.reason,
                domain.pooled,
                access_mode,
            ),
        )?;
        Ok(())
    }

    pub fn uses_legacy_access(&self, root: &str) -> StorageResult<bool> {
        self.conn
            .query_row(
                "SELECT access_mode = 'legacy' FROM root_domains WHERE root_domain = ?1",
                [root],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| StorageError::DomainNotFound(root.to_string()))
    }

    pub fn pending_legacy_domains(&self) -> StorageResult<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT d.root_domain FROM root_domains d
             LEFT JOIN cloudflare_metadata c USING (root_domain)
             WHERE d.pooled = 0 AND d.access_mode = 'legacy'
               AND c.status IS NOT 'delete_failed'
             ORDER BY d.pool, d.root_domain",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn begin_domain_access(
        &mut self,
        root: &str,
        mode: &str,
        attempt: &str,
    ) -> StorageResult<()> {
        let changed = self.conn.execute(
            "UPDATE root_domains SET access_mode = ?2, access_attempt = ?3 WHERE root_domain = ?1",
            (root, mode, attempt),
        )?;
        if changed == 0 {
            return Err(StorageError::DomainNotFound(root.to_string()));
        }
        Ok(())
    }

    pub fn finish_domain_access(
        &mut self,
        root: &str,
        attempt: &str,
        available: bool,
    ) -> StorageResult<bool> {
        Ok(self.conn.execute(
            "UPDATE root_domains SET pooled = ?3, access_attempt = NULL
             WHERE root_domain = ?1 AND access_attempt = ?2",
            (root, attempt, available),
        )? == 1)
    }

    /// Batch add root domains
    /// Each domain is processed independently - one failure doesn't affect others
    /// Returns results for each domain in the same order
    pub fn add_domains_batch(&mut self, domains: Vec<RootDomainRecord>) -> Vec<StorageResult<()>> {
        domains
            .into_iter()
            .map(|domain| self.add_domain(domain))
            .collect()
    }

    /// Get a root domain record
    pub fn get_domain(&self, root_domain: &str) -> StorageResult<RootDomainRecord> {
        self.conn
            .query_row(
                "SELECT root_domain, pool, prefix, note, color, reason, pooled
                 FROM root_domains WHERE root_domain = ?1",
                [root_domain],
                |row| {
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
                },
            )
            .map_err(|_| StorageError::DomainNotFound(root_domain.to_string()))
    }

    /// List all domains in a specific pool
    pub fn list_domains_by_pool(&self, pool: DomainPool) -> StorageResult<Vec<RootDomainRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT root_domain, pool, prefix, note, color, reason, pooled
             FROM root_domains WHERE pool = ?1 ORDER BY root_domain",
        )?;
        let domains = stmt
            .query_map([pool.to_string()], |row| {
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
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(domains)
    }

    /// Delete domains by root domain names
    /// Returns results for each domain in the same order
    pub fn delete_domains_batch(&mut self, root_domains: Vec<String>) -> Vec<StorageResult<()>> {
        root_domains
            .into_iter()
            .map(|domain| {
                let deleted = self
                    .conn
                    .execute("DELETE FROM root_domains WHERE root_domain = ?1", [&domain])?;
                if deleted == 0 {
                    Err(StorageError::DomainNotFound(domain))
                } else {
                    Ok(())
                }
            })
            .collect()
    }

    /// Delete domains by root domain names (simple version for backward compatibility)
    pub fn delete_domains(&mut self, root_domains: &[String]) -> StorageResult<usize> {
        let mut deleted = 0;
        for domain in root_domains {
            deleted += self
                .conn
                .execute("DELETE FROM root_domains WHERE root_domain = ?1", [domain])?;
        }
        Ok(deleted)
    }

    /// Update domain color and reason (called when monitor plugin reports)
    pub fn update_domain_status(
        &mut self,
        root_domain: &str,
        color: DomainColor,
        reason: String,
    ) -> StorageResult<()> {
        let rows = self.conn.execute(
            "UPDATE root_domains SET color = ?2, reason = ?3 WHERE root_domain = ?1",
            (root_domain, color.to_string(), reason),
        )?;
        if rows == 0 {
            return Err(StorageError::DomainNotFound(root_domain.to_string()));
        }
        Ok(())
    }

    /// 旧接入流程或删除操作更新入池状态时，使并发中的验证结果失效。
    pub fn update_domain_pooled(&mut self, root_domain: &str, pooled: bool) -> StorageResult<()> {
        let rows = self.conn.execute(
            "UPDATE root_domains SET pooled = ?2, access_attempt = NULL WHERE root_domain = ?1",
            (root_domain, pooled),
        )?;
        if rows == 0 {
            return Err(StorageError::DomainNotFound(root_domain.to_string()));
        }
        Ok(())
    }

    /// Create a URL record
    ///
    /// The short link is fixed here: the URL gets a random short code under its entry host.
    /// The first target is written at the same time, so every short link has one.
    pub fn create_url(&mut self, url: UrlRecord) -> StorageResult<i64> {
        self.save_url(UrlRecord { id: None, ..url }, None, None)
    }

    /// 一次提交短链、线路和分类，避免访客读到只更新了首条链接的中间状态。
    pub fn save_url(
        &mut self,
        url: UrlRecord,
        targets: Option<&[TargetInput]>,
        categories: Option<&[i64]>,
    ) -> StorageResult<i64> {
        let tx = self.conn.unchecked_transaction()?;
        let id = match url.id {
            Some(id) => {
                self.update_url_row(id, &url)?;
                id
            }
            None => self.insert_url_row(&url)?,
        };
        if let Some(targets) = targets {
            self.replace_targets(id, targets)?;
        } else {
            self.sync_first_target_from_link(id, &url.link)?;
        }
        self.ensure_short_code(id, &url.entry_domain)?;
        if let Some(ids) = categories {
            self.set_url_categories(id, ids)?;
        }
        tx.commit()?;
        Ok(id)
    }

    fn insert_url_row(&self, url: &UrlRecord) -> StorageResult<i64> {
        self.conn.execute(
            "INSERT INTO urls (name, link, note, entry_domain, transit_layers, exit_mode, transit_page_override, exit_page_override, target_mode, open_mode, prefix_length)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            (
                &url.name,
                &url.link,
                &url.note,
                &url.entry_domain,
                url.transit_layers,
                url.exit_mode.to_string(),
                url.transit_page_override.to_string(),
                url.exit_page_override.to_string(),
                url.target_mode.to_string(),
                url.open_mode.to_string(),
                url.prefix_length,
            ),
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Update a URL record. When the entry host changed, the URL also gets a short code under
    /// the new host. Short links that were already issued keep working.
    pub fn update_url(&mut self, url: UrlRecord) -> StorageResult<()> {
        url.id.ok_or(StorageError::UrlNotFound(0))?;
        self.save_url(url, None, None)?;
        Ok(())
    }

    fn update_url_row(&self, id: i64, url: &UrlRecord) -> StorageResult<()> {
        let rows = self.conn.execute(
            "UPDATE urls SET name = ?2, link = ?3, note = ?4, entry_domain = ?5, transit_layers = ?6, exit_mode = ?7, transit_page_override = ?8, exit_page_override = ?9, target_mode = ?10, open_mode = ?11, prefix_length = ?12
             WHERE id = ?1",
            (
                id,
                &url.name,
                &url.link,
                &url.note,
                &url.entry_domain,
                url.transit_layers,
                url.exit_mode.to_string(),
                url.transit_page_override.to_string(),
                url.exit_page_override.to_string(),
                url.target_mode.to_string(),
                url.open_mode.to_string(),
                url.prefix_length,
            ),
        )?;
        if rows == 0 {
            return Err(StorageError::UrlNotFound(id));
        }
        Ok(())
    }

    /// Get a URL record by ID
    pub fn get_url(&self, id: i64) -> StorageResult<UrlRecord> {
        self.conn
            .query_row(
                "SELECT id, name, link, note, entry_domain, transit_layers, exit_mode, transit_page_override, exit_page_override, target_mode, open_mode, prefix_length
                 FROM urls WHERE id = ?1",
                [id],
                |row| {
                    Ok(UrlRecord {
                        id: Some(row.get(0)?),
                        name: row.get(1)?,
                        link: row.get(2)?,
                        note: row.get(3)?,
                        entry_domain: row.get(4)?,
                        transit_layers: row.get(5)?,
                        exit_mode: row.get::<_, String>(6)?.parse().unwrap(),
                        transit_page_override: row.get::<_, String>(7)?.parse().unwrap(),
                        exit_page_override: row.get::<_, String>(8)?.parse().unwrap(),
                        target_mode: row.get::<_, String>(9)?.parse().unwrap_or_default(),
                        open_mode: row.get::<_, String>(10)?.parse().unwrap_or_default(),
                        prefix_length: row.get(11)?,
                    })
                },
            )
            .map_err(|_| StorageError::UrlNotFound(id))
    }

    /// List all URLs
    pub fn list_urls(&self) -> StorageResult<Vec<UrlRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, link, note, entry_domain, transit_layers, exit_mode, transit_page_override, exit_page_override, target_mode, open_mode, prefix_length
             FROM urls ORDER BY id",
        )?;
        let urls = stmt
            .query_map([], |row| {
                Ok(UrlRecord {
                    id: Some(row.get(0)?),
                    name: row.get(1)?,
                    link: row.get(2)?,
                    note: row.get(3)?,
                    entry_domain: row.get(4)?,
                    transit_layers: row.get(5)?,
                    exit_mode: row.get::<_, String>(6)?.parse().unwrap(),
                    transit_page_override: row.get::<_, String>(7)?.parse().unwrap(),
                    exit_page_override: row.get::<_, String>(8)?.parse().unwrap(),
                    target_mode: row.get::<_, String>(9)?.parse().unwrap_or_default(),
                    open_mode: row.get::<_, String>(10)?.parse().unwrap_or_default(),
                    prefix_length: row.get(11)?,
                })
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(urls)
    }

    /// Delete a URL
    pub fn delete_url(&mut self, id: i64) -> StorageResult<()> {
        // Delete category associations first
        self.conn
            .execute("DELETE FROM url_categories WHERE url_id = ?1", [id])?;
        let rows = self.conn.execute("DELETE FROM urls WHERE id = ?1", [id])?;
        if rows == 0 {
            return Err(StorageError::UrlNotFound(id));
        }
        Ok(())
    }

    /// Create a category
    pub fn create_category(&mut self, name: String, note: Option<String>) -> StorageResult<i64> {
        self.conn.execute(
            "INSERT INTO categories (name, note) VALUES (?1, ?2)",
            (&name, &note),
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Get a category by ID
    pub fn get_category(&self, id: i64) -> StorageResult<CategoryRecord> {
        self.conn
            .query_row(
                "SELECT id, name, note FROM categories WHERE id = ?1",
                [id],
                |row| {
                    Ok(CategoryRecord {
                        id: Some(row.get(0)?),
                        name: row.get(1)?,
                        note: row.get(2)?,
                    })
                },
            )
            .map_err(|_| StorageError::CategoryNotFound(id))
    }

    /// List all categories
    pub fn list_categories(&self) -> StorageResult<Vec<CategoryRecord>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, note FROM categories ORDER BY name")?;
        let categories = stmt
            .query_map([], |row| {
                Ok(CategoryRecord {
                    id: Some(row.get(0)?),
                    name: row.get(1)?,
                    note: row.get(2)?,
                })
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(categories)
    }

    /// Add URL to category
    pub fn add_url_to_category(&mut self, url_id: i64, category_id: i64) -> StorageResult<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO url_categories (url_id, category_id) VALUES (?1, ?2)",
            (url_id, category_id),
        )?;
        Ok(())
    }

    /// Remove URL from category
    pub fn remove_url_from_category(&mut self, url_id: i64, category_id: i64) -> StorageResult<()> {
        self.conn.execute(
            "DELETE FROM url_categories WHERE url_id = ?1 AND category_id = ?2",
            (url_id, category_id),
        )?;
        Ok(())
    }

    /// Get all categories for a URL
    pub fn get_url_categories(&self, url_id: i64) -> StorageResult<Vec<CategoryRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.name, c.note FROM categories c
             INNER JOIN url_categories uc ON c.id = uc.category_id
             WHERE uc.url_id = ?1 ORDER BY c.name",
        )?;
        let categories = stmt
            .query_map([url_id], |row| {
                Ok(CategoryRecord {
                    id: Some(row.get(0)?),
                    name: row.get(1)?,
                    note: row.get(2)?,
                })
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(categories)
    }

    /// Get all URLs in a category
    pub fn get_category_urls(&self, category_id: i64) -> StorageResult<Vec<UrlRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT u.id, u.name, u.link, u.note, u.entry_domain, u.transit_layers, u.exit_mode, u.transit_page_override, u.exit_page_override
             FROM urls u
             INNER JOIN url_categories uc ON u.id = uc.url_id
             WHERE uc.category_id = ?1 ORDER BY u.name",
        )?;
        let urls = stmt
            .query_map([category_id], |row| {
                Ok(UrlRecord {
                    id: Some(row.get(0)?),
                    name: row.get(1)?,
                    link: row.get(2)?,
                    note: row.get(3)?,
                    entry_domain: row.get(4)?,
                    transit_layers: row.get(5)?,
                    exit_mode: row.get::<_, String>(6)?.parse().unwrap(),
                    transit_page_override: row.get::<_, String>(7)?.parse().unwrap(),
                    exit_page_override: row.get::<_, String>(8)?.parse().unwrap(),
                    target_mode: crate::storage::TargetMode::Single,
                    open_mode: crate::storage::OpenMode::Direct,
                    prefix_length: 5,
                })
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(urls)
    }

    /// Get global switches
    pub fn get_switches(&self) -> StorageResult<SwitchesRecord> {
        self.conn
            .query_row(
                "SELECT dispatch, transit_page, exit_page FROM switches WHERE id = 1",
                [],
                |row| {
                    Ok(SwitchesRecord {
                        dispatch: row.get(0)?,
                        transit_page: row.get(1)?,
                        exit_page: row.get(2)?,
                    })
                },
            )
            .map_err(|e| e.into())
    }

    pub fn get_vpn_purchase_url(&self) -> StorageResult<String> {
        Ok(self.conn.query_row(
            "SELECT vpn_purchase_url FROM switches WHERE id = 1",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn update_switches(&mut self, switches: SwitchesRecord) -> StorageResult<()> {
        self.patch_switches(
            Some(switches.dispatch),
            Some(switches.transit_page),
            Some(switches.exit_page),
            None,
        )
    }

    /// 一次只写提交的设置。购买链接传空字符串清空，省略则沿用原值。
    pub fn patch_switches(
        &mut self,
        dispatch: Option<bool>,
        transit_page: Option<bool>,
        exit_page: Option<bool>,
        vpn_purchase_url: Option<&str>,
    ) -> StorageResult<()> {
        self.conn.execute(
            "UPDATE switches SET dispatch = COALESCE(?1, dispatch),
                                 transit_page = COALESCE(?2, transit_page),
                                 exit_page = COALESCE(?3, exit_page),
                                 vpn_purchase_url = COALESCE(?4, vpn_purchase_url)
             WHERE id = 1",
            (dispatch, transit_page, exit_page, vpn_purchase_url),
        )?;
        Ok(())
    }

    /// Set short code mapping for a URL
    pub fn set_url_short_code(
        &mut self,
        url_id: i64,
        entry_host: &str,
        short_code: &str,
    ) -> StorageResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO short_codes (entry_host, short_code, url_id) VALUES (?1, ?2, ?3)",
            (entry_host, short_code, url_id),
        )?;
        Ok(())
    }

    /// Short code of a URL under the given entry host. Creates a random one when the URL has
    /// none under that host yet.
    pub fn ensure_short_code(&self, url_id: i64, entry_host: &str) -> StorageResult<String> {
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT short_code FROM short_codes WHERE entry_host = ?1 AND url_id = ?2 ORDER BY rowid LIMIT 1",
                (entry_host, url_id),
                |row| row.get(0),
            )
            .optional()?;
        if let Some(code) = existing {
            return Ok(code);
        }
        let mut rng = rand::thread_rng();
        for _ in 0..16 {
            let code = Self::random_short_code(&mut rng);
            let inserted = self.conn.execute(
                "INSERT OR IGNORE INTO short_codes (entry_host, short_code, url_id) VALUES (?1, ?2, ?3)",
                (entry_host, &code, url_id),
            )?;
            if inserted == 1 {
                return Ok(code);
            }
        }
        Err(StorageError::Database(
            rusqlite::Error::StatementChangedRows(0),
        ))
    }

    /// All (entry host, short code) pairs of a URL
    pub fn list_short_codes(&self, url_id: i64) -> StorageResult<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT entry_host, short_code FROM short_codes WHERE url_id = ?1 ORDER BY rowid",
        )?;
        let rows = stmt
            .query_map([url_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    fn random_short_code<R: rand::Rng>(rng: &mut R) -> String {
        const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
        (0..7)
            .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
            .collect()
    }

    /// Save Cloudflare metadata for a root domain
    pub fn save_cloudflare_metadata(&mut self, metadata: CloudflareMetadata) -> StorageResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO cloudflare_metadata
             (root_domain, zone_id, at_record_id, wildcard_record_id, cert_configured, ns_switched, cert_path, cert_key_path, status, failed_step, last_error, ns_records, ssl_mode)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            (
                &metadata.root_domain,
                &metadata.zone_id,
                &metadata.at_record_id,
                &metadata.wildcard_record_id,
                metadata.cert_configured,
                metadata.ns_switched,
                &metadata.cert_path,
                &metadata.cert_key_path,
                &metadata.status,
                &metadata.failed_step,
                &metadata.last_error,
                if metadata.ns_records.is_empty() {
                    None
                } else {
                    Some(metadata.ns_records.join(","))
                },
                &metadata.ssl_mode,
            ),
        )?;
        Ok(())
    }

    /// Get URL by entry host and short code
    pub fn get_url_by_entry_and_code(
        &self,
        entry_host: &str,
        short_code: &str,
    ) -> StorageResult<UrlRecord> {
        let url_id: i64 = self
            .conn
            .query_row(
                "SELECT url_id FROM short_codes WHERE entry_host = ?1 AND short_code = ?2",
                (entry_host, short_code),
                |row| row.get(0),
            )
            .map_err(|_| StorageError::UrlNotFound(0))?;

        self.get_url(url_id)
    }

    /// Get Cloudflare metadata for a root domain
    pub fn get_cloudflare_metadata(
        &self,
        root_domain: &str,
    ) -> StorageResult<Option<CloudflareMetadata>> {
        let row = self
            .conn
            .query_row(
                "SELECT root_domain, zone_id, at_record_id, wildcard_record_id, cert_configured, ns_switched, cert_path, cert_key_path, status, failed_step, last_error, ns_records, ssl_mode
                 FROM cloudflare_metadata WHERE root_domain = ?1",
                [root_domain],
                |row| {
                    Ok(CloudflareMetadata {
                        root_domain: row.get(0)?,
                        zone_id: row.get(1)?,
                        at_record_id: row.get(2)?,
                        wildcard_record_id: row.get(3)?,
                        cert_configured: row.get(4)?,
                        ns_switched: row.get(5)?,
                        cert_path: row.get(6)?,
                        cert_key_path: row.get(7)?,
                        status: row.get(8)?,
                        ssl_mode: row.get(12)?,
                        failed_step: row.get(9)?,
                        last_error: row.get(10)?,
                        ns_records: row
                            .get::<_, Option<String>>(11)?
                            .map(|s| {
                                s.split(',')
                                    .filter(|p| !p.is_empty())
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Delete Cloudflare metadata for a root domain
    /// Returns whether a row existed
    pub fn delete_cloudflare_metadata(&mut self, root_domain: &str) -> StorageResult<bool> {
        let rows = self.conn.execute(
            "DELETE FROM cloudflare_metadata WHERE root_domain = ?1",
            [root_domain],
        )?;
        Ok(rows > 0)
    }
}
