//! 一条短链的目标网址：增删、排序、权重、启停，以及每个目标最近一次的检测结果。
//!
//! `urls.link` 是旧代码路径和导出读的那一列，它一直跟着排在最前面的那条目标。写入目标
//! 之后顺手把它同步过去，所以读 `urls.link` 的地方看到的永远是一条真实的目标。

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Result as SqlResult};

use super::types::{Candidate, TargetHealth, TargetRecord, TargetStatusRecord};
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
    pub mirrors: Vec<String>,
}

/// One row of the「网址状态」page: the target plus the short link it belongs to
#[derive(Debug, Clone)]
pub struct TargetRow {
    pub target: TargetRecord,
    pub candidate_id: i64,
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
        candidates: Vec::new(),
    })
}

/// 只切出主机名，端口及其后的原始字节始终由原链接提供。
fn host_range(link: &str) -> Option<std::ops::Range<usize>> {
    let (scheme, rest) = link.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let start = scheme.len() + 3 + authority.len() - host_port.len();
    let len = if host_port.starts_with('[') {
        host_port.find(']')? + 1
    } else {
        host_port.split(':').next()?.len()
    };
    (len > 0).then_some(start..start + len)
}

pub fn target_host(link: &str) -> Option<&str> {
    link.get(host_range(link)?)
}

pub fn with_target_host(link: &str, host: &str) -> Option<String> {
    let mut result = link.to_owned();
    result.replace_range(host_range(link)?, host);
    Some(result)
}

impl TargetRecord {
    pub fn mirrors(&self) -> Vec<String> {
        self.candidates
            .iter()
            .skip(1)
            .filter_map(|c| target_host(&c.link).map(str::to_ascii_lowercase))
            .collect()
    }
}

const SELECT_CANDIDATES: &str =
    "SELECT t.id, t.url_id, t.link, t.weight, t.enabled, t.vpn_required, t.sort_order, t.created_at,
            c.id, c.link, c.status, c.http_status, c.latency_ms, c.checked_at, c.error, u.name
     FROM url_targets t JOIN target_candidates c ON c.target_id = t.id
     JOIN urls u ON u.id = t.url_id";
const ORDER: &str = "ORDER BY t.url_id, t.sort_order, t.id, c.sort_order";

fn map_candidate(row: &rusqlite::Row<'_>) -> SqlResult<Candidate> {
    let id = row.get(8)?;
    let status = match row.get::<_, Option<String>>(10)? {
        None => None,
        Some(status) => Some(TargetStatusRecord {
            candidate_id: id,
            status: TargetHealth::parse(&status),
            http_status: row.get(11)?,
            latency_ms: row.get(12)?,
            checked_at: row.get(13)?,
            error: row.get(14)?,
        }),
    };
    Ok(Candidate {
        id,
        link: row.get(9)?,
        status,
    })
}

impl Storage {
    /// 同一条查询读取线路和候选，避免并发保存时拼出两个版本的配置。
    pub fn list_targets(&self, url_id: i64) -> StorageResult<Vec<TargetRecord>> {
        self.read_targets("WHERE t.url_id = ?1", [url_id])
    }

    pub fn all_targets(&self) -> StorageResult<Vec<TargetRecord>> {
        self.read_targets("", [])
    }

    fn read_targets(
        &self,
        filter: &str,
        params: impl rusqlite::Params,
    ) -> StorageResult<Vec<TargetRecord>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{SELECT_CANDIDATES} {filter} {ORDER}"))?;
        let mut rows = stmt.query(params)?;
        let mut targets: Vec<TargetRecord> = Vec::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            if targets.last().is_none_or(|t| t.id != id) {
                targets.push(map_target(row)?);
            }
            targets
                .last_mut()
                .unwrap()
                .candidates
                .push(map_candidate(row)?);
        }
        Ok(targets)
    }

    pub fn enabled_candidates(&self) -> StorageResult<Vec<Candidate>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{SELECT_CANDIDATES} WHERE t.enabled = 1 {ORDER}"))?;
        let rows = stmt
            .query_map([], map_candidate)?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn target_rows(&self) -> StorageResult<Vec<TargetRow>> {
        let mut stmt = self.conn.prepare(&format!("{SELECT_CANDIDATES} {ORDER}"))?;
        let rows = stmt
            .query_map([], |row| {
                let mut target = map_target(row)?;
                let candidate = map_candidate(row)?;
                target.link = candidate.link;
                Ok(TargetRow {
                    url_id: target.url_id,
                    url_name: row.get(15)?,
                    target,
                    candidate_id: candidate.id,
                    status: candidate.status,
                })
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_candidate(
        &self,
        target_id: i64,
        candidate: Option<i64>,
    ) -> StorageResult<Candidate> {
        self.conn.query_row(
            &format!("{SELECT_CANDIDATES} WHERE t.id = ?1 AND (?2 IS NULL OR c.id = ?2) ORDER BY c.sort_order LIMIT 1"),
            (target_id, candidate), map_candidate,
        ).optional()?.ok_or(StorageError::TargetNotFound(target_id))
    }

    /// 地址不变只更新次序。删除再添加会得到新编号，旧探测和旧选线均失效。
    fn sync_candidates(&self, id: i64, link: &str, mirrors: &[String]) -> StorageResult<()> {
        self.conn.execute(
            "UPDATE target_candidates SET sort_order = -1 WHERE target_id = ?1",
            [id],
        )?;
        let mut save = self.conn.prepare(
            "INSERT INTO target_candidates(target_id, link, sort_order) VALUES (?1, ?2, ?3)
             ON CONFLICT(target_id, link) DO UPDATE SET sort_order = excluded.sort_order",
        )?;
        save.execute((id, link, 0))?;
        for (index, host) in mirrors.iter().enumerate() {
            if target_host(link).is_some_and(|main| main.eq_ignore_ascii_case(host)) {
                continue;
            }
            let address = with_target_host(link, host).ok_or(StorageError::TargetNotFound(id))?;
            save.execute((id, address, index as i64 + 1))?;
        }
        self.conn.execute(
            "DELETE FROM target_candidates WHERE target_id = ?1 AND sort_order = -1",
            [id],
        )?;
        Ok(())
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
        for row in self.list_targets(url_id)? {
            if keep.contains(&row.id) {
                retained.insert(row.id);
            } else {
                self.conn
                    .execute("DELETE FROM url_targets WHERE id = ?1", [row.id])?;
            }
        }
        for (index, target) in targets.iter().enumerate() {
            let id = match target.id.filter(|id| retained.contains(id)) {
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
                    id
                }
                None => {
                    self.conn.execute(
                        "INSERT INTO url_targets (url_id, link, weight, enabled, vpn_required, sort_order, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        (
                            url_id,
                            &target.link,
                            target.weight,
                            target.enabled as i64,
                            target.vpn_required.unwrap_or(false),
                            index as i64,
                            now,
                        ),
                    )?;
                    self.conn.last_insert_rowid()
                }
            };
            self.sync_candidates(id, &target.link, &target.mirrors)?;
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
        let mirrors = self
            .read_targets("WHERE t.id = ?1", [target_id])?
            .first()
            .ok_or(StorageError::TargetNotFound(target_id))?
            .mirrors();
        let updated = self.conn.execute(
            "UPDATE url_targets SET link = ?3 WHERE url_id = ?1 AND id = ?2",
            (url_id, target_id, link),
        )?;
        if updated == 0 {
            return Err(StorageError::TargetNotFound(target_id));
        }
        self.sync_candidates(target_id, link, &mirrors)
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
            Some(id) => self.set_target_link(url_id, id, link)?,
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
                self.sync_candidates(self.conn.last_insert_rowid(), link, &[])?;
            }
        };
        Ok(())
    }

    pub fn save_target_status(&self, status: &TargetStatusRecord) -> StorageResult<()> {
        self.conn.execute(
            "UPDATE target_candidates SET status = ?2, http_status = ?3, latency_ms = ?4,
             checked_at = ?5, error = ?6 WHERE id = ?1 AND (checked_at IS NULL OR checked_at < ?5)",
            (
                status.candidate_id,
                status.status.as_str(),
                status.http_status,
                status.latency_ms,
                status.checked_at,
                &status.error,
            ),
        )?;
        Ok(())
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
    fn changing_link_keeps_target_id_and_invalidates_probe() {
        let mut storage = Storage::in_memory().unwrap();
        entry(&mut storage);
        let id = storage.create_url(url("https://a.com/")).unwrap();
        let first_id = storage.list_targets(id).unwrap()[0].id;
        storage
            .save_target_status(&crate::storage::TargetStatusRecord {
                candidate_id: storage.get_candidate(first_id, None).unwrap().id,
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
                        mirrors: Vec::new(),
                    },
                    TargetInput {
                        id: None,
                        link: "https://b.com/".to_string(),
                        weight: 50,
                        enabled: false,
                        vpn_required: None,
                        mirrors: Vec::new(),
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
        assert!(targets[0].candidates[0].status.is_none());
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
                candidate_id: storage.get_candidate(target_id, None).unwrap().id,
                status: crate::storage::TargetHealth::Down,
                http_status: Some(404),
                latency_ms: Some(5),
                checked_at: 1,
                error: Some("HTTP 404".to_string()),
            })
            .unwrap();
        storage.delete_url(id).unwrap();
        assert!(storage.list_targets(id).unwrap().is_empty());
        assert!(storage.get_candidate(target_id, None).is_err());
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
