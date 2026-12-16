use rusqlite::{Connection, Result as SqlResult};

pub fn initialize_schema(conn: &Connection) -> SqlResult<()> {
    // Enable foreign keys
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;

    // Root domains table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS root_domains (
            root_domain TEXT PRIMARY KEY,
            pool TEXT NOT NULL CHECK(pool IN ('entry', 'transit', 'exit')),
            prefix TEXT,
            note TEXT,
            color TEXT CHECK(color IS NULL OR color IN ('normal', 'yellow', 'red')),
            reason TEXT,
            pooled INTEGER NOT NULL DEFAULT 0 CHECK(pooled IN (0, 1))
        )",
        [],
    )?;

    // 已有记录继续沿用原接入流程，后台新建记录显式写入手动接入。
    let columns = conn
        .prepare("PRAGMA table_info(root_domains)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<SqlResult<Vec<_>>>()?;
    if !columns.iter().any(|name| name == "access_mode") {
        conn.execute_batch(
            "BEGIN;
             ALTER TABLE root_domains ADD COLUMN access_mode TEXT NOT NULL DEFAULT 'legacy'
                CHECK(access_mode IN ('legacy', 'manual', 'cloudflare'));
             ALTER TABLE root_domains ADD COLUMN access_attempt TEXT;
             COMMIT;",
        )?;
    }

    // Index for pool queries
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_root_domains_pool ON root_domains(pool)",
        [],
    )?;

    // URLs table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS urls (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            link TEXT NOT NULL,
            note TEXT,
            entry_domain TEXT NOT NULL,
            transit_layers INTEGER NOT NULL DEFAULT 2 CHECK(transit_layers >= 0),
            exit_mode TEXT NOT NULL DEFAULT 'direct' CHECK(exit_mode IN ('direct', 'nested')),
            transit_page_override TEXT NOT NULL DEFAULT 'follow' CHECK(transit_page_override IN ('follow', 'on', 'off')),
            exit_page_override TEXT NOT NULL DEFAULT 'follow' CHECK(exit_page_override IN ('follow', 'on', 'off')),
            target_mode TEXT NOT NULL DEFAULT 'single' CHECK(target_mode IN ('single', 'auto', 'board')),
            open_mode TEXT NOT NULL DEFAULT 'direct' CHECK(open_mode IN ('direct', 'prefix')),
            prefix_length INTEGER NOT NULL DEFAULT 5
        )",
        [],
    )?;

    // Targets of a short link: one row per target address. `urls.link` mirrors the first row.
    conn.execute(
        "CREATE TABLE IF NOT EXISTS url_targets (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            url_id INTEGER NOT NULL,
            link TEXT NOT NULL,
            weight INTEGER NOT NULL DEFAULT 100,
            enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0, 1)),
            vpn_required INTEGER NOT NULL DEFAULT 0 CHECK(vpn_required IN (0, 1)),
            sort_order INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            FOREIGN KEY (url_id) REFERENCES urls(id) ON DELETE CASCADE
        )",
        [],
    )?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_url_targets_url ON url_targets(url_id, sort_order)",
        [],
    )?;

    // 一个编号只对应一个完整地址。旧的 target_status 没有地址，升级后重新检测。
    conn.execute(
        "CREATE TABLE IF NOT EXISTS target_candidates (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            target_id INTEGER NOT NULL,
            link TEXT NOT NULL,
            sort_order INTEGER NOT NULL,
            status TEXT,
            http_status INTEGER,
            latency_ms INTEGER,
            checked_at INTEGER,
            error TEXT,
            UNIQUE(target_id, link),
            FOREIGN KEY (target_id) REFERENCES url_targets(id) ON DELETE CASCADE
        )",
        [],
    )?;

    // Short code mapping table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS short_codes (
            entry_host TEXT NOT NULL,
            short_code TEXT NOT NULL,
            url_id INTEGER NOT NULL,
            PRIMARY KEY (entry_host, short_code),
            FOREIGN KEY (url_id) REFERENCES urls(id) ON DELETE CASCADE
        )",
        [],
    )?;

    // Categories table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS categories (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE,
            note TEXT
        )",
        [],
    )?;

    // Many-to-many relationship between URLs and categories
    conn.execute(
        "CREATE TABLE IF NOT EXISTS url_categories (
            url_id INTEGER NOT NULL,
            category_id INTEGER NOT NULL,
            PRIMARY KEY (url_id, category_id),
            FOREIGN KEY (url_id) REFERENCES urls(id) ON DELETE CASCADE,
            FOREIGN KEY (category_id) REFERENCES categories(id) ON DELETE CASCADE
        )",
        [],
    )?;

    // Global switches table (single row)
    conn.execute(
        "CREATE TABLE IF NOT EXISTS switches (
            id INTEGER PRIMARY KEY CHECK(id = 1),
            dispatch INTEGER NOT NULL DEFAULT 0 CHECK(dispatch IN (0, 1)),
            transit_page INTEGER NOT NULL DEFAULT 1 CHECK(transit_page IN (0, 1)),
            exit_page INTEGER NOT NULL DEFAULT 1 CHECK(exit_page IN (0, 1)),
            vpn_purchase_url TEXT NOT NULL DEFAULT ''
        )",
        [],
    )?;
    let has_purchase_url = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('switches') WHERE name = 'vpn_purchase_url')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_purchase_url {
        conn.execute(
            "ALTER TABLE switches ADD COLUMN vpn_purchase_url TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }

    // Insert default switches if not exists
    conn.execute(
        "INSERT OR IGNORE INTO switches (id, dispatch, transit_page, exit_page) VALUES (1, 0, 1, 1)",
        [],
    )?;

    // Cloudflare metadata table - stores zone/record IDs and cert status for each root domain
    conn.execute(
        "CREATE TABLE IF NOT EXISTS cloudflare_metadata (
            root_domain TEXT PRIMARY KEY,
            zone_id TEXT NOT NULL,
            at_record_id TEXT,
            wildcard_record_id TEXT,
            cert_configured INTEGER NOT NULL DEFAULT 0 CHECK(cert_configured IN (0, 1)),
            ns_switched INTEGER NOT NULL DEFAULT 0 CHECK(ns_switched IN (0, 1)),
            cert_path TEXT,
            cert_key_path TEXT,
            status TEXT NOT NULL DEFAULT 'unknown',
            failed_step TEXT,
            last_error TEXT,
            ns_records TEXT,
            ssl_mode TEXT,
            FOREIGN KEY (root_domain) REFERENCES root_domains(root_domain) ON DELETE CASCADE
        )",
        [],
    )?;

    super::visits::init_tables(conn)?;
    migrate_cloudflare_metadata(conn)?;
    migrate_url_targets(conn)?;
    super::admin_ext::init_tables(conn)?;
    super::api_keys::init_tables(conn)?;
    init_plugin_tables(conn)?;
    init_admin_sessions(conn)?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS admin_account (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            username TEXT NOT NULL,
            password_hash TEXT NOT NULL,
            version INTEGER NOT NULL CHECK (version > 0)
        )",
        [],
    )?;

    Ok(())
}

/// Initialize plugin settings tables: settings and state.
pub fn init_plugin_tables(conn: &Connection) -> SqlResult<()> {
    // Plugin settings: (plugin name, setting key, value, updated_at)
    conn.execute(
        "CREATE TABLE IF NOT EXISTS plugin_settings (
            plugin TEXT NOT NULL,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            updated_at INTEGER NOT NULL,
            PRIMARY KEY (plugin, key)
        )",
        [],
    )?;

    // Plugin state: (plugin name, enabled flag)
    conn.execute(
        "CREATE TABLE IF NOT EXISTS plugin_state (
            plugin TEXT PRIMARY KEY,
            enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0, 1))
        )",
        [],
    )?;

    // Insert default states for monitor and cloudflare if not exist
    conn.execute(
        "INSERT OR IGNORE INTO plugin_state (plugin, enabled) VALUES ('monitor', 1)",
        [],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO plugin_state (plugin, enabled) VALUES ('cloudflare', 1)",
        [],
    )?;

    migrate_plugin_setting_keys(conn)?;

    Ok(())
}

/// Admin login sessions live in this program's own database, so a restart (including the one
/// the built-in updater does) no longer signs everybody out. `data` is the serialized session
/// record, `expires_at` is a Unix timestamp in seconds. Expired rows are removed on startup and
/// whenever one is loaded.
pub fn init_admin_sessions(conn: &Connection) -> SqlResult<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS admin_sessions (
            id TEXT PRIMARY KEY,
            data TEXT NOT NULL,
            expires_at INTEGER NOT NULL
        )",
        [],
    )?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_admin_sessions_expires_at ON admin_sessions(expires_at)",
        [],
    )?;
    Ok(())
}

/// The program was renamed: plugin setting keys that start with `MULTIHOP_` become
/// `TIAOTIAOMAO_`. A value saved on the plugin page by a version from before the rename is
/// carried over, so an operator does not have to fill the form in again.
///
/// The new name is the one the form writes. If both names were saved for the same plugin, the
/// new row is kept and the old one dropped; a row that reaches the update statement with its
/// new name already taken is ignored by `UPDATE OR IGNORE`, so the cleanup above it is only for
/// the duplicate case.
fn migrate_plugin_setting_keys(conn: &Connection) -> SqlResult<()> {
    const OLD: &str = "MULTIHOP_";
    const NEW: &str = "TIAOTIAOMAO_";
    conn.execute(
        "DELETE FROM plugin_settings
         WHERE substr(key, 1, 9) = ?1
           AND EXISTS (SELECT 1 FROM plugin_settings AS new
                       WHERE new.plugin = plugin_settings.plugin
                         AND new.key = ?2 || substr(plugin_settings.key, 10))",
        (OLD, NEW),
    )?;
    conn.execute(
        "UPDATE OR IGNORE plugin_settings SET key = ?2 || substr(key, 10) WHERE substr(key, 1, 9) = ?1",
        (OLD, NEW),
    )?;
    Ok(())
}

/// Databases created before a short link could hold several targets get the new columns added in
/// place, and every existing `urls.link` becomes the first target of its short link. Running it
/// again changes nothing, so a restart never duplicates a target.
fn migrate_url_targets(conn: &Connection) -> SqlResult<()> {
    let has_vpn = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('url_targets') WHERE name = 'vpn_required')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_vpn {
        conn.execute(
            "ALTER TABLE url_targets ADD COLUMN vpn_required INTEGER NOT NULL DEFAULT 0 CHECK(vpn_required IN (0, 1))",
            [],
        )?;
    }
    const COLUMNS: [(&str, &str); 3] = [
        ("target_mode", "TEXT NOT NULL DEFAULT 'single'"),
        ("open_mode", "TEXT NOT NULL DEFAULT 'direct'"),
        ("prefix_length", "INTEGER NOT NULL DEFAULT 5"),
    ];
    let mut existing: Vec<String> = Vec::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(urls)")?;
        let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for name in names {
            existing.push(name?);
        }
    }
    for (name, definition) in COLUMNS {
        if !existing.iter().any(|c| c == name) {
            conn.execute(
                &format!("ALTER TABLE urls ADD COLUMN {} {}", name, definition),
                [],
            )?;
        }
    }

    // every short link that has no target yet gets its current link as the first one.
    // 极旧的库可能连 `link` 列都没有（例如只建了 urls(id, name)），那种库没有可迁移的
    // 目标，跳过即可，不能让启动失败。
    let has_link = {
        let mut stmt = conn.prepare("PRAGMA table_info(urls)")?;
        let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
        let mut found = false;
        for name in names {
            if name? == "link" {
                found = true;
            }
        }
        found
    };
    if !has_link {
        return Ok(());
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    conn.execute(
        "INSERT INTO url_targets (url_id, link, weight, enabled, sort_order, created_at)
         SELECT id, link, 100, 1, 0, ?1 FROM urls
         WHERE id NOT IN (SELECT url_id FROM url_targets)",
        [now],
    )?;
    conn.execute(
        "INSERT INTO target_candidates (target_id, link, sort_order)
         SELECT id, link, 0 FROM url_targets t
         WHERE NOT EXISTS (SELECT 1 FROM target_candidates c WHERE c.target_id = t.id)",
        [],
    )?;
    Ok(())
}

/// Databases created before the failure-state columns existed get them added in place;
/// the rows they already hold are kept.
fn migrate_cloudflare_metadata(conn: &Connection) -> SqlResult<()> {
    const COLUMNS: [(&str, &str); 5] = [
        ("status", "TEXT NOT NULL DEFAULT 'unknown'"),
        ("failed_step", "TEXT"),
        ("last_error", "TEXT"),
        ("ns_records", "TEXT"),
        ("ssl_mode", "TEXT"),
    ];
    let mut existing: Vec<String> = Vec::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(cloudflare_metadata)")?;
        let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for name in names {
            existing.push(name?);
        }
    }
    for (name, definition) in COLUMNS {
        if !existing.iter().any(|c| c == name) {
            conn.execute(
                &format!(
                    "ALTER TABLE cloudflare_metadata ADD COLUMN {} {}",
                    name, definition
                ),
                [],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_domain_access_migration_preserves_pool_membership() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE root_domains (
                root_domain TEXT PRIMARY KEY, pool TEXT NOT NULL, prefix TEXT, note TEXT,
                color TEXT, reason TEXT, pooled INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO root_domains (root_domain, pool, prefix, pooled)
                VALUES ('ready.example', 'entry', 'go', 1), ('pending.example', 'exit', NULL, 0);",
        )
        .unwrap();
        initialize_schema(&conn).unwrap();
        initialize_schema(&conn).unwrap();
        let mut stmt = conn
            .prepare("SELECT access_mode, pooled, access_attempt FROM root_domains ORDER BY pooled")
            .unwrap();
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
            .unwrap()
            .collect::<SqlResult<Vec<_>>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                ("legacy".into(), false, None),
                ("legacy".into(), true, None)
            ]
        );
    }

    #[test]
    fn old_cloudflare_table_is_migrated_and_keeps_its_rows() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE cloudflare_metadata (
                root_domain TEXT PRIMARY KEY,
                zone_id TEXT NOT NULL,
                at_record_id TEXT,
                wildcard_record_id TEXT,
                cert_configured INTEGER NOT NULL DEFAULT 0,
                ns_switched INTEGER NOT NULL DEFAULT 0,
                cert_path TEXT,
                cert_key_path TEXT
            );
            INSERT INTO cloudflare_metadata (root_domain, zone_id, at_record_id) VALUES ('old.com', 'z1', 'r1');",
        )
        .unwrap();

        initialize_schema(&conn).unwrap();
        // running it again must not fail on the columns that now exist
        initialize_schema(&conn).unwrap();

        let (zone, at, status): (String, String, String) = conn
            .query_row(
                "SELECT zone_id, at_record_id, status FROM cloudflare_metadata WHERE root_domain = 'old.com'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (zone.as_str(), at.as_str(), status.as_str()),
            ("z1", "r1", "unknown")
        );
        conn.execute(
            "SELECT failed_step, last_error, ns_records FROM cloudflare_metadata",
            [],
        )
        .ok();
    }
}
