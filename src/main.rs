mod admin;
mod core;
mod env_compat;
mod mcp;
mod page;
mod plugins;
mod runtime;
mod server;
mod stats;
mod storage;
mod update;

use std::env;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

/// 程序更名后，用旧名字（`multihop`）启动时在标准错误上提示一次。判断依据是可执行文件的
/// 文件名，不依赖命令行参数，所以 `multihop`、`multihop mcp`、`multihop update` 都会提示。
fn is_invoked_by_old_name(exe: Option<&std::path::Path>) -> bool {
    exe.and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().eq_ignore_ascii_case("multihop"))
        .unwrap_or(false)
}

/// 默认数据库文件名：新名字优先，但旧名字的库文件在、新名字的不在时继续用旧文件，
/// 不丢数据也不悄悄新建空库。
fn default_db_path(dir: &std::path::Path) -> PathBuf {
    let new_path = dir.join("tiaotiaomao.db");
    let old_path = dir.join("multihop.db");
    if !new_path.exists() && old_path.exists() {
        old_path
    } else {
        new_path
    }
}

fn main() {
    let exe = std::env::current_exe().ok();
    if is_invoked_by_old_name(exe.as_deref()) {
        eprintln!("提示：程序已更名为 tiaotiaomao，multihop 只是兼容别名，请改用 tiaotiaomao。");
    }
    let args: Vec<String> = env::args().skip(1).collect();
    match update::parse_args(&args) {
        update::Command::Serve => {}
        update::Command::Version => {
            println!("{}", update::version_line());
            return;
        }
        update::Command::Help => {
            print!("{}", update::HELP_TEXT);
            return;
        }
        update::Command::Invalid(message) => {
            eprintln!("{}", message);
            std::process::exit(2);
        }
        update::Command::Mcp { url, token } => {
            // stdio and blocking HTTP: also outside the async runtime
            std::process::exit(mcp::run(&url, &token));
        }
        update::Command::Update(options) => {
            // not inside the async runtime: the update uses blocking HTTP
            let updater = update::Updater::from_env();
            let code = update::run_update_command(
                &updater,
                options,
                &mut update::ask_on_terminal,
                &mut std::io::stdout(),
            );
            std::process::exit(code);
        }
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("无法创建异步运行时")
        .block_on(serve());
}

/// Bind the listening port. After an in-place update the old process may still hold it for a
/// moment, so "address in use" is retried for a while before giving up.
async fn bind_with_retry(addr: SocketAddr) -> tokio::net::TcpListener {
    let mut waited = 0;
    loop {
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => return listener,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && waited < 30 => {
                if waited == 0 {
                    tracing::warn!(
                        "端口 {} 还被占用，最多等待 30 秒（更新重启时旧进程正在退出）",
                        addr
                    );
                }
                waited += 1;
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            Err(e) => panic!("无法监听端口 {}：{}", addr, e),
        }
    }
}

async fn serve() {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    tracing::info!("跳跳猫服务启动中");

    // 监听地址：TIAOTIAOMAO_BIND（旧名 MULTIHOP_BIND，默认 127.0.0.1）和
    // TIAOTIAOMAO_PORT（旧名 MULTIHOP_PORT，再退到更早的 ADMIN_PORT，默认 3000）
    let bind = env_compat::var("TIAOTIAOMAO_BIND").unwrap_or_else(|| "127.0.0.1".to_string());
    let port: u16 = env_compat::var("TIAOTIAOMAO_PORT")
        .or_else(|| env::var("ADMIN_PORT").ok())
        .and_then(|p| p.parse().ok())
        .unwrap_or(3000);
    let addr: SocketAddr = format!("{}:{}", bind, port)
        .parse()
        .expect("TIAOTIAOMAO_BIND 不是有效的 IP 地址");

    // 先占住端口再启动插件：更新重启时新进程在这里等旧进程退出，不会和它同时跑定时任务
    let listener = bind_with_retry(addr).await;

    // 数据库路径：TIAOTIAOMAO_DB_PATH（旧名 MULTIHOP_DB_PATH）。没设时默认当前目录的
    // tiaotiaomao.db；旧版的 multihop.db 还在、新文件还没有时，继续用旧文件。
    let storage_path = env_compat::var("TIAOTIAOMAO_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_db_path(&env::current_dir().expect("无法读取当前目录")));
    tracing::info!("数据库：{}", storage_path.display());

    // 跳转用自己的存储连接，后台和插件定时任务经核心共用另一个连接。
    // 两个连接指向同一个 SQLite 文件，写入互相等待，不会失败。
    let web_storage = storage::Storage::open(&storage_path).expect("无法打开数据库");
    let plugin_storage = storage::Storage::open(&storage_path).expect("无法为插件打开数据库");
    // 后台登录会话也存在这个库里，重启后仍然有效（内置更新会重启服务）
    let session_store =
        admin::SqliteSessionStore::open(&storage_path).expect("无法打开后台会话存储");

    // 管理员账号：ADMIN_USERNAME 默认 admin，ADMIN_PASSWORD 必须设置
    let admin_username = env::var("ADMIN_USERNAME").unwrap_or_else(|_| "admin".to_string());
    let admin_password =
        env::var("ADMIN_PASSWORD").expect("必须设置环境变量 ADMIN_PASSWORD，管理后台才能登录");
    let credentials = admin::Credentials::from_password(admin_username.clone(), &admin_password)
        .expect("无法对管理员密码做哈希");
    let auth = admin::AdminAuth::new(Some(credentials));
    tracing::info!("管理员账号：{}", admin_username);
    tracing::info!(
        "浏览统计按 {} 切分日期（TIAOTIAOMAO_TZ_OFFSET_HOURS）",
        stats::tz_label(stats::tz_offset_hours())
    );

    // 插件：核心拿着插件宿主，定时任务把结果报给核心。缺密钥的插件不启动，日志里写明。
    // 后台操作和定时任务共用这一个核心，拨测、Cloudflare 的手动操作用的就是定时任务那份插件实例
    let core = runtime::init_core(plugin_storage).await;
    let _plugin_tasks = runtime::start_plugins(core.clone());

    // 后台挂在 /admin，其余请求按 Host 进跳转
    let app = server::build_app(
        Arc::new(tokio::sync::Mutex::new(web_storage)),
        core,
        auth,
        server::PublicConfig::from_env(),
        session_store,
    );

    tracing::info!("服务已启动：http://{}（后台在 /admin/login）", addr);

    // the peer address is what visitors are told apart by when no CF-Connecting-IP arrives
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .expect("服务异常退出");
}
#[cfg(test)]
mod tests {
    use super::*;
    use plugins::DomainColor;
    use storage::{DomainPool, ExitMode, PageOverride, RootDomainRecord, UrlRecord};

    #[test]
    fn old_binary_name_is_detected() {
        use std::path::Path;
        // 路径分隔符跟着平台走：Windows 上反斜杠才算分隔符，Linux 上不算
        let (old, new) = if cfg!(windows) {
            ("C:\\tools\\multihop.exe", "C:\\tools\\tiaotiaomao.exe")
        } else {
            ("/usr/local/bin/multihop", "/usr/local/bin/tiaotiaomao")
        };
        assert!(is_invoked_by_old_name(Some(Path::new(old))));
        assert!(!is_invoked_by_old_name(Some(Path::new(new))));
        assert!(!is_invoked_by_old_name(None));
    }

    #[test]
    fn default_db_prefers_the_new_name() {
        let dir = std::env::temp_dir().join(format!("tiaotiaomao-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 两个文件都没有：用新名字
        assert_eq!(default_db_path(&dir), dir.join("tiaotiaomao.db"));

        // 只有旧文件：继续用旧文件，不新建空库
        std::fs::write(dir.join("multihop.db"), b"old").unwrap();
        assert_eq!(default_db_path(&dir), dir.join("multihop.db"));

        // 新文件一出现就用新文件
        std::fs::write(dir.join("tiaotiaomao.db"), b"new").unwrap();
        assert_eq!(default_db_path(&dir), dir.join("tiaotiaomao.db"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_core_initialization() {
        let plugin_host = plugins::PluginHost::new();
        let _core = core::Core::new(plugin_host);
    }

    #[test]
    fn test_plugin_host_initialization() {
        let _plugin_host = plugins::PluginHost::new();
    }

    #[test]
    fn test_domain_status_stored_in_core() {
        let plugin_host = plugins::PluginHost::new();
        let mut core = core::Core::new(plugin_host);

        // Add a domain to storage first
        let domain = RootDomainRecord {
            root_domain: "example.com".to_string(),
            pool: DomainPool::Entry,
            prefix: Some("test".to_string()),
            note: None,
            color: None,
            reason: None,
            pooled: false,
        };
        core.storage_mut().add_domain(domain).unwrap();

        // Simulate monitor plugin reporting through core
        core.handle_domain_status_report(
            "example.com".to_string(),
            DomainColor::Yellow,
            "High latency".to_string(),
        )
        .unwrap();

        // Core reads color from storage
        let color = core.get_domain_color("example.com");
        assert_eq!(color, Some(DomainColor::Yellow));

        // Retrieve full record
        let record = core.storage().get_domain("example.com").unwrap();
        assert_eq!(record.color, Some(DomainColor::Yellow));
        assert_eq!(record.reason, Some("High latency".to_string()));
    }

    #[test]
    fn test_domain_color_not_reported() {
        let plugin_host = plugins::PluginHost::new();
        let mut core = core::Core::new(plugin_host);

        // Add domain without color report
        let domain = RootDomainRecord {
            root_domain: "unreported.com".to_string(),
            pool: DomainPool::Entry,
            prefix: Some("test".to_string()),
            note: None,
            color: None,
            reason: None,
            pooled: false,
        };
        core.storage_mut().add_domain(domain).unwrap();

        // No report means None, not Normal
        let color = core.get_domain_color("unreported.com");
        assert!(color.is_none());
    }

    #[test]
    fn test_storage_domain_operations() {
        use storage::Storage;

        let mut storage = Storage::in_memory().unwrap();

        // Add entry domain
        let entry_domain = RootDomainRecord {
            root_domain: "entry.example.com".to_string(),
            pool: DomainPool::Entry,
            prefix: Some("short".to_string()),
            note: Some("Test entry".to_string()),
            color: None,
            reason: None,
            pooled: false,
        };
        storage.add_domain(entry_domain.clone()).unwrap();

        // Retrieve and verify
        let retrieved = storage.get_domain("entry.example.com").unwrap();
        assert_eq!(retrieved.root_domain, "entry.example.com");
        assert_eq!(retrieved.pool, DomainPool::Entry);
        assert_eq!(retrieved.prefix, Some("short".to_string()));
        assert!(!retrieved.pooled);

        // Add transit domain (no prefix)
        let transit_domain = RootDomainRecord {
            root_domain: "transit.example.com".to_string(),
            pool: DomainPool::Transit,
            prefix: None,
            note: None,
            color: Some(DomainColor::Normal),
            reason: Some("All good".to_string()),
            pooled: true,
        };
        storage.add_domain(transit_domain).unwrap();

        // List by pool
        let entry_domains = storage.list_domains_by_pool(DomainPool::Entry).unwrap();
        assert_eq!(entry_domains.len(), 1);
        let transit_domains = storage.list_domains_by_pool(DomainPool::Transit).unwrap();
        assert_eq!(transit_domains.len(), 1);

        // Cannot add same domain to different pool
        let duplicate = RootDomainRecord {
            root_domain: "entry.example.com".to_string(),
            pool: DomainPool::Transit,
            prefix: None,
            note: None,
            color: None,
            reason: None,
            pooled: false,
        };
        let result = storage.add_domain(duplicate);
        assert!(result.is_err());

        // Batch delete
        let deleted = storage
            .delete_domains(&["entry.example.com".to_string()])
            .unwrap();
        assert_eq!(deleted, 1);

        // Verify deleted
        let result = storage.get_domain("entry.example.com");
        assert!(result.is_err());
    }

    #[test]
    fn test_entry_prefix_immutable() {
        use storage::Storage;

        let mut storage = Storage::in_memory().unwrap();

        // Add entry domain with prefix
        let domain = RootDomainRecord {
            root_domain: "immutable.example.com".to_string(),
            pool: DomainPool::Entry,
            prefix: Some("original".to_string()),
            note: None,
            color: None,
            reason: None,
            pooled: false,
        };
        storage.add_domain(domain).unwrap();

        // Try to add again with different prefix - should fail
        let updated = RootDomainRecord {
            root_domain: "immutable.example.com".to_string(),
            pool: DomainPool::Entry,
            prefix: Some("changed".to_string()),
            note: Some("Updated note".to_string()),
            color: None,
            reason: None,
            pooled: true,
        };
        let result = storage.add_domain(updated);
        assert!(result.is_err());

        // Prefix should remain unchanged
        let retrieved = storage.get_domain("immutable.example.com").unwrap();
        assert_eq!(retrieved.prefix, Some("original".to_string()));
    }

    #[test]
    fn test_batch_add_domains() {
        use storage::Storage;

        let mut storage = Storage::in_memory().unwrap();

        let domains = vec![
            RootDomainRecord {
                root_domain: "batch1.example.com".to_string(),
                pool: DomainPool::Entry,
                prefix: Some("b1".to_string()),
                note: None,
                color: None,
                reason: None,
                pooled: false,
            },
            RootDomainRecord {
                root_domain: "batch2.example.com".to_string(),
                pool: DomainPool::Transit,
                prefix: None,
                note: None,
                color: None,
                reason: None,
                pooled: true,
            },
            RootDomainRecord {
                root_domain: "batch1.example.com".to_string(), // Duplicate
                pool: DomainPool::Entry,
                prefix: Some("different".to_string()),
                note: None,
                color: None,
                reason: None,
                pooled: false,
            },
        ];

        let results = storage.add_domains_batch(domains);
        assert_eq!(results.len(), 3);
        assert!(results[0].is_ok()); // First one succeeds
        assert!(results[1].is_ok()); // Second one succeeds
        assert!(results[2].is_err()); // Duplicate fails

        // Verify only two were added
        let entry_domains = storage.list_domains_by_pool(DomainPool::Entry).unwrap();
        assert_eq!(entry_domains.len(), 1);
        let transit_domains = storage.list_domains_by_pool(DomainPool::Transit).unwrap();
        assert_eq!(transit_domains.len(), 1);
    }

    #[test]
    fn test_batch_delete_domains() {
        use storage::Storage;

        let mut storage = Storage::in_memory().unwrap();

        // Add some domains
        for i in 1..=5 {
            storage
                .add_domain(RootDomainRecord {
                    root_domain: format!("del{}.example.com", i),
                    pool: DomainPool::Entry,
                    prefix: Some(format!("d{}", i)),
                    note: None,
                    color: None,
                    reason: None,
                    pooled: false,
                })
                .unwrap();
        }

        // Batch delete with one non-existent
        let to_delete = vec![
            "del1.example.com".to_string(),
            "del2.example.com".to_string(),
            "nonexistent.example.com".to_string(),
        ];

        let results = storage.delete_domains_batch(to_delete);
        assert_eq!(results.len(), 3);
        assert!(results[0].is_ok());
        assert!(results[1].is_ok());
        assert!(results[2].is_err()); // Non-existent fails

        // Verify 2 were deleted, 3 remain
        let remaining = storage.list_domains_by_pool(DomainPool::Entry).unwrap();
        assert_eq!(remaining.len(), 3);
    }

    #[test]
    fn test_storage_url_operations() {
        use storage::Storage;

        let mut storage = Storage::in_memory().unwrap();

        // Create URL with defaults
        let url = UrlRecord {
            id: None,
            name: "Test Site".to_string(),
            link: "https://example.com".to_string(),
            note: Some("A test URL".to_string()),
            entry_domain: "entry.example.com".to_string(),
            transit_layers: 2,
            exit_mode: ExitMode::DirectJump,
            transit_page_override: PageOverride::FollowGlobal,
            exit_page_override: PageOverride::FollowGlobal,
            target_mode: crate::storage::TargetMode::Single,
            open_mode: crate::storage::OpenMode::Direct,
            prefix_length: 5,
        };

        let url_id = storage.create_url(url).unwrap();
        assert!(url_id > 0);

        // Retrieve
        let retrieved = storage.get_url(url_id).unwrap();
        assert_eq!(retrieved.name, "Test Site");
        assert_eq!(retrieved.transit_layers, 2);
        assert_eq!(retrieved.exit_mode, ExitMode::DirectJump);
        assert_eq!(retrieved.transit_page_override, PageOverride::FollowGlobal);

        // List all
        let urls = storage.list_urls().unwrap();
        assert_eq!(urls.len(), 1);

        // Delete
        storage.delete_url(url_id).unwrap();
        let result = storage.get_url(url_id);
        assert!(result.is_err());
    }

    #[test]
    fn test_storage_category_operations() {
        use storage::Storage;

        let mut storage = Storage::in_memory().unwrap();

        // Create URL
        let url = UrlRecord {
            id: None,
            name: "Test Site".to_string(),
            link: "https://example.com".to_string(),
            note: None,
            entry_domain: "entry.example.com".to_string(),
            transit_layers: 0,
            exit_mode: ExitMode::Nested,
            transit_page_override: PageOverride::ForceOn,
            exit_page_override: PageOverride::ForceOff,
            target_mode: crate::storage::TargetMode::Single,
            open_mode: crate::storage::OpenMode::Direct,
            prefix_length: 5,
        };
        let url_id = storage.create_url(url).unwrap();

        // Create categories
        let cat1_id = storage
            .create_category("Tech".to_string(), Some("Technology sites".to_string()))
            .unwrap();
        let cat2_id = storage.create_category("News".to_string(), None).unwrap();

        // Add URL to both categories (many-to-many)
        storage.add_url_to_category(url_id, cat1_id).unwrap();
        storage.add_url_to_category(url_id, cat2_id).unwrap();

        // Get categories for URL
        let categories = storage.get_url_categories(url_id).unwrap();
        assert_eq!(categories.len(), 2);

        // Get URLs in category
        let urls_in_tech = storage.get_category_urls(cat1_id).unwrap();
        assert_eq!(urls_in_tech.len(), 1);
        assert_eq!(urls_in_tech[0].name, "Test Site");

        // Remove from one category
        storage.remove_url_from_category(url_id, cat1_id).unwrap();
        let categories_after = storage.get_url_categories(url_id).unwrap();
        assert_eq!(categories_after.len(), 1);
        assert_eq!(categories_after[0].name, "News");
    }

    #[test]
    fn test_foreign_key_cascade_delete_url() {
        use storage::Storage;

        let mut storage = Storage::in_memory().unwrap();

        // Create URL and category
        let url_id = storage
            .create_url(UrlRecord {
                id: None,
                name: "Test".to_string(),
                link: "https://example.com".to_string(),
                note: None,
                entry_domain: "entry.example.com".to_string(),
                transit_layers: 2,
                exit_mode: ExitMode::default(),
                transit_page_override: PageOverride::default(),
                exit_page_override: PageOverride::default(),
                target_mode: crate::storage::TargetMode::Single,
                open_mode: crate::storage::OpenMode::Direct,
                prefix_length: 5,
            })
            .unwrap();

        let cat_id = storage.create_category("Test".to_string(), None).unwrap();

        // Associate them
        storage.add_url_to_category(url_id, cat_id).unwrap();

        // Delete URL should cascade delete association
        storage.delete_url(url_id).unwrap();

        // Category should still exist but have no URLs
        let urls = storage.get_category_urls(cat_id).unwrap();
        assert_eq!(urls.len(), 0);
    }

    #[test]
    fn test_storage_switches() {
        use storage::{Storage, SwitchesRecord};

        let mut storage = Storage::in_memory().unwrap();

        // Check defaults
        let switches = storage.get_switches().unwrap();
        assert!(!switches.dispatch);
        assert!(switches.transit_page);
        assert!(switches.exit_page);

        // Update
        let new_switches = SwitchesRecord {
            dispatch: true,
            transit_page: false,
            exit_page: true,
        };
        storage.update_switches(new_switches).unwrap();

        // Verify
        let updated = storage.get_switches().unwrap();
        assert!(updated.dispatch);
        assert!(!updated.transit_page);
        assert!(updated.exit_page);
    }

    #[test]
    fn test_domain_pooled_state() {
        use storage::Storage;

        let mut storage = Storage::in_memory().unwrap();

        // Domain not yet pooled
        let domain = RootDomainRecord {
            root_domain: "pending.example.com".to_string(),
            pool: DomainPool::Entry,
            prefix: Some("wait".to_string()),
            note: None,
            color: None,
            reason: None,
            pooled: false,
        };
        storage.add_domain(domain).unwrap();

        let retrieved = storage.get_domain("pending.example.com").unwrap();
        assert!(!retrieved.pooled);
    }

    #[test]
    fn test_delete_domain_does_not_affect_existing_hostnames() {
        use storage::Storage;

        let mut storage = Storage::in_memory().unwrap();

        // This test documents that domain deletion only removes pool records
        // It does not modify existing hostnames or issued short links
        // (Those are managed by other parts of the system)

        let domain = RootDomainRecord {
            root_domain: "temp.example.com".to_string(),
            pool: DomainPool::Entry,
            prefix: Some("tmp".to_string()),
            note: None,
            color: None,
            reason: None,
            pooled: true,
        };
        storage.add_domain(domain).unwrap();

        // Delete domain
        let deleted = storage
            .delete_domains(&["temp.example.com".to_string()])
            .unwrap();
        assert_eq!(deleted, 1);

        // Domain gone from pool
        let result = storage.get_domain("temp.example.com");
        assert!(result.is_err());

        // Note: This test doesn't verify that existing hostnames/links are preserved
        // because those data structures don't exist yet. Future issues will add them.
    }

    #[test]
    fn test_persistent_storage() {
        use std::fs;
        use storage::Storage;

        // Create a temporary directory
        let temp_dir = std::env::temp_dir().join("multihop_test");
        fs::create_dir_all(&temp_dir).unwrap();
        let db_path = temp_dir.join("test_persistent.db");

        // Write to file storage
        {
            let mut storage = Storage::open(&db_path).unwrap();
            storage
                .add_domain(RootDomainRecord {
                    root_domain: "persistent.example.com".to_string(),
                    pool: DomainPool::Entry,
                    prefix: Some("persist".to_string()),
                    note: Some("Test persistence".to_string()),
                    color: None,
                    reason: None,
                    pooled: true,
                })
                .unwrap();
        }

        // Reopen and read back
        {
            let storage = Storage::open(&db_path).unwrap();
            let domain = storage.get_domain("persistent.example.com").unwrap();
            assert_eq!(domain.root_domain, "persistent.example.com");
            assert_eq!(domain.pool, DomainPool::Entry);
            assert_eq!(domain.prefix, Some("persist".to_string()));
            assert_eq!(domain.note, Some("Test persistence".to_string()));
            assert!(domain.pooled);
        }

        // Cleanup
        fs::remove_file(&db_path).ok();
        fs::remove_dir(&temp_dir).ok();
    }
}
