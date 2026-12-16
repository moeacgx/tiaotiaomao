//! 目标网址的可用性检测。
//!
//! 判定写在 `docs/spec.md` 的「目标网址」一节：连接失败、超时、HTTP 4xx/5xx 算不可用；
//! 2xx 可用；3xx 跟随重定向，最终状态码一并记下来。答得慢但仍可用的是「较慢」。
//!
//! 用的是阻塞版 HTTP 客户端，和 Cloudflare 插件同一套。调用方必须放在阻塞线程上
//! （`spawn_blocking`），不要占着 async worker。

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::storage::{TargetHealth, TargetStatusRecord};

/// 连接超时，写死在规格里
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// 整次请求的总超时，写死在规格里
pub const TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
/// 超过这个耗时但仍能打开的线路，发布页标成「较慢」
pub const SLOW_MS: i64 = 1000;

/// 一次检测的结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub status: TargetHealth,
    pub http_status: Option<i32>,
    pub latency_ms: Option<i64>,
    pub error: Option<String>,
}

impl ProbeOutcome {
    fn failed(message: impl Into<String>, latency_ms: Option<i64>) -> Self {
        Self {
            status: TargetHealth::Down,
            http_status: None,
            latency_ms,
            error: Some(message.into()),
        }
    }

    fn into_record(self, candidate_id: i64, checked_at: i64) -> TargetStatusRecord {
        TargetStatusRecord {
            candidate_id,
            status: self.status,
            http_status: self.http_status,
            latency_ms: self.latency_ms,
            checked_at,
            error: self.error,
        }
    }
}

/// 按状态码和耗时判定一条线路
pub fn classify(http_status: i32, latency_ms: i64) -> ProbeOutcome {
    // 4xx / 5xx 肯定算失败；2xx 和 3xx（重定向跟随后的终态）都算可用
    if (400..600).contains(&http_status) {
        return ProbeOutcome {
            status: TargetHealth::Down,
            http_status: Some(http_status),
            latency_ms: Some(latency_ms),
            error: Some(format!("HTTP {}", http_status)),
        };
    }
    let status = if latency_ms >= SLOW_MS {
        TargetHealth::Slow
    } else {
        TargetHealth::Available
    };
    ProbeOutcome {
        status,
        http_status: Some(http_status),
        latency_ms: Some(latency_ms),
        error: None,
    }
}

fn status_from_runtime_error(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "连接超时".to_string()
    } else if err.is_connect() {
        format!("连接失败：{}", err)
    } else if err.is_redirect() {
        format!("重定向过多：{}", err)
    } else {
        format!("请求失败：{}", err)
    }
}

/// 探测一条目标网址。调用方负责放在阻塞线程上。
pub fn probe(link: &str) -> ProbeOutcome {
    let client = match reqwest::blocking::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
        // 跟随重定向，最多 10 跳
        .redirect(reqwest::redirect::Policy::limited(10))
        .user_agent(concat!("tiaotiaomao/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(client) => client,
        Err(e) => return ProbeOutcome::failed(format!("无法创建检测客户端：{}", e), None),
    };
    let started = Instant::now();
    match client.get(link).send() {
        Ok(response) => {
            let latency = started.elapsed().as_millis() as i64;
            classify(response.status().as_u16() as i32, latency)
        }
        Err(e) => {
            let latency = started.elapsed().as_millis() as i64;
            ProbeOutcome::failed(status_from_runtime_error(&e), Some(latency))
        }
    }
}

pub fn probe_candidate(candidate: &crate::storage::Candidate) -> TargetStatusRecord {
    let started = probe_now();
    probe(&candidate.link).into_record(candidate.id, started)
}

pub fn probe_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_codes_decide_health() {
        assert_eq!(classify(200, 42).status, TargetHealth::Available);
        assert_eq!(classify(204, 42).status, TargetHealth::Available);
        // 3xx 跟随重定向后；仍落到 3xx 时算可用，并记下状态码
        let redirect = classify(302, 42);
        assert_eq!(redirect.status, TargetHealth::Available);
        assert_eq!(redirect.http_status, Some(302));
        for code in [400, 404, 500, 502, 503] {
            let outcome = classify(code, 42);
            assert_eq!(outcome.status, TargetHealth::Down, "{}", code);
            assert_eq!(outcome.http_status, Some(code));
            assert!(outcome.error.is_some());
        }
    }

    #[test]
    fn slow_but_open_is_slow() {
        assert_eq!(classify(200, 999).status, TargetHealth::Available);
        assert_eq!(classify(200, SLOW_MS).status, TargetHealth::Slow);
        assert_eq!(classify(200, 12_000).status, TargetHealth::Slow);
        // 失败的判定不受耗时影响
        assert_eq!(classify(404, 20).status, TargetHealth::Down);
    }

    #[test]
    fn dead_host_is_down() {
        // 保留地址，连接会立刻失败，不会真的上网
        let outcome = probe("http://127.0.0.1:1/");
        assert_eq!(outcome.status, TargetHealth::Down);
        assert!(outcome.error.is_some());
    }
}
