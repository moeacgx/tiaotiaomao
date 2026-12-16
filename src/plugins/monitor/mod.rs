mod cloudflare_ranges;
mod types;
#[cfg(test)]
pub mod vendor;
#[cfg(not(test))]
mod vendor;

pub(crate) use cloudflare_ranges::is_cloudflare_ip;
pub use types::{DomainColor, ProvinceResult};
use vendor::MonitorVendor;

use std::collections::HashMap;
use std::sync::Arc;

use super::settings::PluginSettings;

pub const ENV_BOCE_API_KEY: &str = "BOCE_API_KEY";

/// Monitor plugin reports domain color and reason
/// Does not decide whether a domain can participate in extraction
#[allow(dead_code)] // Public API, used in tests
pub struct MonitorPlugin {
    vendor: Box<dyn MonitorVendor>,
}

impl MonitorPlugin {
    /// Create monitor plugin with the given vendor implementation
    pub fn with_vendor(vendor: Box<dyn MonitorVendor>) -> Self {
        Self { vendor }
    }

    /// Create monitor plugin with default vendor. The API key is read at every call: the
    /// admin setting first, then the environment variable `BOCE_API_KEY`.
    pub fn new() -> Self {
        Self::with_settings(PluginSettings::new())
    }

    /// The real vendor, reading its key from the given settings
    pub fn with_settings(settings: PluginSettings) -> Self {
        let key = Arc::new(move || settings.lookup(ENV_BOCE_API_KEY));
        Self::with_vendor(Box::new(vendor::BoceVendor::new(key)))
    }

    /// Check a root domain and return (color, reason)
    /// Returns error if check fails (timeout, API error, etc.)
    /// Caller should log error and not update domain status on error
    #[allow(dead_code)] // Public API, used in tests
    pub fn check_domain(&self, root_domain: &str) -> Result<(DomainColor, String), String> {
        match self.vendor.check_domain(root_domain) {
            Ok(provinces) => {
                let (color, reason) = calculate_domain_status(provinces);
                Ok((color, reason))
            }
            Err(e) => Err(format!("Monitor check failed: {:?}", e)),
        }
    }

    /// Run monitoring for all domains from the three pools
    /// Takes handler function that receives (root_domain, color, reason) for each successful check
    /// Errors are logged to stderr but don't stop monitoring of other domains
    #[allow(dead_code)] // Public API, will be used in main loop
    pub fn run_monitoring<F>(&self, get_domains: impl Fn() -> Vec<String>, mut handler: F)
    where
        F: FnMut(String, DomainColor, String),
    {
        let domains = get_domains();
        for domain in domains {
            match self.check_domain(&domain) {
                Ok((color, reason)) => {
                    handler(domain, color, reason);
                }
                Err(e) => {
                    eprintln!("Warning: Failed to check domain {}: {}", domain, e);
                }
            }
        }
    }
}

impl Default for MonitorPlugin {
    fn default() -> Self {
        Self::new()
    }
}

/// Calculate domain color and reason from province results
/// Province results come from successfully querying the vendor API
#[allow(dead_code)] // Used in tests
fn calculate_domain_status(provinces: HashMap<String, ProvinceResult>) -> (DomainColor, String) {
    let total = provinces.len();
    if total == 0 {
        // Empty result should not happen in normal flow
        // (vendor returns error if no data, not empty HashMap)
        return (DomainColor::Normal, "没有检测到任何省份".to_string());
    }

    let mut failed_provinces = Vec::new();

    for (province, result) in &provinces {
        let is_failed = match result {
            ProvinceResult::Unavailable { failed_ratio } => {
                // More than half nodes failed
                *failed_ratio > 0.5
            }
            ProvinceResult::ResolvedToNonCloudflare { ip } => {
                // Resolved to non-Cloudflare address
                !is_cloudflare_ip(ip)
            }
            ProvinceResult::Available => false,
        };

        if is_failed {
            failed_provinces.push(province.clone());
        }
    }

    let failed_count = failed_provinces.len();
    let failed_ratio = failed_count as f64 / total as f64;

    // Less than 2/3 failed: Normal
    if failed_ratio < 2.0 / 3.0 {
        return (
            DomainColor::Normal,
            format!("{}/{} 个省份可访问", total - failed_count, total),
        );
    }

    // All failed: Red
    if failed_count == total {
        return (
            DomainColor::Red,
            format!(
                "立即处理：所有省份不可访问 ({})",
                failed_provinces.join(", ")
            ),
        );
    }

    // Between 2/3 and all: Yellow
    (
        DomainColor::Yellow,
        format!(
            "建议处理：{}/{} 省份不可访问 ({})",
            failed_count,
            total,
            failed_provinces.join(", ")
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vendor::MockVendor;

    #[test]
    fn test_all_available_is_normal() {
        let mut mock = MockVendor::new();
        mock.set_result(
            "example.com",
            Ok(vec![
                ("Beijing".to_string(), ProvinceResult::Available),
                ("Shanghai".to_string(), ProvinceResult::Available),
                ("Guangdong".to_string(), ProvinceResult::Available),
            ]
            .into_iter()
            .collect()),
        );

        let plugin = MonitorPlugin::with_vendor(Box::new(mock));
        let result = plugin.check_domain("example.com").unwrap();

        assert_eq!(result.0, DomainColor::Normal);
        assert!(result.1.contains("3/3"));
    }

    #[test]
    fn test_all_failed_is_red() {
        let mut mock = MockVendor::new();
        mock.set_result(
            "bad.com",
            Ok(vec![
                (
                    "Beijing".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                (
                    "Shanghai".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.8 },
                ),
                (
                    "Guangdong".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 1.0 },
                ),
            ]
            .into_iter()
            .collect()),
        );

        let plugin = MonitorPlugin::with_vendor(Box::new(mock));
        let result = plugin.check_domain("bad.com").unwrap();

        assert_eq!(result.0, DomainColor::Red);
        assert!(result.1.contains("立即处理"));
        assert!(result.1.contains("所有省份不可访问"));
    }

    #[test]
    fn test_two_thirds_failed_is_yellow() {
        let mut mock = MockVendor::new();
        mock.set_result(
            "partial.com",
            Ok(vec![
                (
                    "Beijing".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                (
                    "Shanghai".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.7 },
                ),
                ("Guangdong".to_string(), ProvinceResult::Available),
            ]
            .into_iter()
            .collect()),
        );

        let plugin = MonitorPlugin::with_vendor(Box::new(mock));
        let result = plugin.check_domain("partial.com").unwrap();

        assert_eq!(result.0, DomainColor::Yellow);
        assert!(result.1.contains("建议处理"));
        assert!(result.1.contains("2/3"));
    }

    #[test]
    fn test_exactly_two_thirds_boundary() {
        let mut mock = MockVendor::new();
        // 6 provinces, 4 failed = exactly 2/3
        mock.set_result(
            "boundary.com",
            Ok(vec![
                (
                    "P1".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                (
                    "P2".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                (
                    "P3".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                (
                    "P4".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                ("P5".to_string(), ProvinceResult::Available),
                ("P6".to_string(), ProvinceResult::Available),
            ]
            .into_iter()
            .collect()),
        );

        let plugin = MonitorPlugin::with_vendor(Box::new(mock));
        let result = plugin.check_domain("boundary.com").unwrap();

        assert_eq!(result.0, DomainColor::Yellow);
        assert!(result.1.contains("建议处理"));
    }

    #[test]
    fn test_just_below_two_thirds_is_normal() {
        let mut mock = MockVendor::new();
        // 7 provinces, 4 failed = 4/7 < 2/3
        mock.set_result(
            "below.com",
            Ok(vec![
                (
                    "P1".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                (
                    "P2".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                (
                    "P3".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                (
                    "P4".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.6 },
                ),
                ("P5".to_string(), ProvinceResult::Available),
                ("P6".to_string(), ProvinceResult::Available),
                ("P7".to_string(), ProvinceResult::Available),
            ]
            .into_iter()
            .collect()),
        );

        let plugin = MonitorPlugin::with_vendor(Box::new(mock));
        let result = plugin.check_domain("below.com").unwrap();

        assert_eq!(result.0, DomainColor::Normal);
        assert!(result.1.contains("3/7"));
    }

    #[test]
    fn test_non_cloudflare_ip_counts_as_failed() {
        let mut mock = MockVendor::new();
        mock.set_result(
            "hijacked.com",
            Ok(vec![
                (
                    "Beijing".to_string(),
                    ProvinceResult::ResolvedToNonCloudflare {
                        ip: "1.2.3.4".to_string(),
                    },
                ),
                (
                    "Shanghai".to_string(),
                    ProvinceResult::ResolvedToNonCloudflare {
                        ip: "5.6.7.8".to_string(),
                    },
                ),
                (
                    "Guangdong".to_string(),
                    ProvinceResult::ResolvedToNonCloudflare {
                        ip: "9.10.11.12".to_string(),
                    },
                ),
            ]
            .into_iter()
            .collect()),
        );

        let plugin = MonitorPlugin::with_vendor(Box::new(mock));
        let result = plugin.check_domain("hijacked.com").unwrap();

        assert_eq!(result.0, DomainColor::Red);
        assert!(result.1.contains("立即处理"));
    }

    #[test]
    fn test_cloudflare_ip_is_available() {
        let mut mock = MockVendor::new();
        mock.set_result(
            "good.com",
            Ok(vec![
                (
                    "Beijing".to_string(),
                    ProvinceResult::ResolvedToNonCloudflare {
                        ip: "104.16.1.1".to_string(), // Cloudflare IP
                    },
                ),
                (
                    "Shanghai".to_string(),
                    ProvinceResult::ResolvedToNonCloudflare {
                        ip: "172.64.1.1".to_string(), // Cloudflare IP
                    },
                ),
                ("Guangdong".to_string(), ProvinceResult::Available),
            ]
            .into_iter()
            .collect()),
        );

        let plugin = MonitorPlugin::with_vendor(Box::new(mock));
        let result = plugin.check_domain("good.com").unwrap();

        assert_eq!(result.0, DomainColor::Normal);
    }

    #[test]
    fn test_vendor_error_returns_error() {
        let mut mock = MockVendor::new();
        mock.set_result("error.com", Err(vendor::VendorError::Timeout));

        let plugin = MonitorPlugin::with_vendor(Box::new(mock));
        let result = plugin.check_domain("error.com");

        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Monitor check failed"));
    }

    #[test]
    fn test_run_monitoring_with_multiple_domains() {
        let mut mock = MockVendor::new();

        // Set up mock results for multiple domains
        mock.set_result(
            "good.com",
            Ok(vec![
                ("Beijing".to_string(), ProvinceResult::Available),
                ("Shanghai".to_string(), ProvinceResult::Available),
            ]
            .into_iter()
            .collect()),
        );

        mock.set_result(
            "bad.com",
            Ok(vec![
                (
                    "Beijing".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.8 },
                ),
                (
                    "Shanghai".to_string(),
                    ProvinceResult::Unavailable { failed_ratio: 0.9 },
                ),
            ]
            .into_iter()
            .collect()),
        );

        mock.set_result("timeout.com", Err(vendor::VendorError::Timeout));

        let plugin = MonitorPlugin::with_vendor(Box::new(mock));

        let mut results = Vec::new();
        plugin.run_monitoring(
            || {
                vec![
                    "good.com".to_string(),
                    "bad.com".to_string(),
                    "timeout.com".to_string(),
                ]
            },
            |domain, color, reason| {
                results.push((domain, color, reason));
            },
        );

        // Should have 2 successful results (timeout.com fails and is logged to stderr)
        assert_eq!(results.len(), 2);

        // Check good.com is normal
        assert_eq!(results[0].0, "good.com");
        assert_eq!(results[0].1, DomainColor::Normal);

        // Check bad.com is red
        assert_eq!(results[1].0, "bad.com");
        assert_eq!(results[1].1, DomainColor::Red);
    }
}
