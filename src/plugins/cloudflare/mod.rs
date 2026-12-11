//! Cloudflare plugin: zone, proxied `@` and `*` records, SSL mode flexible and the edge
//! certificate. Behaviour is described in `docs/plugins/cloudflare.md`.
#![allow(dead_code)]

mod add;
mod client;
mod config;
mod plugin;
mod source_ip;
#[cfg(test)]
pub mod testing;
#[cfg(test)]
mod tests;
mod types;

#[allow(unused_imports)]
pub use config::{CloudflareConfig, ENV_ACCOUNT_ID, ENV_API_TOKEN, ENV_SOURCE_IP};
#[allow(unused_imports)]
pub use plugin::CloudflarePlugin;
pub(crate) use source_ip::is_public_unicast;
pub use source_ip::SourceIpDetector;
#[allow(unused_imports)]
pub use types::{
    AddStep, CloudflareError, DeleteOutcome, DnsAndCertStatus, DnsRecord, HttpClient,
    OperationResult, VerifyError, ZoneInfo,
};
