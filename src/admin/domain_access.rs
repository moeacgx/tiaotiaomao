use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::core::{Core, JumpEngine};
use crate::plugins::{cloudflare::is_public_unicast, DnsAndCertStatus};
use crate::runtime::PLUGIN_CLOUDFLARE;
use crate::server::{domain_check, PublicConfig};
use crate::storage::{DomainPool, RootDomainRecord};

use super::handlers::{ApiJson, AppState, Authed};
use super::plugins::{add_result, CloudflareAddResult};
use super::{validate, AdminError};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Method {
    Manual,
    Cloudflare,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AccessRequest {
    method: Method,
}

#[derive(Serialize)]
pub(super) struct AccessResult {
    pub pooled: bool,
    pub stage: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloudflare: Option<CloudflareAddResult>,
}

#[derive(Debug)]
pub(super) struct CheckError(pub &'static str, pub String);

#[cfg(test)]
type FakeProbe = dyn Fn(&str, &PublicConfig, &str) -> Result<(), CheckError> + Send + Sync;

#[derive(Clone)]
pub(super) struct DomainProbe {
    slots: Arc<Semaphore>,
    #[cfg(test)]
    fake: Option<Arc<FakeProbe>>,
}

impl Default for DomainProbe {
    fn default() -> Self {
        Self {
            slots: Arc::new(Semaphore::new(4)),
            #[cfg(test)]
            fake: None,
        }
    }
}

impl DomainProbe {
    #[cfg(test)]
    pub(super) fn with_fake(mut self, fake: Arc<FakeProbe>) -> Self {
        self.fake = Some(fake);
        self
    }

    async fn verify(
        &self,
        host: &str,
        public: &PublicConfig,
        nonce: &str,
    ) -> Result<(), CheckError> {
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            return fake(host, public, nonce);
        }

        let path = domain_check::path(nonce);
        let url = reqwest::Url::parse(&public.entry_url(host, &path[1..]))
            .map_err(|_| CheckError("config", "公网访问配置无效，请检查协议和端口。".into()))?;
        let port = url
            .port_or_known_default()
            .ok_or_else(|| CheckError("config", "公网访问端口无效。".into()))?;
        // 绝对域名查询，并在建立连接前固定通过检查的全部地址。
        let name = format!("{host}.");
        let resolved = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::lookup_host((name.as_str(), port)),
        )
        .await
        .map_err(|_| CheckError("dns", format!("{host} 的解析查询超时，请稍后重试。")))?
        .map_err(|_| {
            CheckError(
                "dns",
                format!("未获得 {host} 的解析结果，请核对 DNS 记录后重试。"),
            )
        })?;
        let addresses = public_addresses(host, resolved)?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .http1_only()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .resolve_to_addrs(host, &addresses)
            .build()
            .map_err(|_| CheckError("verify", "无法启动公网验证，请稍后重试。".into()))?;
        let scheme = if url.scheme() == "https" {
            "HTTPS"
        } else {
            "HTTP"
        };
        let response = client.head(url).send().await.map_err(|_| {
            if scheme == "HTTPS" {
                CheckError(
                    "https",
                    format!("未收到 {host} 的 HTTPS 响应。请检查公网端口、网络和证书设置后重试。"),
                )
            } else {
                CheckError(
                    "http",
                    format!("未收到 {host} 的 HTTP 响应。请检查公网端口和网络后重试。"),
                )
            }
        })?;
        // HEAD 无正文，HTTP/1 客户端限制响应头缓冲，不读取响应体。
        let proof = domain_check::proof(host, nonce);
        if response.status() != StatusCode::NO_CONTENT
            || response
                .headers()
                .get(domain_check::PROOF_HEADER)
                .is_none_or(|value| value != proof.as_str())
        {
            return Err(CheckError("origin", format!(
                "{host} 已返回 {scheme} 响应（{}），但未能确认回源到当前跳跳猫。请检查反代地址、端口和 Host 转发。",
                response.status().as_u16()
            )));
        }
        Ok(())
    }
}

fn public_addresses(
    host: &str,
    resolved: impl Iterator<Item = SocketAddr>,
) -> Result<Vec<SocketAddr>, CheckError> {
    let mut addresses = Vec::new();
    for address in resolved {
        if !is_public_unicast(address.ip())
            || matches!(address, SocketAddr::V6(ip) if ip.scope_id() != 0)
        {
            return Err(CheckError(
                "dns",
                format!("{host} 的解析包含非公网地址，请检查 DNS 记录。"),
            ));
        }
        if !addresses.contains(&address) {
            addresses.push(address);
            if addresses.len() > 16 {
                return Err(CheckError(
                    "dns",
                    format!("{host} 的解析地址过多，请检查 DNS 记录。"),
                ));
            }
        }
    }
    if addresses.is_empty() {
        return Err(CheckError(
            "dns",
            format!("{host} 没有可验证的公网解析地址。"),
        ));
    }
    Ok(addresses)
}

fn valid_dns_name(host: &str) -> bool {
    validate::root_domain(host).is_ok_and(|name| name == host)
        && reqwest::Url::parse(&format!("https://{host}/"))
            .is_ok_and(|url| url.domain() == Some(host))
}

fn access_host(record: &RootDomainRecord) -> Result<String, AdminError> {
    let prefix = match record.pool {
        DomainPool::Entry => record.prefix.clone().unwrap_or_default(),
        _ => JumpEngine::generate_random_prefix(&mut rand::thread_rng()),
    };
    let host = format!("{prefix}.{}", record.root_domain);
    if !valid_dns_name(&record.root_domain) || !valid_dns_name(&host) {
        return Err(AdminError::InvalidInput(
            "无法验证这个域名，请检查根域名和入口前缀是否构成有效的公网域名。".into(),
        ));
    }
    Ok(host)
}

pub(super) fn cloudflare_available(core: &Core) -> bool {
    core.plugin_enabled(PLUGIN_CLOUDFLARE) && core.plugin_host().cloudflare().configured()
}

pub(super) async fn verify_domain(
    _auth: Authed,
    State(state): State<AppState>,
    Path(root): Path<String>,
    ApiJson(request): ApiJson<AccessRequest>,
) -> Result<Json<AccessResult>, AdminError> {
    Ok(Json(run_access(&state, root, request.method).await?))
}

pub(super) async fn run_access(
    state: &AppState,
    root: String,
    method: Method,
) -> Result<AccessResult, AdminError> {
    let _slot = state
        .domain_probe
        .slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| AdminError::Conflict("正在验证其他域名，请稍后重试。".into()))?;
    let nonce = domain_check::nonce();
    let attempt = nonce.clone();
    let domain = root.clone();
    let (host, cloudflare) = state
        .with_core(move |core| {
            let record = core.storage().get_domain(&domain)?;
            let host = access_host(&record)?;
            if core
                .storage()
                .get_cloudflare_metadata(&domain)?
                .is_some_and(|meta| meta.status == "delete_failed")
            {
                return Err(AdminError::Conflict(
                    "这个域名正在等待删除，请先重试删除。".into(),
                ));
            }
            let mode = match method {
                Method::Manual => "manual",
                Method::Cloudflare if cloudflare_available(core) => "cloudflare",
                Method::Cloudflare => {
                    return Err(AdminError::InvalidInput(
                        "Cloudflare 当前不可用，可以选择手动接入。".into(),
                    ))
                }
            };
            core.storage_mut()
                .begin_domain_access(&domain, mode, &attempt)?;
            let cloudflare = matches!(method, Method::Cloudflare).then(|| {
                let outcome = core.prepare_cloudflare_domain(&domain);
                let prepared =
                    outcome.status == DnsAndCertStatus::Success && outcome.reason.is_none();
                (prepared, add_result(outcome))
            });
            Ok((host, cloudflare))
        })
        .await?;

    let check = match &cloudflare {
        Some((false, result)) => Err(CheckError("cloudflare", result.message.clone())),
        _ => {
            state
                .domain_probe
                .verify(&host, &state.public, &nonce)
                .await
        }
    };
    let pooled = check.is_ok();
    state
        .with_core(move |core| {
            if core
                .storage_mut()
                .finish_domain_access(&root, &nonce, pooled)?
            {
                Ok(())
            } else {
                Err(AdminError::Conflict(
                    "域名接入状态已变更，请刷新页面后查看最新结果。".into(),
                ))
            }
        })
        .await?;
    let (stage, message) = match check {
        Ok(()) => (
            "available",
            format!("{host} 的解析、公网连接和回源验证均已通过。"),
        ),
        Err(CheckError(stage, message)) => (stage, message),
    };
    let mut cloudflare = cloudflare.map(|(_, result)| result);
    if let Some(result) = &mut cloudflare {
        if stage != "cloudflare" {
            result.pooled = pooled;
            result.message = if pooled {
                format!("{message} 已进入域名池")
            } else {
                message.clone()
            };
            if !pooled {
                result.status = "origin_unverified".into();
                result.status_label = "公网验证未通过".into();
            }
        }
    }
    Ok(AccessResult {
        pooled,
        stage,
        message,
        cloudflare,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_access_validates_names_and_rejects_mixed_public_private_dns() {
        for host in [
            "127.0.0.1",
            "127.1",
            "0x7f.0x1",
            "http://a.example",
            "a.example:80",
            "*.a.example",
            "a.example/path",
            "x@a.example",
        ] {
            assert!(!valid_dns_name(host), "{host}");
        }
        assert!(valid_dns_name("go.example.com"));
        let public = "8.8.8.8:443".parse().unwrap();
        assert_eq!(
            public_addresses("go.example.com", [public, public].into_iter()).unwrap(),
            [public]
        );
        for ip in [
            "127.0.0.1:443",
            "[::ffff:8.8.8.8]:443",
            "[fe80::1%2]:443",
            "[2001:db8::1]:443",
        ] {
            let result =
                public_addresses("go.example.com", [public, ip.parse().unwrap()].into_iter());
            assert_eq!(result.unwrap_err().0, "dns", "{ip}");
        }
    }
}
