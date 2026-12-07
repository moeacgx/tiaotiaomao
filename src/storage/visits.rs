//! Visit statistics: how often each short link was opened at each entry, per day, split into
//! people and crawlers, and how many different people that was.
//!
//! - `visit_daily`: one counter per (short link, entry root domain, day, kind). The entry is
//!   kept as its root domain; the host `前缀.根域名` follows from it because the prefix never
//!   changes. There is no foreign key to the domain pool, so the history survives the domain
//!   being removed. It does have one to `urls`: deleting a short link deletes its statistics.
//! - `visitor_daily`: one row per (day, short link, entry, visitor) for people only. The visitor
//!   is a truncated SHA-256 of a salt that changes every day, the client address and the
//!   User-Agent, so no address is stored and a visitor cannot be followed from one day to the
//!   next. Rows older than 31 days are removed.
//! - `visitor_salt`: the salt of each day, made on the first visit of the day.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{params, Connection, OptionalExtension, Result as SqlResult};
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};
use time::Date;

use super::{Storage, StorageResult};
use crate::stats::DayRanges;

static VISIT_WRITES: AtomicU64 = AtomicU64::new(0);

/// Who made a visit
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisitKind {
    Human,
    Bot,
}

impl VisitKind {
    pub fn as_str(self) -> &'static str {
        match self {
            VisitKind::Human => "human",
            VisitKind::Bot => "bot",
        }
    }
}

/// One valid entry visit to be counted
#[derive(Debug, Clone, Copy)]
pub struct VisitRecord<'a> {
    pub url_id: i64,
    /// Root domain of the entry the visit came in on
    pub entry_root: &'a str,
    pub day: &'a str,
    pub kind: VisitKind,
    /// The visitor hash. Only people are tracked; it is ignored for crawlers.
    pub visitor: Option<&'a str>,
    /// Hour of the day in the operator's time zone, 0 to 23
    pub hour: u8,
    /// Unix seconds
    pub at: i64,
    /// Client address as `ip_store` wrote it: masked, full, or none when storing is off
    pub ip: Option<&'a str>,
    /// User-Agent of the request; empty when the request had none
    pub user_agent: &'a str,
}

/// Visits of one period
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bucket {
    pub human: i64,
    pub bot: i64,
    /// Different people, counted per day and added up over the days of the period. The visitor
    /// hash changes every day, so one person on two days counts twice.
    pub visitors: i64,
}

impl Bucket {
    pub fn total(&self) -> i64 {
        self.human + self.bot
    }
}

impl Serialize for Bucket {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("Bucket", 4)?;
        out.serialize_field("total", &self.total())?;
        out.serialize_field("human", &self.human)?;
        out.serialize_field("bot", &self.bot)?;
        out.serialize_field("visitors", &self.visitors)?;
        out.end()
    }
}

/// The four periods of one row
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct PeriodStats {
    pub today: Bucket,
    pub yesterday: Bucket,
    pub last_7_days: Bucket,
    pub last_30_days: Bucket,
}

impl PeriodStats {
    /// Put a figure of `day` into every period that contains the day. This is the one place that
    /// decides which period a day belongs to.
    fn add(&mut self, ranges: &DayRanges, day: &str, apply: impl Fn(&mut Bucket)) {
        if day == ranges.today {
            apply(&mut self.today);
        }
        if day == ranges.yesterday {
            apply(&mut self.yesterday);
        }
        if day >= ranges.last_7_days_from.as_str() && day <= ranges.today.as_str() {
            apply(&mut self.last_7_days);
        }
        if day >= ranges.last_30_days_from.as_str() && day <= ranges.today.as_str() {
            apply(&mut self.last_30_days);
        }
    }

    fn add_visits(&mut self, ranges: &DayRanges, day: &str, kind: &str, count: i64) {
        self.add(ranges, day, |bucket| match kind {
            "human" => bucket.human += count,
            _ => bucket.bot += count,
        });
    }

    fn add_visitors(&mut self, ranges: &DayRanges, day: &str, count: i64) {
        self.add(ranges, day, |bucket| bucket.visitors += count);
    }
}

/// Statistics of the four periods, by short link, by entry and over everything
#[derive(Debug, Clone, Default)]
pub struct VisitStats {
    pub by_url: HashMap<i64, PeriodStats>,
    /// Keyed by entry root domain
    pub by_entry: HashMap<String, PeriodStats>,
    pub total: PeriodStats,
}

pub fn init_tables(conn: &Connection) -> SqlResult<()> {
    migrate_visit_daily(conn)?;
    super::visit_ext::init_tables(conn)?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS visit_daily (
            url_id INTEGER NOT NULL,
            entry_root TEXT NOT NULL,
            day TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('human', 'bot')),
            count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (url_id, entry_root, day, kind),
            FOREIGN KEY (url_id) REFERENCES urls(id) ON DELETE CASCADE
        )",
        [],
    )?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_visit_daily_day ON visit_daily(day)",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS visitor_daily (
            day TEXT NOT NULL,
            url_id INTEGER NOT NULL,
            entry_root TEXT NOT NULL,
            visitor TEXT NOT NULL,
            PRIMARY KEY (day, url_id, entry_root, visitor),
            FOREIGN KEY (url_id) REFERENCES urls(id) ON DELETE CASCADE
        )",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS visitor_salt (
            day TEXT PRIMARY KEY,
            salt TEXT NOT NULL
        )",
        [],
    )?;
    Ok(())
}

/// A `visit_daily` made before visits were split into people and crawlers has no `kind` column
/// (and called the entry `entry_domain`). Its rows are kept and count as people.
fn migrate_visit_daily(conn: &Connection) -> SqlResult<()> {
    let columns: Vec<String> = {
        let mut stmt = conn.prepare("PRAGMA table_info(visit_daily)")?;
        let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
        names.collect::<SqlResult<Vec<_>>>()?
    };
    if columns.is_empty() || columns.iter().any(|c| c == "kind") {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "ALTER TABLE visit_daily RENAME TO visit_daily_old;
         CREATE TABLE visit_daily (
            url_id INTEGER NOT NULL,
            entry_root TEXT NOT NULL,
            day TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('human', 'bot')),
            count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (url_id, entry_root, day, kind),
            FOREIGN KEY (url_id) REFERENCES urls(id) ON DELETE CASCADE
         );
         INSERT INTO visit_daily (url_id, entry_root, day, kind, count)
            SELECT url_id, entry_domain, day, 'human', count FROM visit_daily_old;
         DROP TABLE visit_daily_old;",
    )?;
    tx.commit()
}

fn random_salt() -> String {
    let bytes: [u8; 16] = rand::random();
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// `day` moved back by `days` calendar days, still `YYYY-MM-DD`. A malformed day is returned
/// unchanged, so a broken input never turns into a deletion of the wrong range.
pub fn day_back(day: &str, days: i64) -> String {
    let Ok(date) = Date::parse(
        day,
        &time::macros::format_description!("[year]-[month]-[day]"),
    ) else {
        return day.to_string();
    };
    crate::stats::day_string(date - time::Duration::days(days))
}

impl Storage {
    /// The salt of the day in `ranges`. The first call of a day makes it, and also removes the
    /// visitor rows and salts that have passed the keep window, so the clean-up costs one pass a
    /// day and needs no timer.
    pub fn visitor_salt(&mut self, ranges: &DayRanges) -> StorageResult<String> {
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT salt FROM visitor_salt WHERE day = ?1",
                [&ranges.today],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(salt) = existing {
            return Ok(salt);
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO visitor_salt (day, salt) VALUES (?1, ?2)",
            (&ranges.today, random_salt()),
        )?;
        tx.execute(
            "DELETE FROM visitor_daily WHERE day < ?1",
            [&ranges.keep_from],
        )?;
        tx.execute(
            "DELETE FROM visitor_salt WHERE day < ?1",
            [&ranges.keep_from],
        )?;
        let salt: String = tx.query_row(
            "SELECT salt FROM visitor_salt WHERE day = ?1",
            [&ranges.today],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(salt)
    }

    /// Count one visit: the day's counter goes up by one, the hour's counter too, the visit is
    /// kept for the recent-visitor list, and a person is noted as a visitor of the day (once,
    /// however often they come back). Every 100 visits the old event rows are removed.
    pub fn record_visit(&mut self, visit: &VisitRecord<'_>) -> StorageResult<()> {
        let count = VISIT_WRITES.fetch_add(1, Ordering::Relaxed) + 1;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO visit_daily (url_id, entry_root, day, kind, count)
             VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT(url_id, entry_root, day, kind) DO UPDATE SET count = count + 1",
            params![
                visit.url_id,
                visit.entry_root,
                visit.day,
                visit.kind.as_str()
            ],
        )?;
        if let (VisitKind::Human, Some(visitor)) = (visit.kind, visit.visitor) {
            tx.execute(
                "INSERT OR IGNORE INTO visitor_daily (day, url_id, entry_root, visitor)
                 VALUES (?1, ?2, ?3, ?4)",
                params![visit.day, visit.url_id, visit.entry_root, visitor],
            )?;
        }
        Self::record_visit_extra(&tx, visit, count)?;
        tx.commit()?;
        Ok(())
    }

    /// The four periods for every short link and entry that has visits. All four go through
    /// `PeriodStats::add`, which reads the day ranges and nothing else.
    pub fn visit_stats(&self, ranges: &DayRanges) -> StorageResult<VisitStats> {
        let mut stats = VisitStats::default();

        let mut stmt = self.conn.prepare(
            "SELECT url_id, entry_root, day, kind, count FROM visit_daily
             WHERE day >= ?1 AND day <= ?2",
        )?;
        let rows = stmt.query_map([&ranges.last_30_days_from, &ranges.today], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?;
        for row in rows {
            let (url_id, entry, day, kind, count) = row?;
            stats
                .by_url
                .entry(url_id)
                .or_default()
                .add_visits(ranges, &day, &kind, count);
            stats
                .by_entry
                .entry(entry)
                .or_default()
                .add_visits(ranges, &day, &kind, count);
            stats.total.add_visits(ranges, &day, &kind, count);
        }

        let window = [&ranges.last_30_days_from, &ranges.today];
        let mut by_url = self.conn.prepare(
            "SELECT url_id, day, COUNT(DISTINCT visitor) FROM visitor_daily
             WHERE day >= ?1 AND day <= ?2 GROUP BY url_id, day",
        )?;
        for row in by_url.query_map(window, |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })? {
            let (url_id, day, count) = row?;
            stats
                .by_url
                .entry(url_id)
                .or_default()
                .add_visitors(ranges, &day, count);
        }

        let mut by_entry = self.conn.prepare(
            "SELECT entry_root, day, COUNT(DISTINCT visitor) FROM visitor_daily
             WHERE day >= ?1 AND day <= ?2 GROUP BY entry_root, day",
        )?;
        for row in by_entry.query_map(window, |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })? {
            let (entry, day, count) = row?;
            stats
                .by_entry
                .entry(entry)
                .or_default()
                .add_visitors(ranges, &day, count);
        }

        // over everything, a person who opened two entries on one day is still one visitor
        let mut overall = self.conn.prepare(
            "SELECT day, COUNT(DISTINCT visitor) FROM visitor_daily
             WHERE day >= ?1 AND day <= ?2 GROUP BY day",
        )?;
        for row in overall.query_map(window, |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })? {
            let (day, count) = row?;
            stats.total.add_visitors(ranges, &day, count);
        }
        Ok(stats)
    }

    /// Tests that break the statistics on purpose to see that visits still go through
    #[cfg(test)]
    pub fn drop_visit_tables_for_test(&self) {
        self.conn
            .execute_batch("DROP TABLE visit_daily; DROP TABLE visitor_daily;")
            .unwrap();
    }

    /// Number of unique-visitor rows (tests of the clean-up)
    #[cfg(test)]
    pub fn visitor_rows_for_test(&self) -> i64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM visitor_daily", [], |row| row.get(0))
            .unwrap()
    }

    #[cfg(test)]
    pub fn insert_visitor_row_for_test(&self, day: &str, url_id: i64, entry: &str, visitor: &str) {
        self.conn
            .execute(
                "INSERT INTO visitor_daily (day, url_id, entry_root, visitor) VALUES (?1, ?2, ?3, ?4)",
                params![day, url_id, entry, visitor],
            )
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::DomainPool;
    use crate::storage::{ExitMode, PageOverride, RootDomainRecord, UrlRecord};
    use time::{Date, Month};

    /// 2026-03-10 12:00 in UTC+8
    fn ranges() -> DayRanges {
        let noon = Date::from_calendar_date(2026, Month::March, 10)
            .unwrap()
            .with_hms(4, 0, 0)
            .unwrap()
            .assume_utc()
            .unix_timestamp();
        DayRanges::at(noon, 8)
    }

    fn storage_with_urls(n: usize) -> (Storage, Vec<i64>) {
        let mut storage = Storage::in_memory().unwrap();
        storage
            .add_domain(RootDomainRecord {
                root_domain: "entry.com".into(),
                pool: DomainPool::Entry,
                prefix: Some("go".into()),
                note: None,
                color: None,
                reason: None,
                pooled: true,
            })
            .unwrap();
        let ids = (0..n)
            .map(|i| {
                storage
                    .create_url(UrlRecord {
                        id: None,
                        name: format!("链接{}", i),
                        link: "https://t.example".into(),
                        note: None,
                        entry_domain: "go.entry.com".into(),
                        transit_layers: 2,
                        exit_mode: ExitMode::DirectJump,
                        transit_page_override: PageOverride::FollowGlobal,
                        exit_page_override: PageOverride::FollowGlobal,
                        target_mode: crate::storage::TargetMode::Single,
                        open_mode: crate::storage::OpenMode::Direct,
                        prefix_length: 5,
                    })
                    .unwrap()
            })
            .collect();
        (storage, ids)
    }

    fn visit(storage: &mut Storage, url: i64, entry: &str, day: &str, kind: VisitKind) {
        storage
            .record_visit(&VisitRecord {
                url_id: url,
                entry_root: entry,
                day,
                kind,
                visitor: None,
                hour: 12,
                at: 1_772_000_000,
                ip: Some("203.0.113.*"),
                user_agent: "ua",
            })
            .unwrap();
    }

    #[test]
    fn every_visit_adds_one_and_people_and_crawlers_count_apart() {
        let (mut storage, ids) = storage_with_urls(1);
        let r = ranges();
        for _ in 0..3 {
            visit(
                &mut storage,
                ids[0],
                "entry.com",
                &r.today,
                VisitKind::Human,
            );
        }
        for _ in 0..2 {
            visit(&mut storage, ids[0], "entry.com", &r.today, VisitKind::Bot);
        }
        let stats = storage.visit_stats(&r).unwrap();
        let today = stats.by_url[&ids[0]].today;
        assert_eq!((today.human, today.bot, today.total()), (3, 2, 5));
        assert_eq!(stats.total.today.total(), 5);
    }

    #[test]
    fn the_four_periods_have_exact_edges() {
        let (mut storage, ids) = storage_with_urls(1);
        let r = ranges(); // today is 2026-03-10
                          // one human visit on each of these days
        for day in [
            "2026-03-10", // today
            "2026-03-09", // yesterday
            "2026-03-04", // 7 days back, counting today: the first day of last 7 days
            "2026-03-03", // one day too old for the 7 days
            "2026-02-09", // the first day of last 30 days
            "2026-02-08", // one day too old for the 30 days
            "2026-03-11", // a day from the future is in no period
        ] {
            visit(&mut storage, ids[0], "entry.com", day, VisitKind::Human);
        }
        let s = storage.visit_stats(&r).unwrap().by_url[&ids[0]];
        assert_eq!(s.today.human, 1);
        assert_eq!(s.yesterday.human, 1);
        // 10th, 9th, 4th
        assert_eq!(s.last_7_days.human, 3);
        // 10th, 9th, 4th, 3rd, 9 Feb
        assert_eq!(s.last_30_days.human, 5);
    }

    #[test]
    fn two_entries_are_counted_separately_and_added_in_the_total() {
        let (mut storage, ids) = storage_with_urls(2);
        let r = ranges();
        for _ in 0..4 {
            visit(
                &mut storage,
                ids[0],
                "entry.com",
                &r.today,
                VisitKind::Human,
            );
        }
        for _ in 0..3 {
            visit(
                &mut storage,
                ids[1],
                "other.com",
                &r.today,
                VisitKind::Human,
            );
        }
        visit(
            &mut storage,
            ids[1],
            "other.com",
            &r.yesterday,
            VisitKind::Bot,
        );
        let stats = storage.visit_stats(&r).unwrap();
        assert_eq!(stats.by_entry["entry.com"].today.total(), 4);
        assert_eq!(stats.by_entry["other.com"].today.total(), 3);
        assert_eq!(stats.by_entry["other.com"].yesterday.bot, 1);
        assert_eq!(stats.total.today.total(), 7);
        assert_eq!(stats.total.last_30_days.total(), 8);
    }

    #[test]
    fn a_visitor_who_comes_three_times_in_a_day_is_one_visitor() {
        let (mut storage, ids) = storage_with_urls(1);
        let r = ranges();
        for _ in 0..3 {
            storage
                .record_visit(&VisitRecord {
                    url_id: ids[0],
                    entry_root: "entry.com",
                    day: &r.today,
                    kind: VisitKind::Human,
                    visitor: Some("aaaaaaaaaaaaaaaa"),
                    hour: 12,
                    at: 1_772_000_000,
                    ip: Some("203.0.113.*"),
                    user_agent: "ua",
                })
                .unwrap();
        }
        storage
            .record_visit(&VisitRecord {
                url_id: ids[0],
                entry_root: "entry.com",
                day: &r.today,
                kind: VisitKind::Human,
                visitor: Some("bbbbbbbbbbbbbbbb"),
                hour: 12,
                at: 1_772_000_000,
                ip: Some("203.0.113.*"),
                user_agent: "ua",
            })
            .unwrap();
        let s = storage.visit_stats(&r).unwrap();
        assert_eq!(s.by_url[&ids[0]].today.human, 4);
        assert_eq!(s.by_url[&ids[0]].today.visitors, 2);
        assert_eq!(s.by_entry["entry.com"].today.visitors, 2);
        assert_eq!(s.total.today.visitors, 2);
    }

    #[test]
    fn crawlers_leave_no_visitor_row() {
        let (mut storage, ids) = storage_with_urls(1);
        let r = ranges();
        storage
            .record_visit(&VisitRecord {
                url_id: ids[0],
                entry_root: "entry.com",
                day: &r.today,
                kind: VisitKind::Bot,
                visitor: Some("cccccccccccccccc"),
                hour: 12,
                at: 1_772_000_000,
                ip: Some("203.0.113.*"),
                user_agent: "ua",
            })
            .unwrap();
        assert_eq!(storage.visitor_rows_for_test(), 0);
        assert_eq!(storage.visit_stats(&r).unwrap().total.today.visitors, 0);
    }

    #[test]
    fn visitors_of_several_days_are_added_up_because_the_hash_changes_daily() {
        let (mut storage, ids) = storage_with_urls(1);
        let r = ranges();
        // the same person, whose hash differs from day to day
        for (day, visitor) in [
            (&r.today, "1111111111111111"),
            (&r.yesterday, "2222222222222222"),
            (&r.last_30_days_from, "3333333333333333"),
        ] {
            storage
                .record_visit(&VisitRecord {
                    url_id: ids[0],
                    entry_root: "entry.com",
                    day,
                    kind: VisitKind::Human,
                    visitor: Some(visitor),
                    hour: 12,
                    at: 1_772_000_000,
                    ip: Some("203.0.113.*"),
                    user_agent: "ua",
                })
                .unwrap();
        }
        let s = storage.visit_stats(&r).unwrap().total;
        assert_eq!(s.today.visitors, 1);
        assert_eq!(s.last_7_days.visitors, 2);
        assert_eq!(s.last_30_days.visitors, 3);
    }

    #[test]
    fn deleting_a_short_link_deletes_its_statistics() {
        let (mut storage, ids) = storage_with_urls(2);
        let r = ranges();
        for id in &ids {
            storage
                .record_visit(&VisitRecord {
                    url_id: *id,
                    entry_root: "entry.com",
                    day: &r.today,
                    kind: VisitKind::Human,
                    visitor: Some("dddddddddddddddd"),
                    hour: 12,
                    at: 1_772_000_000,
                    ip: Some("203.0.113.*"),
                    user_agent: "ua",
                })
                .unwrap();
        }
        storage.delete_url(ids[0]).unwrap();
        let stats = storage.visit_stats(&r).unwrap();
        assert!(!stats.by_url.contains_key(&ids[0]));
        assert_eq!(stats.by_url[&ids[1]].today.human, 1);
        assert_eq!(stats.total.today.human, 1);
        assert_eq!(storage.visitor_rows_for_test(), 1);
    }

    #[test]
    fn the_salt_is_stable_within_a_day_and_new_on_the_next() {
        let (mut storage, _) = storage_with_urls(0);
        let r = ranges();
        let first = storage.visitor_salt(&r).unwrap();
        assert_eq!(first.len(), 32);
        assert_eq!(storage.visitor_salt(&r).unwrap(), first);
        let next_day = DayRanges::at(
            Date::from_calendar_date(2026, Month::March, 11)
                .unwrap()
                .with_hms(4, 0, 0)
                .unwrap()
                .assume_utc()
                .unix_timestamp(),
            8,
        );
        assert_ne!(storage.visitor_salt(&next_day).unwrap(), first);
    }

    #[test]
    fn making_the_days_salt_removes_visitor_rows_older_than_31_days() {
        let (mut storage, ids) = storage_with_urls(1);
        let r = ranges(); // 2026-03-10; the keep window starts 2026-02-07
        assert_eq!(r.keep_from, "2026-02-07");
        storage.insert_visitor_row_for_test("2026-02-06", ids[0], "entry.com", "old");
        storage.insert_visitor_row_for_test("2026-02-07", ids[0], "entry.com", "edge");
        storage.insert_visitor_row_for_test("2026-03-09", ids[0], "entry.com", "recent");
        storage.visitor_salt(&r).unwrap();
        assert_eq!(storage.visitor_rows_for_test(), 2);
    }

    #[test]
    fn a_table_from_before_the_kind_column_is_migrated_and_keeps_its_counts() {
        let (storage, ids) = storage_with_urls(1);
        // the shape of the first development version: no kind, the entry called entry_domain
        storage
            .conn
            .execute_batch(&format!(
                "DROP TABLE visit_daily;
                 CREATE TABLE visit_daily (
                    url_id INTEGER NOT NULL,
                    entry_domain TEXT NOT NULL,
                    day TEXT NOT NULL,
                    count INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (url_id, entry_domain, day),
                    FOREIGN KEY (url_id) REFERENCES urls(id) ON DELETE CASCADE
                 );
                 INSERT INTO visit_daily VALUES ({}, 'entry.com', '2026-03-10', 7);",
                ids[0]
            ))
            .unwrap();
        init_tables(&storage.conn).unwrap();
        // running it again changes nothing and does not fail
        init_tables(&storage.conn).unwrap();
        let (entry, kind, count): (String, String, i64) = storage
            .conn
            .query_row(
                "SELECT entry_root, kind, count FROM visit_daily",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (entry.as_str(), kind.as_str(), count),
            ("entry.com", "human", 7)
        );
    }
}
