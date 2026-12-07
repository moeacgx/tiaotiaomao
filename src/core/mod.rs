mod cloudflare;
mod jump_engine;
mod probe;

pub use jump_engine::{GlobalSwitches, JumpEngine, JumpResult, LayerType};
pub use probe::{now_unix as probe_now, probe};

use crate::plugins::{DomainColor, PluginHost};
use crate::storage::{Storage, StorageResult};

#[allow(unused_imports)]
pub use cloudflare::{CloudflareAddOutcome, CloudflareDeleteOutcome};

/// Core owns the three domain pools, jump engine, three global switches, and plugin host
#[allow(dead_code)]
pub struct Core {
    /// Storage layer
    storage: Storage,
    /// Jump engine
    jump_engine: JumpEngine,
    /// Plugin host (doesn't store color/reason anymore)
    plugin_host: PluginHost,
}

#[allow(dead_code)]
impl Core {
    pub fn new(plugin_host: PluginHost) -> Self {
        Self::with_storage(Storage::in_memory().unwrap(), plugin_host)
    }

    pub fn with_storage(storage: Storage, plugin_host: PluginHost) -> Self {
        let core = Self {
            storage,
            jump_engine: JumpEngine::new(),
            plugin_host,
        };
        core.reload_plugin_settings();
        core
    }

    /// Load the plugin settings saved in the admin into the copy the plugins read from. The
    /// plugins never lock the core to read their configuration (the core is locked while they
    /// run), so every change goes through here or through `set_plugin_setting`.
    pub fn reload_plugin_settings(&self) {
        match self.storage.list_all_plugin_settings() {
            Ok(all) => self.plugin_host.settings().replace_all(all),
            Err(e) => tracing::warn!("读不到后台保存的插件设置，改用环境变量：{}", e),
        }
    }

    /// Whether the admin has this plugin switched on (a plugin that was never switched is on)
    pub fn plugin_enabled(&self, plugin: &str) -> bool {
        self.storage.get_plugin_enabled(plugin).unwrap_or(true)
    }

    /// Save (or, with `None` or an empty value, clear) one admin setting. The row is written
    /// first; the plugins see the new value on their next read, no restart needed. Clearing
    /// makes the plugin fall back to the environment variable.
    pub fn set_plugin_setting(
        &mut self,
        plugin: &str,
        key: &str,
        value: Option<&str>,
    ) -> StorageResult<()> {
        match value.map(str::trim).filter(|v| !v.is_empty()) {
            Some(v) => self
                .storage
                .set_plugin_setting(plugin, key, v.to_string())?,
            None => self.storage.delete_plugin_setting(plugin, key)?,
        }
        self.plugin_host.settings().apply(key, value);
        Ok(())
    }

    /// Get plugin host reference
    pub fn plugin_host(&self) -> &PluginHost {
        &self.plugin_host
    }

    /// Get mutable plugin host reference
    pub fn plugin_host_mut(&mut self) -> &mut PluginHost {
        &mut self.plugin_host
    }

    /// Get storage reference
    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    /// Get mutable storage reference
    pub fn storage_mut(&mut self) -> &mut Storage {
        &mut self.storage
    }

    /// Handle domain status report from monitor plugin
    /// This is called when plugin_host receives a report
    pub fn handle_domain_status_report(
        &mut self,
        root_domain: String,
        color: DomainColor,
        reason: String,
    ) -> StorageResult<()> {
        self.storage
            .update_domain_status(&root_domain, color, reason)
    }

    /// Get domain color from storage
    /// Returns None if domain doesn't exist or not yet reported
    pub fn get_domain_color(&self, domain: &str) -> Option<DomainColor> {
        self.storage
            .get_domain(domain)
            .ok()
            .and_then(|record| record.color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::monitor::MonitorPlugin;
    use crate::storage::{DomainPool, RootDomainRecord};

    #[test]
    fn test_monitor_does_not_toggle_dispatch_switch() {
        let plugin_host = PluginHost::new();
        let mut core = Core::new(plugin_host);

        // Add a domain to pool
        core.storage_mut()
            .add_domain(RootDomainRecord {
                root_domain: "test.com".to_string(),
                pool: DomainPool::Entry,
                prefix: Some("www".to_string()),
                note: None,
                color: None,
                reason: None,
                pooled: true,
            })
            .unwrap();

        // Get initial dispatch switch state
        let initial_switches = core.storage().get_switches().unwrap();
        let initial_dispatch = initial_switches.dispatch;

        // Simulate monitor reporting yellow
        core.handle_domain_status_report(
            "test.com".to_string(),
            DomainColor::Yellow,
            "建议处理：测试原因".to_string(),
        )
        .unwrap();

        // Verify dispatch switch unchanged
        let after_switches = core.storage().get_switches().unwrap();
        assert_eq!(
            initial_dispatch, after_switches.dispatch,
            "Dispatch switch should not change after monitor report"
        );

        // Verify color was updated
        let color = core.get_domain_color("test.com");
        assert_eq!(color, Some(DomainColor::Yellow));
    }

    #[test]
    fn test_monitor_recovery_does_not_toggle_switch() {
        let plugin_host = PluginHost::new();
        let mut core = Core::new(plugin_host);

        // Add domain
        core.storage_mut()
            .add_domain(RootDomainRecord {
                root_domain: "recover.com".to_string(),
                pool: DomainPool::Transit,
                prefix: None,
                note: None,
                color: None,
                reason: None,
                pooled: true,
            })
            .unwrap();

        // Report red
        core.handle_domain_status_report(
            "recover.com".to_string(),
            DomainColor::Red,
            "立即处理：所有省份不可访问".to_string(),
        )
        .unwrap();

        let switches_after_red = core.storage().get_switches().unwrap();

        // Recover to normal
        core.handle_domain_status_report(
            "recover.com".to_string(),
            DomainColor::Normal,
            "已恢复".to_string(),
        )
        .unwrap();

        let switches_after_recovery = core.storage().get_switches().unwrap();
        assert_eq!(
            switches_after_red.dispatch, switches_after_recovery.dispatch,
            "Dispatch switch should not change when domain recovers"
        );

        // Verify color was updated to normal
        let color = core.get_domain_color("recover.com");
        assert_eq!(color, Some(DomainColor::Normal));
    }

    #[test]
    fn test_monitor_plugin_integration() {
        use crate::plugins::monitor::{vendor::MockVendor, ProvinceResult};

        // Create mock vendor with predetermined results
        let mut mock = MockVendor::new();
        mock.set_result(
            "example.com",
            Ok(vec![
                (
                    "Beijing".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.8 },
                ),
                (
                    "Shanghai".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.9 },
                ),
                ("Guangdong".to_string(), ProvinceResult::Available),
            ]
            .into_iter()
            .collect()),
        );

        let monitor = MonitorPlugin::with_vendor(Box::new(mock));
        let result = monitor.check_domain("example.com").unwrap();

        assert_eq!(result.0, DomainColor::Yellow);
        assert!(result.1.contains("建议处理"));
        assert!(result.1.contains("2/3"));
    }

    #[test]
    fn test_monitoring_run_integration() {
        use crate::plugins::monitor::{vendor::MockVendor, MonitorPlugin, ProvinceResult};

        // Set up storage with domains in all three pools
        let mut storage = Storage::in_memory().unwrap();
        storage
            .add_domain(RootDomainRecord {
                root_domain: "entry.com".to_string(),
                pool: DomainPool::Entry,
                prefix: Some("www".to_string()),
                note: None,
                color: None,
                reason: None,
                pooled: true,
            })
            .unwrap();
        storage
            .add_domain(RootDomainRecord {
                root_domain: "transit.com".to_string(),
                pool: DomainPool::Transit,
                prefix: None,
                note: None,
                color: None,
                reason: None,
                pooled: true,
            })
            .unwrap();
        storage
            .add_domain(RootDomainRecord {
                root_domain: "exit.com".to_string(),
                pool: DomainPool::Exit,
                prefix: None,
                note: None,
                color: None,
                reason: None,
                pooled: true,
            })
            .unwrap();

        // Set up mock monitor
        let mut mock = MockVendor::new();
        mock.set_result(
            "entry.com",
            Ok(vec![
                ("Beijing".to_string(), ProvinceResult::Available),
                ("Shanghai".to_string(), ProvinceResult::Available),
            ]
            .into_iter()
            .collect()),
        );
        mock.set_result(
            "transit.com",
            Ok(vec![
                (
                    "Beijing".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.7 },
                ),
                (
                    "Shanghai".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.8 },
                ),
            ]
            .into_iter()
            .collect()),
        );
        mock.set_result(
            "exit.com",
            Ok(vec![
                (
                    "Beijing".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 1.0 },
                ),
                (
                    "Shanghai".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 1.0 },
                ),
            ]
            .into_iter()
            .collect()),
        );

        let monitor = MonitorPlugin::with_vendor(Box::new(mock));

        let plugin_host = PluginHost::new();
        let mut core = Core::with_storage(storage, plugin_host);

        // Get initial dispatch switch
        let initial_dispatch = core.storage().get_switches().unwrap().dispatch;

        // Run monitoring for all domains
        let storage_ref = core.storage();
        let all_domains: Vec<String> = [DomainPool::Entry, DomainPool::Transit, DomainPool::Exit]
            .iter()
            .flat_map(|pool| {
                storage_ref
                    .list_domains_by_pool(*pool)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|rec| rec.root_domain)
            })
            .collect();

        monitor.run_monitoring(
            || all_domains.clone(),
            |domain, color, reason| {
                core.handle_domain_status_report(domain, color, reason)
                    .unwrap();
            },
        );

        // Verify dispatch switch unchanged
        let after_dispatch = core.storage().get_switches().unwrap().dispatch;
        assert_eq!(
            initial_dispatch, after_dispatch,
            "Dispatch switch should not change after monitoring"
        );

        // Verify colors were written to storage
        assert_eq!(
            core.get_domain_color("entry.com"),
            Some(DomainColor::Normal)
        );
        assert_eq!(core.get_domain_color("transit.com"), Some(DomainColor::Red));
        assert_eq!(core.get_domain_color("exit.com"), Some(DomainColor::Red));
    }
}
