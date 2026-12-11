//! The plugin object: configuration lookup, domain validation, batch add and delete.
//! The add flow lives in `add.rs`. The plugin keeps no per-domain state: everything it writes
//! is reported back in `OperationResult` and persisted by the core.

use super::client::RealHttpClient;
use super::config::CloudflareConfig;
use super::config::ENV_API_TOKEN;
use super::types::{CloudflareError, DeleteOutcome, HttpClient, OperationResult, VerifyError};
use crate::plugins::settings::PluginSettings;

pub struct CloudflarePlugin {
    pub(super) http: Box<dyn HttpClient>,
    config_override: Option<CloudflareConfig>,
    settings: PluginSettings,
}

impl CloudflarePlugin {
    /// Real Cloudflare client, reading the process environment. Configuration is read on every
    /// operation, so creating the plugin needs no variables and does no I/O.
    pub fn new() -> Self {
        Self::with_settings(PluginSettings::new())
    }

    /// Real Cloudflare client. Every operation reads the admin settings first and the
    /// environment variables second, so a saved change is used by the next operation.
    pub fn with_settings(settings: PluginSettings) -> Self {
        Self {
            http: Box::new(RealHttpClient::new()),
            config_override: None,
            settings,
        }
    }

    /// Custom client reading its configuration from `settings` (tests)
    pub fn with_client_and_settings(http: Box<dyn HttpClient>, settings: PluginSettings) -> Self {
        Self {
            http,
            config_override: None,
            settings,
        }
    }

    /// Custom client with a fixed configuration (tests use a mock client)
    pub fn with_client(http: Box<dyn HttpClient>, config: CloudflareConfig) -> Self {
        Self {
            http,
            config_override: Some(config),
            settings: PluginSettings::new(),
        }
    }

    pub(super) fn config(&self) -> Result<CloudflareConfig, CloudflareError> {
        match &self.config_override {
            Some(config) => Ok(config.clone()),
            None => CloudflareConfig::from_lookup(|name| self.settings.lookup(name)),
        }
    }

    pub fn configured(&self) -> bool {
        self.config().is_ok()
    }

    /// Ask Cloudflare whether the configured token is valid (GET /user/tokens/verify). Only the
    /// token is needed, not the rest of the configuration.
    pub fn verify_connection(&self) -> Result<(), VerifyError> {
        let token = match &self.config_override {
            Some(config) => Some(config.api_token.clone()),
            None => self.settings.lookup(ENV_API_TOKEN),
        };
        match token {
            Some(token) => self.http.verify_token(&token),
            None => Err(VerifyError::NoToken),
        }
    }

    /// Add several root domains. Each one is attempted and reported on its own: a failure never
    /// stops or changes the others. `on_progress` sees the progress of every domain.
    pub fn add_domains(
        &self,
        root_domains: &[String],
        on_progress: &mut dyn FnMut(&OperationResult),
    ) -> Vec<OperationResult> {
        let mut results = Vec::with_capacity(root_domains.len());
        for domain in root_domains {
            results.push(self.add_domain(domain, &mut *on_progress));
        }
        results
    }

    /// Delete the `@` and `*` records that were written for a root domain, by the IDs the core
    /// kept in storage. A record that Cloudflare no longer has counts as deleted. Whatever could
    /// not be deleted comes back in `DeleteOutcome` so the core keeps its ID for a retry.
    /// The zone itself and its SSL mode are left alone.
    pub fn delete_domain(
        &self,
        zone_id: &str,
        at_record_id: Option<&str>,
        wildcard_record_id: Option<&str>,
    ) -> DeleteOutcome {
        let mut outcome = DeleteOutcome::default();
        let cfg = match self.config() {
            Ok(cfg) => cfg,
            Err(e) => {
                outcome.at_remaining = at_record_id.map(str::to_string);
                outcome.wildcard_remaining = wildcard_record_id.map(str::to_string);
                outcome.errors.push(e.to_string());
                return outcome;
            }
        };
        let delete = |id: Option<&str>, label: &str, errors: &mut Vec<String>| -> Option<String> {
            let id = id?;
            match self.http.delete_dns_record(zone_id, id, &cfg.api_token) {
                Ok(()) => None,
                Err(e) => {
                    errors.push(format!("{} record {}: {}", label, id, e));
                    Some(id.to_string())
                }
            }
        };
        outcome.at_remaining = delete(at_record_id, "@", &mut outcome.errors);
        outcome.wildcard_remaining = delete(wildcard_record_id, "*", &mut outcome.errors);
        outcome
    }
}

impl Default for CloudflarePlugin {
    fn default() -> Self {
        Self::new()
    }
}

/// Root domains are used as directory names for certificates, so only plain lowercase ASCII
/// labels are accepted (IDNs must be given in punycode).
pub(super) fn validate_root_domain(domain: &str) -> Result<(), CloudflareError> {
    let label_ok = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    if domain.len() <= 253 && domain.contains('.') && domain.split('.').all(label_ok) {
        Ok(())
    } else {
        Err(CloudflareError::InvalidConfig(format!(
            "invalid root domain {:?}: expected lowercase ASCII labels separated by dots (punycode for IDNs)",
            domain
        )))
    }
}
