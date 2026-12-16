//! 一条短链的目标网址：增删、排序、权重、启停，以及每个目标最近一次的检测结果。
//!
//! `urls.link` 是旧代码路径和导出读的那一列，它一直跟着排在最前面的那条目标。写入目标
//! 之后顺手把它同步过去，所以读 `urls.link` 的地方看到的永远是一条真实的目标。

use std::collections::{HashMap, HashSet, VecDeque};

use rusqlite::{OptionalExtension, Result as SqlResult};

use super::types::{TargetHealth, TargetRecord, TargetStatusRecord};
use super::{Storage, StorageError, StorageResult};

/// A target as it comes in from the form or the API, before it has an id
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetInput {
    /// Set when the row already existed, so its probe result survives the save
    pub id: Option<i64>,
    pub link: String,
    pub weight: i32,
    pub enabled: bool,
    /// 旧调用方省略此项时保留已有标记。
    pub vpn_required: Option<bool>,
}

/// One row of the「网址状态」page: the target plus the short link it belongs to
#[derive(Debug, Clone)]
pub struct TargetRow {
    pub target: TargetRecord,
    pub url_id: i64,
    pub url_name: String,
    pub status: Option<TargetStatusRecord>,
}

fn map_target(row: &rusqlite::Row<'_>) -> SqlResult<TargetRecord> {
    Ok(TargetRecord {
        id: row.get(0)?,
        url_id: row.get(1)?,
        link: row.get(2)?,
        weight: row.get(3)?,
        enabled: row.get::<_, i64>(4)? != 0,
        vpn_required: row.get::<_, i64>(5)? != 0,
        sort_order: row.get(6)?,
        created_at: row.get(7)?,
    })
}

fn map_status(row: &rusqlite::Row<'_>) -> SqlResult<TargetStatusRecord> {
    Ok(TargetStatusRecord {
        target_id: row.get(0)?,
        status: TargetHealth::parse(&row.get::<_, String>(1)?),
        http_status: row.get(2)?,
        latency_ms: row.get(3)?,
        checked_at: row.get(4)?,
        error: row.get(5)?,
    })
}

const TARGET_COLUMNS: &str =
    "id, url_id, link, weight, enabled, vpn_required, sort_order, created_at";
const STATUS_COLUMNS: &str = "target_id, status, http_status, latency_ms, checked_at, error";

impl Storage {
    /// Every target of one short link, in the order it is tried
    pub fn list_targets(&self, url_id: i64) -> StorageResult<Vec<TargetRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {} FROM url_targets WHERE url_id = ?1 ORDER BY sort_order, id",
            TARGET_COLUMNS
        ))?;
        let rows = stmt
            .query_map([url_id], map_target)?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    /// Every target of every short link, for the background probe
    pub fn list_enabled_targets(&self) -> StorageResult<Vec<TargetRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {} FROM url_targets WHERE enabled = 1 ORDER BY url_id, sort_order, id",
            TARGET_COLUMNS
        ))?;
        let rows = stmt
            .query_map([], map_target)?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    /// Targets with their short link and latest probe result, newest failures first on the page
    pub fn target_rows(&self) -> StorageResult<Vec<TargetRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.url_id, t.link, t.weight, t.enabled, t.vpn_required, t.sort_order, t.created_at,
                    u.name,
                    s.target_id, s.status, s.http_status, s.latency_ms, s.checked_at, s.error
             FROM url_targets t
             JOIN urls u ON u.id = t.url_id
             LEFT JOIN target_status s ON s.target_id = t.id
             ORDER BY u.id, t.sort_order, t.id",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let mut target = map_target(row)?;
                let url_name: String = row.get(8)?;
                let status = match row.get::<_, Option<i64>>(9)? {
                    Some(id) => Some(TargetStatusRecord {
                        target_id: id,
                        status: TargetHealth::parse(&row.get::<_, String>(10)?),
                        http_status: row.get(11)?,
                        latency_ms: row.get(12)?,
                        checked_at: row.get(13)?,
                        error: row.get(14)?,
                    }),
                    None => None,
                };
                // the joined columns sit after the target's own columns
                target.url_id = row.get(1)?;
                Ok(TargetRow {
                    url_id: target.url_id,
                    url_name,
                    target,
                    status,
                })
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_target(&self, id: i64) -> StorageResult<TargetRecord> {
        self.conn
            .query_row(
                &format!("SELECT {} FROM url_targets WHERE id = ?1", TARGET_COLUMNS),
                [id],
                map_target,
            )
            .optional()?
            .ok_or(StorageError::TargetNotFound(id))
    }

    /// Replace the whole set of targets of a short link. Rows whose id is still present are
    /// updated in place (so their probe result is kept), the rest are inserted, and rows that
    /// are gone are deleted. `urls.link` follows the first target.
    pub fn replace_targets(&self, url_id: i64, targets: &[TargetInput]) -> StorageResult<()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let keep: HashSet<i64> = targets.iter().filter_map(|t| t.id).collect();
        let mut retained = HashSet::new();
        // 旧客户端可能只回传链接。排除已有编号的行，按相同链接出现的顺序逐一匹配。
        let mut previous: HashMap<String, VecDeque<bool>> = HashMap::new();
        for row in self.list_targets(url_id)? {
            if keep.contains(&row.id) {
                retained.insert(row.id);
            } else {
                previous
                    .entry(row.link)
                    .or_default()
                    .push_back(row.vpn_required);
                self.conn
                    .execute("DELETE FROM url_targets WHERE id = ?1", [row.id])?;
            }
        }
        for (index, target) in targets.iter().enumerate() {
            match target.id.filter(|id| retained.contains(id)) {
                Some(id) => {
                    self.conn.execute(
                        "UPDATE url_targets SET link = ?2, weight = ?3, enabled = ?4,
                         vpn_required = COALESCE(?5, vpn_required), sort_order = ?6
                         WHERE id = ?1",
                        (
                            id,
                            &target.link,
                            target.weight,
                            target.enabled,
                            target.vpn_required,
                            index as i64,
                        ),
                    )?;
                }
                None => {
                    let old_flag = previous.get_mut(&target.link).and_then(VecDeque::pop_front);
                    self.conn.execute(
                        "INSERT INTO url_targets (url_id, link, weight, enabled, vpn_required, sort_order, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        (
                            url_id,
                            &target.link,
                            target.weight,
                            target.enabled as i64,
                            target.vpn_required.or(old_flag).unwrap_or(false),
                            index as i64,
                            now,
                        ),
                    )?;
                }
            }
        }
        self.sync_first_link(url_id)
    }

    /// 批量替换只写命中的链接，保留线路编号、次序、权重和所有标记。
    pub(crate) fn set_target_link(
        &self,
        url_id: i64,
        target_id: i64,
        link: &str,
    ) -> StorageResult<()> {
        let updated = self.conn.execute(
            "UPDATE url_targets SET link = ?3 WHERE url_id = ?1 AND id = ?2",
            (url_id, target_id, link),
        )?;
        if updated == 0 {
            return Err(StorageError::TargetNotFound(target_id));
        }
        Ok(())
    }

    /// `urls.link` follows the first target, so code that still reads it sees a real target
    pub fn sync_first_link(&self, url_id: i64) -> StorageResult<()> {
        let first: Option<String> = self
            .conn
            .query_row(
                "SELECT link FROM url_targets WHERE url_id = ?1 ORDER BY sort_order, id LIMIT 1",
                [url_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(link) = first {
            self.conn
                .execute("UPDATE urls SET link = ?2 WHERE id = ?1", (url_id, &link))?;
        }
        Ok(())
    }

    /// Keep `urls.link`'s target in step when only the short link's `link` was changed (the
    /// rotate path and old clients).
    pub fn sync_first_target_from_link(&self, url_id: i64, link: &str) -> StorageResult<()> {
        let first: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM url_targets WHERE url_id = ?1 ORDER BY sort_order, id LIMIT 1",
                [url_id],
                |row| row.get(0),
            )
            .optional()?;
        match first {
            Some(id) => {
                self.conn
                    .execute("UPDATE url_targets SET link = ?2 WHERE id = ?1", (id, link))?;
            }
            None => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                self.conn.execute(
                    "INSERT INTO url_targets (url_id, link, weight, enabled, sort_order, created_at)
                     VALUES (?1, ?2, 100, 1, 0, ?3)",
                    (url_id, link, now),
                )?;
            }
        };
        Ok(())
    }

    /// Store the latest probe result of one target, replacing the previous one
    pub fn save_target_status(&mut self, status: &TargetStatusRecord) -> StorageResult<()> {
        self.conn.execute(
            "INSERT INTO target_status (target_id, status, http_status, latency_ms, checked_at, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(target_id) DO UPDATE SET
                status = excluded.status,
                http_status = excluded.http_status,
                latency_ms = excluded.latency_ms,
                checked_at = excluded.checked_at,
                error = excluded.error",
            (
                status.target_id,
                status.status.as_str(),
                status.http_status,
                status.latency_ms,
                status.checked_at,
                &status.error,
            ),
        )?;
        Ok(())
    }

    #[allow(dead_code)] // 单条查询供测试和后续页面使用
    pub fn get_target_status(&self, target_id: i64) -> StorageResult<Option<TargetStatusRecord>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {} FROM target_status WHERE target_id = ?1",
                    STATUS_COLUMNS
                ),
                [target_id],
                map_status,
            )
            .optional()?)
    }

    /// Latest probe result of every target, keyed by target id
    pub fn all_target_statuses(
        &self,
    ) -> StorageResult<std::collections::HashMap<i64, TargetStatusRecord>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {} FROM target_status", STATUS_COLUMNS))?;
        let rows = stmt.query_map([], map_status)?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let status = row?;
            map.insert(status.target_id, status);
        }
        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{DomainPool, OpenMode, RootDomainRecord, TargetMode, UrlRecord};

    fn entry(storage: &mut Storage) {
        storage
            .add_domain(RootDomainRecord {
                root_domain: "entry1.com".to_string(),
                pool: DomainPool::Entry,
                prefix: Some("go".to_string()),
                note: None,
                color: None,
                reason: None,
                pooled: true,
            })
            .unwrap();
    }

    fn url(link: &str) -> UrlRecord {
        UrlRecord {
            id: None,
            name: "测试".to_string(),
            link: link.to_string(),
            note: None,
            entry_domain: "go.entry1.com".to_string(),
            transit_layers: 0,
            exit_mode: crate::storage::ExitMode::DirectJump,
            transit_page_override: crate::storage::PageOverride::FollowGlobal,
            exit_page_override: crate::storage::PageOverride::FollowGlobal,
            target_mode: TargetMode::Single,
            open_mode: OpenMode::Direct,
            prefix_length: 5,
        }
    }

    #[test]
    fn a_new_short_link_starts_with_one_target() {
        let mut storage = Storage::in_memory().unwrap();
        entry(&mut storage);
        let id = storage.create_url(url("https://a.com/")).unwrap();
        let targets = storage.list_targets(id).unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].link, "https://a.com/");
        assert!(targets[0].enabled);
        assert_eq!(targets[0].weight, 100);
        // urls.link 跟着第一条目标
        assert_eq!(storage.get_url(id).unwrap().link, "https://a.com/");
    }

    #[test]
    fn replacing_targets_keeps_ids_and_probe_results() {
        let mut storage = Storage::in_memory().unwrap();
        entry(&mut storage);
        let id = storage.create_url(url("https://a.com/")).unwrap();
        let first_id = storage.list_targets(id).unwrap()[0].id;
        storage
            .save_target_status(&crate::storage::TargetStatusRecord {
                target_id: first_id,
                status: crate::storage::TargetHealth::Available,
                http_status: Some(200),
                latency_ms: Some(20),
                checked_at: 1,
                error: None,
            })
            .unwrap();

        storage
            .replace_targets(
                id,
                &[
                    TargetInput {
                        id: Some(first_id),
                        link: "https://a.com/new".to_string(),
                        weight: 200,
                        enabled: true,
                        vpn_required: None,
                    },
                    TargetInput {
                        id: None,
                        link: "https://b.com/".to_string(),
                        weight: 50,
                        enabled: false,
                        vpn_required: None,
                    },
                ],
            )
            .unwrap();
        let targets = storage.list_targets(id).unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].id, first_id, "已存在的目标保留编号");
        assert_eq!(targets[0].weight, 200);
        assert_eq!(targets[0].link, "https://a.com/new");
        assert!(!targets[1].enabled);
        // 检测结果跟着目标编号走
        let status = storage.get_target_status(first_id).unwrap().unwrap();
        assert_eq!(status.status, crate::storage::TargetHealth::Available);
        // 第一条目标同步到 urls.link
        assert_eq!(storage.get_url(id).unwrap().link, "https://a.com/new");
    }

    #[test]
    fn removing_every_target_leaves_urls_link_alone() {
        let mut storage = Storage::in_memory().unwrap();
        entry(&mut storage);
        let id = storage.create_url(url("https://a.com/")).unwrap();
        storage.replace_targets(id, &[]).unwrap();
        assert!(storage.list_targets(id).unwrap().is_empty());
        assert_eq!(storage.get_url(id).unwrap().link, "https://a.com/");
    }

    #[test]
    fn changing_the_link_changes_the_first_target() {
        let mut storage = Storage::in_memory().unwrap();
        entry(&mut storage);
        let id = storage.create_url(url("https://a.com/")).unwrap();
        let mut record = storage.get_url(id).unwrap();
        record.link = "https://changed.com/x".to_string();
        storage.update_url(record).unwrap();
        assert_eq!(
            storage.list_targets(id).unwrap()[0].link,
            "https://changed.com/x"
        );
    }

    #[test]
    fn deleting_a_short_link_deletes_its_targets_and_status() {
        let mut storage = Storage::in_memory().unwrap();
        entry(&mut storage);
        let id = storage.create_url(url("https://a.com/")).unwrap();
        let target_id = storage.list_targets(id).unwrap()[0].id;
        storage
            .save_target_status(&crate::storage::TargetStatusRecord {
                target_id,
                status: crate::storage::TargetHealth::Down,
                http_status: Some(404),
                latency_ms: Some(5),
                checked_at: 1,
                error: Some("HTTP 404".to_string()),
            })
            .unwrap();
        storage.delete_url(id).unwrap();
        assert!(storage.list_targets(id).unwrap().is_empty());
        assert!(storage.get_target_status(target_id).unwrap().is_none());
    }

    #[test]
    fn an_old_database_gets_each_link_as_its_first_target() {
        // 模拟升级前的库：urls 只有一列 link，没有目标表
        let path = std::env::temp_dir().join(format!(
            "tiaotiaomao-target-migration-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE urls (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    name TEXT NOT NULL,
                    link TEXT NOT NULL,
                    note TEXT,
                    entry_domain TEXT NOT NULL,
                    transit_layers INTEGER NOT NULL DEFAULT 2,
                    exit_mode TEXT NOT NULL DEFAULT 'direct',
                    transit_page_override TEXT NOT NULL DEFAULT 'follow',
                    exit_page_override TEXT NOT NULL DEFAULT 'follow'
                );
                INSERT INTO urls (name, link, entry_domain) VALUES ('旧短链', 'https://old.com/', 'go.entry1.com');",
            )
            .unwrap();
        }
        let storage = Storage::open(&path).unwrap();
        // 迁移后：一条目标，编号 1，旧链接原样保留
        let rows = storage.target_rows().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].url_id, 1);
        assert_eq!(rows[0].target.link, "https://old.com/");
        assert_eq!(rows[0].url_name, "旧短链");
        drop(storage);
        // 再启动一次不会重复插入
        let storage = Storage::open(&path).unwrap();
        assert_eq!(storage.target_rows().unwrap().len(), 1);
        drop(storage);
        let _ = std::fs::remove_file(&path);
    }
}
