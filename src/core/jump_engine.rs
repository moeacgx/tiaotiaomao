use crate::plugins::DomainColor;
use crate::storage::{DomainPool, ExitMode, PageOverride, RootDomainRecord, Storage};
use rand::Rng;
use std::collections::HashSet;

/// Jump result for one layer
#[allow(dead_code)] // Public API used by HTTP layer (issue #4)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JumpResult {
    /// Continue to next hostname
    Continue {
        hostname: String,
        show_page: bool,
        layer_type: LayerType,
    },
    /// Open target URL directly
    OpenTarget { target_url: String },
}

#[allow(dead_code)] // Public API used by HTTP layer (issue #4)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerType {
    Transit,
    Exit,
}

/// Global switches configuration
#[allow(dead_code)] // Public API used by HTTP layer (issue #4)
#[derive(Debug, Clone, Copy)]
pub struct GlobalSwitches {
    pub scheduling_enabled: bool,
    pub transit_page_enabled: bool,
    pub exit_page_enabled: bool,
}

/// Jump engine executes one visit according to docs/spec.md
pub struct JumpEngine {
    // No internal state - all data comes from storage and RNG is injected
}

#[allow(dead_code)] // Public API used by HTTP layer (issue #4)
impl JumpEngine {
    pub fn new() -> Self {
        Self {}
    }

    /// Execute a complete jump flow from entry to target
    ///
    /// # Arguments
    /// * `entry_host` - Entry hostname (e.g., "go.entry1.com")
    /// * `short_code` - Short code to find URL record
    /// * `storage` - Storage reference for domain and URL data
    /// * `rng` - Random number generator (injected for testing)
    /// * `switches` - Global switches configuration
    ///
    /// # Returns
    /// Vector of jump results representing the complete chain
    pub fn execute<R: Rng>(
        &self,
        entry_host: &str,
        short_code: &str,
        storage: &Storage,
        rng: &mut R,
        switches: GlobalSwitches,
    ) -> Result<Vec<JumpResult>, String> {
        // Find URL by entry host and short code
        let url = storage
            .get_url_by_entry_and_code(entry_host, short_code)
            .map_err(|e| format!("URL not found: {}", e))?;
        // 单网址：排在最前面的那条启用目标，没有启用的就用 `urls.link`
        let target = storage
            .list_targets(url.id.unwrap_or(0))
            .unwrap_or_default()
            .into_iter()
            .find(|t| t.enabled)
            .map(|t| t.link)
            .unwrap_or_else(|| url.link.clone());
        self.execute_with_target(&url, &target, storage, rng, switches)
    }

    /// The same chain, but with the target already decided (自动挑可用、发布页点选、单网址
    /// 都把选好的目标传进来)。
    pub fn execute_with_target<R: Rng>(
        &self,
        url: &crate::storage::UrlRecord,
        target_url: &str,
        storage: &Storage,
        rng: &mut R,
        switches: GlobalSwitches,
    ) -> Result<Vec<JumpResult>, String> {
        let mut results = Vec::new();
        let mut used_transit_domains = HashSet::new();

        // Process transit layers
        for _ in 0..url.transit_layers {
            if let Some(domain) = Self::pick_schedulable_domain(
                storage,
                rng,
                DomainPool::Transit,
                switches.scheduling_enabled,
                &used_transit_domains,
            )
            .map_err(|e| format!("Failed to pick transit domain: {}", e))?
            {
                used_transit_domains.insert(domain.root_domain.clone());
                let prefix = Self::generate_random_prefix(rng);
                let hostname = format!("{}.{}", prefix, domain.root_domain);
                let show_page = Self::resolve_page_switch(
                    url.transit_page_override,
                    switches.transit_page_enabled,
                );

                results.push(JumpResult::Continue {
                    hostname,
                    show_page,
                    layer_type: LayerType::Transit,
                });
            }
            // If no schedulable domain, skip this layer (don't add to results)
        }

        // Process exit
        if let Some(domain) = Self::pick_schedulable_domain(
            storage,
            rng,
            DomainPool::Exit,
            switches.scheduling_enabled,
            &HashSet::new(),
        )
        .map_err(|e| format!("Failed to pick exit domain: {}", e))?
        {
            let prefix = Self::generate_random_prefix(rng);
            let hostname = format!("{}.{}", prefix, domain.root_domain);
            let show_page =
                Self::resolve_page_switch(url.exit_page_override, switches.exit_page_enabled);

            match url.exit_mode {
                ExitMode::DirectJump | ExitMode::Nested => {
                    // Both modes first go through exit domain
                    results.push(JumpResult::Continue {
                        hostname,
                        show_page,
                        layer_type: LayerType::Exit,
                    });
                    // Then open the chosen target
                    results.push(JumpResult::OpenTarget {
                        target_url: target_url.to_string(),
                    });
                }
            }
        } else {
            // No schedulable exit domain - open the target directly
            results.push(JumpResult::OpenTarget {
                target_url: target_url.to_string(),
            });
        }

        Ok(results)
    }

    /// 随机二级前缀加在这条线路自己的域名前面：`https://a.com/x` 变成
    /// `https://afad.a.com/x`。只对根域名调用，调用方负责先用 `root_domain_target` 判定。
    pub fn apply_prefix<R: Rng>(link: &str, length: usize, rng: &mut R) -> String {
        let Some(rest) = link
            .strip_prefix("https://")
            .or_else(|| link.strip_prefix("http://"))
        else {
            return link.to_string();
        };
        let scheme_len = link.len() - rest.len();
        let (authority, tail) = match rest.find(['/', '?', '#']) {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, ""),
        };
        if authority.is_empty() || authority.contains(':') || authority.contains('@') {
            return link.to_string();
        }
        let prefix: String = (0..length)
            .map(|_| rng.gen_range(b'a'..=b'z') as char)
            .collect();
        format!("{}{}.{}{}", &link[..scheme_len], prefix, authority, tail)
    }

    /// Check if a domain is schedulable
    fn is_schedulable(domain: &RootDomainRecord, scheduling_enabled: bool) -> bool {
        if !domain.pooled {
            return false;
        }

        match domain.color {
            None | Some(DomainColor::Normal) => true,
            Some(DomainColor::Yellow) | Some(DomainColor::Red) => scheduling_enabled,
        }
    }

    /// Resolve page switch to actual boolean
    fn resolve_page_switch(page_override: PageOverride, global_enabled: bool) -> bool {
        match page_override {
            PageOverride::ForceOn => true,
            PageOverride::ForceOff => false,
            PageOverride::FollowGlobal => global_enabled,
        }
    }

    /// Pick a schedulable domain from pool, preferring unused ones
    fn pick_schedulable_domain<R: Rng>(
        storage: &Storage,
        rng: &mut R,
        pool: DomainPool,
        scheduling_enabled: bool,
        used_root_domains: &HashSet<String>,
    ) -> Result<Option<RootDomainRecord>, String> {
        let domains = storage
            .list_domains_by_pool(pool)
            .map_err(|e| format!("Failed to list domains: {}", e))?;

        let schedulable: Vec<_> = domains
            .into_iter()
            .filter(|d| Self::is_schedulable(d, scheduling_enabled))
            .collect();

        if schedulable.is_empty() {
            return Ok(None);
        }

        // Prefer unused domains
        let unused: Vec<_> = schedulable
            .iter()
            .filter(|d| !used_root_domains.contains(&d.root_domain))
            .collect();

        if !unused.is_empty() {
            let idx = rng.gen_range(0..unused.len());
            return Ok(Some(unused[idx].clone()));
        }

        // No unused left - allow repeat
        let idx = rng.gen_range(0..schedulable.len());
        Ok(Some(schedulable[idx].clone()))
    }

    /// Generate random prefix (3-8 lowercase letters)
    pub(crate) fn generate_random_prefix<R: Rng>(rng: &mut R) -> String {
        let len = rng.gen_range(3..=8);
        (0..len)
            .map(|_| {
                let c = rng.gen_range(b'a'..=b'z');
                c as char
            })
            .collect()
    }
}

impl Default for JumpEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{DomainPool, ExitMode, PageOverride, RootDomainRecord, UrlRecord};
    use rand::SeedableRng;

    fn create_test_storage() -> Storage {
        let mut storage = Storage::in_memory().unwrap();

        // Add entry domain
        storage
            .add_domain(RootDomainRecord {
                root_domain: "entry1.com".to_string(),
                pool: DomainPool::Entry,
                prefix: Some("go".to_string()),
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        // Add transit domains
        storage
            .add_domain(RootDomainRecord {
                root_domain: "transit1.com".to_string(),
                pool: DomainPool::Transit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();
        storage
            .add_domain(RootDomainRecord {
                root_domain: "transit2.com".to_string(),
                pool: DomainPool::Transit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        // Add exit domain
        storage
            .add_domain(RootDomainRecord {
                root_domain: "exit1.com".to_string(),
                pool: DomainPool::Exit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        // Create URL
        storage
            .create_url(UrlRecord {
                id: None,
                name: "Test URL".to_string(),
                link: "https://target.com".to_string(),
                note: None,
                entry_domain: "go.entry1.com".to_string(),
                transit_layers: 2,
                exit_mode: ExitMode::DirectJump,
                transit_page_override: PageOverride::FollowGlobal,
                exit_page_override: PageOverride::FollowGlobal,
                target_mode: crate::storage::TargetMode::Single,
                open_mode: crate::storage::OpenMode::Direct,
                prefix_length: 5,
            })
            .unwrap();

        // Add short code mapping
        storage
            .set_url_short_code(1, "go.entry1.com", "abc123")
            .unwrap();

        storage
    }

    #[test]
    fn test_no_repeat_when_enough_domains() {
        let storage = create_test_storage();
        let engine = JumpEngine::new();
        let mut rng = rand::thread_rng();

        let results = engine
            .execute(
                "go.entry1.com",
                "abc123",
                &storage,
                &mut rng,
                GlobalSwitches {
                    scheduling_enabled: false,
                    transit_page_enabled: true,
                    exit_page_enabled: true,
                },
            )
            .unwrap();

        // Extract transit root domains
        let transit_roots: Vec<String> = results
            .iter()
            .filter_map(|r| {
                if let JumpResult::Continue {
                    hostname,
                    layer_type: LayerType::Transit,
                    ..
                } = r
                {
                    let root = hostname.split('.').skip(1).collect::<Vec<_>>().join(".");
                    Some(root)
                } else {
                    None
                }
            })
            .collect();

        // Should have 2 transit layers with different root domains
        assert_eq!(transit_roots.len(), 2);
        assert_ne!(transit_roots[0], transit_roots[1]);
    }

    #[test]
    fn test_allow_repeat_when_not_enough_domains() {
        let mut storage = Storage::in_memory().unwrap();

        // Only one transit domain
        storage
            .add_domain(RootDomainRecord {
                root_domain: "transit1.com".to_string(),
                pool: DomainPool::Transit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        storage
            .add_domain(RootDomainRecord {
                root_domain: "entry1.com".to_string(),
                pool: DomainPool::Entry,
                prefix: Some("go".to_string()),
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        storage
            .add_domain(RootDomainRecord {
                root_domain: "exit1.com".to_string(),
                pool: DomainPool::Exit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        storage
            .create_url(UrlRecord {
                id: None,
                name: "Test".to_string(),
                link: "https://target.com".to_string(),
                note: None,
                entry_domain: "go.entry1.com".to_string(),
                transit_layers: 2,
                exit_mode: ExitMode::DirectJump,
                transit_page_override: PageOverride::FollowGlobal,
                exit_page_override: PageOverride::FollowGlobal,
                target_mode: crate::storage::TargetMode::Single,
                open_mode: crate::storage::OpenMode::Direct,
                prefix_length: 5,
            })
            .unwrap();

        storage
            .set_url_short_code(1, "go.entry1.com", "test")
            .unwrap();

        let engine = JumpEngine::new();
        let mut rng = rand::thread_rng();

        let results = engine
            .execute(
                "go.entry1.com",
                "test",
                &storage,
                &mut rng,
                GlobalSwitches {
                    scheduling_enabled: false,
                    transit_page_enabled: true,
                    exit_page_enabled: true,
                },
            )
            .unwrap();

        let transit_count = results
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    JumpResult::Continue {
                        layer_type: LayerType::Transit,
                        ..
                    }
                )
            })
            .count();

        // Should still have 2 transit layers (allow repeat)
        assert_eq!(transit_count, 2);
    }

    #[test]
    fn test_skip_layer_when_zero_schedulable() {
        let mut storage = Storage::in_memory().unwrap();

        // Transit domain is yellow and scheduling is disabled
        storage
            .add_domain(RootDomainRecord {
                root_domain: "transit1.com".to_string(),
                pool: DomainPool::Transit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Yellow),
                reason: Some("Test".to_string()),
                pooled: true,
            })
            .unwrap();

        storage
            .add_domain(RootDomainRecord {
                root_domain: "entry1.com".to_string(),
                pool: DomainPool::Entry,
                prefix: Some("go".to_string()),
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        storage
            .add_domain(RootDomainRecord {
                root_domain: "exit1.com".to_string(),
                pool: DomainPool::Exit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        storage
            .create_url(UrlRecord {
                id: None,
                name: "Test".to_string(),
                link: "https://target.com".to_string(),
                note: None,
                entry_domain: "go.entry1.com".to_string(),
                transit_layers: 2,
                exit_mode: ExitMode::DirectJump,
                transit_page_override: PageOverride::FollowGlobal,
                exit_page_override: PageOverride::FollowGlobal,
                target_mode: crate::storage::TargetMode::Single,
                open_mode: crate::storage::OpenMode::Direct,
                prefix_length: 5,
            })
            .unwrap();

        storage
            .set_url_short_code(1, "go.entry1.com", "test")
            .unwrap();

        let engine = JumpEngine::new();
        let mut rng = rand::thread_rng();

        let results = engine
            .execute(
                "go.entry1.com",
                "test",
                &storage,
                &mut rng,
                GlobalSwitches {
                    scheduling_enabled: false, // scheduling disabled
                    transit_page_enabled: true,
                    exit_page_enabled: true,
                },
            )
            .unwrap();

        let transit_count = results
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    JumpResult::Continue {
                        layer_type: LayerType::Transit,
                        ..
                    }
                )
            })
            .count();

        // Transit layers should be skipped
        assert_eq!(transit_count, 0);

        // Should still have exit
        let exit_count = results
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    JumpResult::Continue {
                        layer_type: LayerType::Exit,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(exit_count, 1);
    }

    #[test]
    fn test_skip_exit_and_open_target_directly() {
        let mut storage = Storage::in_memory().unwrap();

        // Exit domain is red and scheduling is disabled
        storage
            .add_domain(RootDomainRecord {
                root_domain: "exit1.com".to_string(),
                pool: DomainPool::Exit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Red),
                reason: Some("Test".to_string()),
                pooled: true,
            })
            .unwrap();

        storage
            .add_domain(RootDomainRecord {
                root_domain: "entry1.com".to_string(),
                pool: DomainPool::Entry,
                prefix: Some("go".to_string()),
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        storage
            .create_url(UrlRecord {
                id: None,
                name: "Test".to_string(),
                link: "https://target.com".to_string(),
                note: None,
                entry_domain: "go.entry1.com".to_string(),
                transit_layers: 0,
                exit_mode: ExitMode::DirectJump,
                transit_page_override: PageOverride::FollowGlobal,
                exit_page_override: PageOverride::FollowGlobal,
                target_mode: crate::storage::TargetMode::Single,
                open_mode: crate::storage::OpenMode::Direct,
                prefix_length: 5,
            })
            .unwrap();

        storage
            .set_url_short_code(1, "go.entry1.com", "test")
            .unwrap();

        let engine = JumpEngine::new();
        let mut rng = rand::thread_rng();

        let results = engine
            .execute(
                "go.entry1.com",
                "test",
                &storage,
                &mut rng,
                GlobalSwitches {
                    scheduling_enabled: false, // scheduling disabled
                    transit_page_enabled: true,
                    exit_page_enabled: true,
                },
            )
            .unwrap();

        // Should directly open target, no exit layer
        assert_eq!(results.len(), 1);
        assert!(matches!(results[0], JumpResult::OpenTarget { .. }));
    }

    #[test]
    fn test_yellow_red_schedulable_when_enabled() {
        let mut storage = Storage::in_memory().unwrap();

        // Transit domain is yellow
        storage
            .add_domain(RootDomainRecord {
                root_domain: "transit1.com".to_string(),
                pool: DomainPool::Transit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Yellow),
                reason: Some("Test".to_string()),
                pooled: true,
            })
            .unwrap();

        storage
            .add_domain(RootDomainRecord {
                root_domain: "entry1.com".to_string(),
                pool: DomainPool::Entry,
                prefix: Some("go".to_string()),
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        storage
            .add_domain(RootDomainRecord {
                root_domain: "exit1.com".to_string(),
                pool: DomainPool::Exit,
                prefix: None,
                note: None,
                color: Some(DomainColor::Normal),
                reason: None,
                pooled: true,
            })
            .unwrap();

        storage
            .create_url(UrlRecord {
                id: None,
                name: "Test".to_string(),
                link: "https://target.com".to_string(),
                note: None,
                entry_domain: "go.entry1.com".to_string(),
                transit_layers: 1,
                exit_mode: ExitMode::DirectJump,
                transit_page_override: PageOverride::FollowGlobal,
                exit_page_override: PageOverride::FollowGlobal,
                target_mode: crate::storage::TargetMode::Single,
                open_mode: crate::storage::OpenMode::Direct,
                prefix_length: 5,
            })
            .unwrap();

        storage
            .set_url_short_code(1, "go.entry1.com", "test")
            .unwrap();

        let engine = JumpEngine::new();
        let mut rng = rand::thread_rng();

        let results = engine
            .execute(
                "go.entry1.com",
                "test",
                &storage,
                &mut rng,
                GlobalSwitches {
                    scheduling_enabled: true, // scheduling enabled
                    transit_page_enabled: true,
                    exit_page_enabled: true,
                },
            )
            .unwrap();

        // Yellow domain should be drawn
        let transit_count = results
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    JumpResult::Continue {
                        layer_type: LayerType::Transit,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(transit_count, 1);
    }

    #[test]
    fn a_prefix_goes_on_the_targets_own_domain() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        let out = JumpEngine::apply_prefix("https://a.com/x?y=1", 5, &mut rng);
        let rest = out.strip_prefix("https://").expect("scheme 不变");
        let host = rest.split('/').next().unwrap();
        let label = host.strip_suffix(".a.com").expect("前缀加在 a.com 前面");
        assert_eq!(label.len(), 5);
        assert!(label.chars().all(|c| c.is_ascii_lowercase()));
        assert!(out.ends_with("/x?y=1"), "路径和查询保留：{}", out);

        // 长度可配
        let out = JumpEngine::apply_prefix("http://b.com", 3, &mut rng);
        let label = out
            .strip_prefix("http://")
            .unwrap()
            .split('.')
            .next()
            .unwrap();
        assert_eq!(label.len(), 3);
        // 每条线路加在自己的域名前面，不会串到别的线路
        assert!(out.ends_with(".b.com"));
    }
}
