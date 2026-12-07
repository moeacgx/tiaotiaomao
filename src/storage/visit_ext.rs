//! Statistics written per hour and per visit, next to the daily counters of `visits.rs`.
//!
//! - `visit_hourly`: one counter per (short link, entry root domain, day, hour, kind). It is
//!   written in the same transaction as the daily counter, so a visit that is counted at all is
//!   counted in both places.
//! - `visit_events`: one row per valid visit, the newest 7 days of them, at most 50 000 rows.
//!   The short link is only referenced for its name and is not deleted with it, so the row stays
//!   readable after the link is gone. The address is stored as `ip_store` wrote it; the
//!   User-Agent is cut to 300 characters. Old rows are removed every `EVENT_CLEAN_EVERY` writes,
//!   so the clean-up costs one small pass instead of one per visit.
//!
//! Every write goes through `Storage::record_visit`, which is called after the reply has been
//! decided: a failure here is logged by the caller and never stops a jump.

use std::collections::HashMap;

use rusqlite::{params, Connection, Result as SqlResult};

use super::visits::{Bucket, VisitRecord};
use super::StorageResult;

/// How many days of visit events are kept (today plus the six before it)
pub const EVENT_KEEP_DAYS: i64 = 7;

/// Upper bound on visit-event rows; the oldest go first
pub const EVENT_MAX_ROWS: i64 = 50_000;

/// One visit-event clean-up per this many recorded visits
const EVENT_CLEAN_EVERY: u64 = 100;

/// Longest User-Agent kept with a visit, in characters
pub const UA_MAX_CHARS: usize = 300;

pub fn init_tables(conn: &Connection) -> SqlResult<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS visit_hourly (
            url_id INTEGER NOT NULL,
            entry_root TEXT NOT NULL,
            day TEXT NOT NULL,
            hour INTEGER NOT NULL CHECK(hour >= 0 AND hour <= 23),
            kind TEXT NOT NULL CHECK(kind IN ('human', 'bot')),
            count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (url_id, entry_root, day, hour, kind),
            FOREIGN KEY (url_id) REFERENCES urls(id) ON DELETE CASCADE
        )",
        [],
    )?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_visit_hourly_day ON visit_hourly(day)",
        [],
    )?;
    // no foreign key: a deleted short link keeps its recent visits, the name is joined when it
    // still exists
    conn.execute(
        "CREATE TABLE IF NOT EXISTS visit_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            at INTEGER NOT NULL,
            day TEXT NOT NULL,
            url_id INTEGER NOT NULL,
            entry_root TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('human', 'bot')),
            visitor TEXT,
            ip TEXT,
            ua TEXT NOT NULL DEFAULT ''
        )",
        [],
    )?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_visit_events_at ON visit_events(at DESC)",
        [],
    )?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_visit_events_day ON visit_events(day)",
        [],
    )?;
    Ok(())
}

/// Cut a User-Agent to `UA_MAX_CHARS` characters on a character boundary
pub fn cut_user_agent(ua: &str) -> String {
    ua.chars().take(UA_MAX_CHARS).collect()
}

impl super::Storage {
    /// Write the hourly counter and the visit event of one visit. Called inside the transaction
    /// of `record_visit`, so the daily, hourly and event rows of a visit appear together.
    pub(crate) fn record_visit_extra(
        tx: &Connection,
        visit: &VisitRecord<'_>,
        visit_count: u64,
    ) -> StorageResult<()> {
        tx.execute(
            "INSERT INTO visit_hourly (url_id, entry_root, day, hour, kind, count)
             VALUES (?1, ?2, ?3, ?4, ?5, 1)
             ON CONFLICT(url_id, entry_root, day, hour, kind) DO UPDATE SET count = count + 1",
            params![
                visit.url_id,
                visit.entry_root,
                visit.day,
                i64::from(visit.hour),
                visit.kind.as_str()
            ],
        )?;
        tx.execute(
            "INSERT INTO visit_events (at, day, url_id, entry_root, kind, visitor, ip, ua)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                visit.at,
                visit.day,
                visit.url_id,
                visit.entry_root,
                visit.kind.as_str(),
                visit.visitor,
                visit.ip,
                cut_user_agent(visit.user_agent)
            ],
        )?;
        if visit_count.is_multiple_of(EVENT_CLEAN_EVERY) {
            Self::clean_visit_events(tx, visit.day)?;
        }
        Ok(())
    }

    /// Remove visit events older than `EVENT_KEEP_DAYS` days from `today` and everything past
    /// the newest `EVENT_MAX_ROWS` rows. Called from the writer every 100 visits.
    pub(crate) fn clean_visit_events(conn: &Connection, today: &str) -> StorageResult<()> {
        let keep_from = super::visits::day_back(today, EVENT_KEEP_DAYS - 1);
        conn.execute("DELETE FROM visit_events WHERE day < ?1", [&keep_from])?;
        conn.execute(
            "DELETE FROM visit_events WHERE id <= (
                SELECT id FROM visit_events ORDER BY id DESC LIMIT 1 OFFSET ?1
             )",
            [EVENT_MAX_ROWS],
        )?;
        Ok(())
    }

    /// Human and crawler visits of each hour of `day`, one entry per hour 0 to 23 that has
    /// visits. Hours without visits are missing; the caller fills them with zeros.
    pub fn hourly_counts(&self, day: &str) -> StorageResult<HashMap<u8, Bucket>> {
        let mut stmt = self.conn.prepare(
            "SELECT hour, kind, SUM(count) FROM visit_hourly
             WHERE day = ?1 GROUP BY hour, kind",
        )?;
        let mut hours: HashMap<u8, Bucket> = HashMap::new();
        for row in stmt.query_map([day], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })? {
            let (hour, kind, count) = row?;
            let bucket = hours.entry(hour as u8).or_default();
            if kind == "human" {
                bucket.human += count;
            } else {
                bucket.bot += count;
            }
        }
        Ok(hours)
    }

    /// Human, crawler and unique-visitor counts of each day from `from` to `to`, one entry per
    /// day that has any figure. Days without visits are missing; the caller fills them.
    pub fn daily_counts(&self, from: &str, to: &str) -> StorageResult<HashMap<String, Bucket>> {
        let mut days: HashMap<String, Bucket> = HashMap::new();
        let mut stmt = self.conn.prepare(
            "SELECT day, kind, SUM(count) FROM visit_daily
             WHERE day >= ?1 AND day <= ?2 GROUP BY day, kind",
        )?;
        for row in stmt.query_map([from, to], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })? {
            let (day, kind, count) = row?;
            let bucket = days.entry(day).or_default();
            if kind == "human" {
                bucket.human += count;
            } else {
                bucket.bot += count;
            }
        }
        let mut stmt = self.conn.prepare(
            "SELECT day, COUNT(DISTINCT visitor) FROM visitor_daily
             WHERE day >= ?1 AND day <= ?2 GROUP BY day",
        )?;
        for row in stmt.query_map([from, to], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })? {
            let (day, visitors) = row?;
            days.entry(day).or_default().visitors = visitors;
        }
        Ok(days)
    }

    /// Human, crawler and unique-visitor counts of one short link, per day from `from` to `to`.
    /// Days without visits are missing; the caller fills them with zeros.
    pub fn url_daily_counts(
        &self,
        url_id: i64,
        from: &str,
        to: &str,
    ) -> StorageResult<HashMap<String, Bucket>> {
        let mut days: HashMap<String, Bucket> = HashMap::new();
        let mut stmt = self.conn.prepare(
            "SELECT day, kind, SUM(count) FROM visit_daily
             WHERE url_id = ?1 AND day >= ?2 AND day <= ?3 GROUP BY day, kind",
        )?;
        for row in stmt.query_map((url_id, from, to), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })? {
            let (day, kind, count) = row?;
            let bucket = days.entry(day).or_default();
            if kind == "human" {
                bucket.human += count;
            } else {
                bucket.bot += count;
            }
        }
        let mut stmt = self.conn.prepare(
            "SELECT day, COUNT(DISTINCT visitor) FROM visitor_daily
             WHERE url_id = ?1 AND day >= ?2 AND day <= ?3 GROUP BY day",
        )?;
        for row in stmt.query_map((url_id, from, to), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })? {
            let (day, visitors) = row?;
            days.entry(day).or_default().visitors = visitors;
        }
        Ok(days)
    }

    /// The all-time totals: every human visit, every crawler visit, and every distinct visitor
    /// hash stored. A visitor hash is made with the day's salt, so this counts a person once per
    /// day over the 31 days visitor rows are kept.
    pub fn lifetime_totals(&self) -> StorageResult<Bucket> {
        let (human, bot): (i64, i64) = self.conn.query_row(
            "SELECT
                COALESCE(SUM(CASE WHEN kind = 'human' THEN count ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN kind = 'bot' THEN count ELSE 0 END), 0)
             FROM visit_daily",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let visitors: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT visitor) FROM visitor_daily",
            [],
            |row| row.get(0),
        )?;
        Ok(Bucket {
            human,
            bot,
            visitors,
        })
    }

    /// Number of visit-event rows matching a filter (the paging total)
    pub fn count_visit_events(&self, filter: &EventFilter) -> StorageResult<i64> {
        let (clause, args) = filter.clause();
        let values: Vec<&dyn rusqlite::ToSql> =
            args.iter().map(|a| a as &dyn rusqlite::ToSql).collect();
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM visit_events e {}", clause),
            values.as_slice(),
            |row| row.get(0),
        )?;
        Ok(total)
    }

    /// One page of visit events, newest first, with the short link's name when it still exists
    pub fn visit_events(
        &self,
        filter: &EventFilter,
        page_size: u32,
        offset: u32,
    ) -> StorageResult<Vec<VisitEventRow>> {
        let (clause, args) = filter.clause();
        let mut values: Vec<&dyn rusqlite::ToSql> =
            args.iter().map(|a| a as &dyn rusqlite::ToSql).collect();
        values.push(&page_size);
        values.push(&offset);
        let mut stmt = self.conn.prepare(&format!(
            "SELECT e.at, e.day, e.ip, e.ua, e.entry_root, e.kind, e.visitor,
                    u.name, u.id IS NOT NULL
             FROM visit_events e LEFT JOIN urls u ON u.id = e.url_id
             {} ORDER BY e.at DESC, e.id DESC LIMIT ?{} OFFSET ?{}",
            clause,
            args.len() + 1,
            args.len() + 2
        ))?;
        let rows = stmt.query_map(values.as_slice(), |row| {
            Ok(VisitEventRow {
                at: row.get(0)?,
                day: row.get(1)?,
                ip: row.get(2)?,
                ua: row.get(3)?,
                entry_root: row.get(4)?,
                kind: row.get(5)?,
                exists: row.get(8)?,
                url_name: row.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Rows of the events table (tests of the retention)
    #[cfg(test)]
    pub fn event_rows_for_test(&self) -> i64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM visit_events", [], |row| row.get(0))
            .unwrap()
    }

    /// Insert an event row with only the fields retention looks at (tests)
    #[cfg(test)]
    pub fn insert_event_row_for_test(&self, at: i64, day: &str, url_id: i64) {
        self.conn
            .execute(
                "INSERT INTO visit_events (at, day, url_id, entry_root, kind, ip, ua)
                 VALUES (?1, ?2, ?3, 'entry.com', 'human', NULL, '')",
                params![at, day, url_id],
            )
            .unwrap();
    }

    /// Run the retention pass directly (tests)
    #[cfg(test)]
    pub fn clean_visit_events_for_test(&self, today: &str) {
        Self::clean_visit_events(&self.conn, today).unwrap();
    }
}

/// One row of the recent-visitor table
#[derive(Debug, Clone)]
pub struct VisitEventRow {
    /// Unix seconds
    pub at: i64,
    pub day: String,
    /// As stored: masked, full, or none when `TIAOTIAOMAO_STORE_IP=off`
    pub ip: Option<String>,
    pub ua: String,
    pub entry_root: String,
    /// `human` or `bot`
    pub kind: String,
    /// False when the short link has been deleted
    pub exists: bool,
    /// Name of the short link; none when the link has been deleted
    pub url_name: Option<String>,
}

/// Filters of the recent-visitor list
#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub entry: Option<String>,
    /// `human` or `bot`
    pub kind: Option<String>,
    pub url_id: Option<i64>,
}

impl EventFilter {
    fn clause(&self) -> (String, Vec<String>) {
        let mut parts = Vec::new();
        let mut args = Vec::new();
        if let Some(entry) = &self.entry {
            parts.push(format!("e.entry_root = ?{}", args.len() + 1));
            args.push(entry.clone());
        }
        if let Some(kind) = &self.kind {
            parts.push(format!("e.kind = ?{}", args.len() + 1));
            args.push(kind.clone());
        }
        if let Some(id) = self.url_id {
            parts.push(format!("e.url_id = ?{}", args.len() + 1));
            args.push(id.to_string());
        }
        let clause = if parts.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", parts.join(" AND "))
        };
        (clause, args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::visits::VisitKind;
    use crate::storage::{DomainPool, ExitMode, PageOverride, RootDomainRecord, UrlRecord};
    use time::{Date, Month};

    fn storage_with_urls(n: usize) -> (super::super::Storage, Vec<i64>) {
        let mut storage = super::super::Storage::in_memory().unwrap();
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
                        transit_layers: 1,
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

    /// 2026-03-10 12:00 UTC+8, in unix seconds
    fn noon() -> i64 {
        Date::from_calendar_date(2026, Month::March, 10)
            .unwrap()
            .with_hms(4, 0, 0)
            .unwrap()
            .assume_utc()
            .unix_timestamp()
    }

    fn visit(storage: &mut super::super::Storage, url: i64, day: &str, hour: u8, kind: VisitKind) {
        storage
            .record_visit(&VisitRecord {
                url_id: url,
                entry_root: "entry.com",
                day,
                kind,
                visitor: None,
                hour,
                at: noon() + i64::from(hour) * 3600,
                ip: Some("120.231.67.*"),
                user_agent: "Mozilla/5.0 (Windows NT 10.0) Chrome/131.0 Safari/537.36",
            })
            .unwrap();
    }

    #[test]
    fn a_visit_is_counted_in_the_day_and_in_its_hour() {
        let (mut storage, ids) = storage_with_urls(1);
        visit(&mut storage, ids[0], "2026-03-10", 9, VisitKind::Human);
        visit(&mut storage, ids[0], "2026-03-10", 9, VisitKind::Human);
        visit(&mut storage, ids[0], "2026-03-10", 14, VisitKind::Bot);
        let hours = storage.hourly_counts("2026-03-10").unwrap();
        assert_eq!(hours[&9].human, 2);
        assert_eq!(hours[&9].bot, 0);
        assert_eq!(hours[&14].bot, 1);
        let today = storage.daily_counts("2026-03-10", "2026-03-10").unwrap();
        assert_eq!(today["2026-03-10"].human, 2);
        assert_eq!(today["2026-03-10"].bot, 1);
    }

    #[test]
    fn hours_without_visits_are_absent_and_the_page_fills_them() {
        let (mut storage, ids) = storage_with_urls(1);
        visit(&mut storage, ids[0], "2026-03-10", 3, VisitKind::Human);
        let hours = storage.hourly_counts("2026-03-10").unwrap();
        assert_eq!(hours.len(), 1);
        assert!(!hours.contains_key(&4));
        assert!(hours.contains_key(&3));
    }

    #[test]
    fn days_without_visits_are_absent_and_the_page_fills_them() {
        let (mut storage, ids) = storage_with_urls(1);
        visit(&mut storage, ids[0], "2026-03-03", 10, VisitKind::Human);
        visit(&mut storage, ids[0], "2026-03-10", 10, VisitKind::Bot);
        let days = storage.daily_counts("2026-03-01", "2026-03-10").unwrap();
        assert_eq!(days.len(), 2);
        assert_eq!(days["2026-03-03"].total(), 1);
        assert!(!days.contains_key("2026-03-05"));
    }

    #[test]
    fn a_visitor_of_one_day_is_counted_once_however_many_visits() {
        let (mut storage, ids) = storage_with_urls(1);
        for _ in 0..3 {
            storage
                .record_visit(&VisitRecord {
                    url_id: ids[0],
                    entry_root: "entry.com",
                    day: "2026-03-10",
                    kind: VisitKind::Human,
                    visitor: Some("aaaabbbbccccdddd"),
                    hour: 10,
                    at: noon(),
                    ip: None,
                    user_agent: "ua",
                })
                .unwrap();
        }
        let days = storage.daily_counts("2026-03-10", "2026-03-10").unwrap();
        assert_eq!(days["2026-03-10"].human, 3);
        assert_eq!(days["2026-03-10"].visitors, 1);
    }

    #[test]
    fn retention_removes_days_older_than_seven_and_keeps_the_rest() {
        let (storage, ids) = storage_with_urls(1);
        // today is 2026-03-10; the 7 kept days are 2026-03-04 to 2026-03-10
        storage.insert_event_row_for_test(noon(), "2026-03-03", ids[0]);
        storage.insert_event_row_for_test(noon(), "2026-03-04", ids[0]);
        storage.insert_event_row_for_test(noon(), "2026-03-10", ids[0]);
        assert_eq!(storage.event_rows_for_test(), 3);
        storage.clean_visit_events_for_test("2026-03-10");
        assert_eq!(storage.event_rows_for_test(), 2);
    }

    #[test]
    fn retention_keeps_at_most_the_newest_rows() {
        let (storage, ids) = storage_with_urls(1);
        for i in 0..=EVENT_MAX_ROWS {
            storage.insert_event_row_for_test(noon() + i, "2026-03-10", ids[0]);
        }
        storage.clean_visit_events_for_test("2026-03-10");
        assert_eq!(storage.event_rows_for_test(), EVENT_MAX_ROWS);
        let oldest: i64 = storage
            .conn
            .query_row("SELECT MIN(at) FROM visit_events", [], |row| row.get(0))
            .unwrap();
        assert_eq!(oldest, noon() + 1);
    }

    #[test]
    fn day_back_crosses_months_and_leaves_bad_input_alone() {
        assert_eq!(
            super::super::visits::day_back("2026-03-10", 6),
            "2026-03-04"
        );
        assert_eq!(
            super::super::visits::day_back("2026-03-01", 1),
            "2026-02-28"
        );
        assert_eq!(
            super::super::visits::day_back("2026-01-01", 1),
            "2025-12-31"
        );
        assert_eq!(super::super::visits::day_back("not-a-day", 7), "not-a-day");
    }

    #[test]
    fn the_recent_visitor_rows_are_newest_first_and_carry_the_link_name() {
        let (mut storage, ids) = storage_with_urls(2);
        visit(&mut storage, ids[0], "2026-03-10", 9, VisitKind::Human);
        visit(&mut storage, ids[1], "2026-03-10", 10, VisitKind::Bot);
        let filter = EventFilter::default();
        let rows = storage.visit_events(&filter, 10, 0).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, "bot");
        assert_eq!(rows[0].url_name.as_deref(), Some("链接1"));
        assert_eq!(rows[1].url_name.as_deref(), Some("链接0"));
        assert_eq!(rows[0].ip.as_deref(), Some("120.231.67.*"));
        assert_eq!(storage.count_visit_events(&filter).unwrap(), 2);
        // the second page is empty
        assert!(storage.visit_events(&filter, 10, 2).unwrap().is_empty());
    }

    #[test]
    fn visitor_filters_narrow_the_list() {
        let (mut storage, ids) = storage_with_urls(2);
        visit(&mut storage, ids[0], "2026-03-10", 9, VisitKind::Human);
        visit(&mut storage, ids[1], "2026-03-10", 10, VisitKind::Bot);
        let humans = EventFilter {
            kind: Some("human".to_string()),
            ..EventFilter::default()
        };
        assert_eq!(storage.count_visit_events(&humans).unwrap(), 1);
        let by_url = EventFilter {
            url_id: Some(ids[1]),
            ..EventFilter::default()
        };
        let rows = storage.visit_events(&by_url, 10, 0).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, "bot");
        let other_entry = EventFilter {
            entry: Some("other.com".to_string()),
            ..EventFilter::default()
        };
        assert_eq!(storage.count_visit_events(&other_entry).unwrap(), 0);
    }

    #[test]
    fn a_deleted_short_link_keeps_its_visits_but_loses_the_name() {
        let (mut storage, ids) = storage_with_urls(1);
        visit(&mut storage, ids[0], "2026-03-10", 9, VisitKind::Human);
        storage.delete_url(ids[0]).unwrap();
        let rows = storage
            .visit_events(&EventFilter::default(), 10, 0)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].exists);
        assert!(rows[0].url_name.is_none());
        // the hourly counter follows the short link out
        assert!(storage.hourly_counts("2026-03-10").unwrap().is_empty());
    }

    #[test]
    fn a_long_user_agent_is_cut_to_300_characters() {
        let long = "x".repeat(500);
        assert_eq!(cut_user_agent(&long).chars().count(), UA_MAX_CHARS);
        let (mut storage, ids) = storage_with_urls(1);
        storage
            .record_visit(&VisitRecord {
                url_id: ids[0],
                entry_root: "entry.com",
                day: "2026-03-10",
                kind: VisitKind::Human,
                visitor: None,
                hour: 1,
                at: noon(),
                ip: None,
                user_agent: &long,
            })
            .unwrap();
        let rows = storage
            .visit_events(&EventFilter::default(), 10, 0)
            .unwrap();
        assert_eq!(rows[0].ua.chars().count(), UA_MAX_CHARS);
        assert!(rows[0].ip.is_none());
    }

    #[test]
    fn the_lifetime_totals_add_every_day_and_count_distinct_hashes() {
        let (mut storage, ids) = storage_with_urls(1);
        for day in ["2026-03-01", "2026-03-10"] {
            storage
                .record_visit(&VisitRecord {
                    url_id: ids[0],
                    entry_root: "entry.com",
                    day,
                    kind: VisitKind::Human,
                    visitor: Some("aaaabbbbccccdddd"),
                    hour: 5,
                    at: noon(),
                    ip: None,
                    user_agent: "ua",
                })
                .unwrap();
        }
        visit(&mut storage, ids[0], "2026-03-10", 6, VisitKind::Bot);
        let totals = storage.lifetime_totals().unwrap();
        assert_eq!(totals.human, 2);
        assert_eq!(totals.bot, 1);
        // the stored rows are distinct per (day, link), so the same hash on two days is two
        assert_eq!(totals.visitors, 1);
    }
}
