use std::net::IpAddr;
use std::time::Duration;

const SOURCE_IP_URL: &str = "https://api64.ipify.org/";
const MAX_RESPONSE_BYTES: usize = 64;

#[derive(Clone)]
pub struct SourceIpDetector {
    url: String,
    timeout: Duration,
}

impl SourceIpDetector {
    pub fn new() -> Self {
        Self {
            url: SOURCE_IP_URL.to_string(),
            timeout: Duration::from_secs(5),
        }
    }

    #[cfg(test)]
    pub fn for_test(url: String, timeout: Duration) -> Self {
        Self { url, timeout }
    }

    pub async fn detect(&self) -> Option<IpAddr> {
        // 独立客户端不继承 Cloudflare 令牌、后台请求头或系统代理凭据。
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(self.timeout)
            .build()
            .ok()?;
        let mut response = client.get(&self.url).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }

        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        let ip = std::str::from_utf8(&body).ok()?.trim().parse().ok()?;
        is_public_unicast(ip).then_some(ip)
    }
}

pub(crate) fn is_public_unicast(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => {
            // 只接受全局单播地址段，并排除协议保留、文档和 6to4 网段。
            match ip.segments() {
                [0x2001, 0..=0x01ff | 0x0db8, ..] | [0x2002, ..] | [0x3fff, 0..=0x0fff, ..] => {
                    false
                }
                [0x2000..=0x3fff, ..] => true,
                _ => false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_ip_detection_accepts_public_origins_and_rejects_special_ranges() {
        for ip in ["8.8.4.4", "100.128.0.1", "2606:4700::1111", "2a00:1450::1"] {
            assert!(is_public_unicast(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "100.127.255.254",
            "127.0.0.1",
            "169.254.1.2",
            "172.31.1.2",
            "192.0.0.1",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.1.2",
            "198.18.1.2",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:8.8.4.4",
            "2001:1::1",
            "2001:db8::1",
            "2002::1",
            "3fff:1::1",
            "fd00::1",
            "fe80::1",
            "ff02::1",
        ] {
            assert!(!is_public_unicast(ip.parse().unwrap()), "{ip}");
        }
    }
}
