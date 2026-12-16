//! Input checks for the admin API. Every message is meant to be shown to the operator, so they
//! are written in Chinese and say which field is wrong.

use crate::storage::{DomainPool, RootDomainRecord};

fn is_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A root domain: lower-case ASCII labels separated by dots, at least two labels.
/// IDNs must be given in punycode, the same rule the Cloudflare plugin applies.
pub fn root_domain(input: &str) -> Result<String, String> {
    let value = input.trim().trim_end_matches('.').to_ascii_lowercase();
    if value.is_empty() {
        return Err("根域名不能为空".to_string());
    }
    if !value.is_ascii() {
        return Err(format!(
            "根域名「{}」含有非 ASCII 字符，国际化域名请填 punycode 形式（xn-- 开头）",
            input.trim()
        ));
    }
    if value.len() > 253 {
        return Err(format!("根域名「{}」太长", value));
    }
    let labels: Vec<&str> = value.split('.').collect();
    if labels.len() < 2 || !labels.iter().all(|l| is_label(l)) {
        return Err(format!(
            "「{}」不是合法的根域名，只能用小写字母、数字和连字符，并用点分隔，例如 example.com",
            value
        ));
    }
    Ok(value)
}

/// An entry prefix: one label
pub fn prefix(input: &str) -> Result<String, String> {
    let value = input.trim().to_ascii_lowercase();
    if value.is_empty() {
        return Err("入口域名必须填写前缀".to_string());
    }
    if !is_label(&value) {
        return Err(format!(
            "前缀「{}」不合法，只能用小写字母、数字和连字符，不能以连字符开头或结尾",
            value
        ));
    }
    Ok(value)
}

/// Build the record of a newly added root domain. New domains are never pooled.
pub fn new_domain_record(
    root: &str,
    pool: &str,
    prefix_value: Option<&str>,
    note: Option<&str>,
) -> Result<RootDomainRecord, String> {
    let pool: DomainPool = pool
        .parse()
        .map_err(|_| "域名池只能是入口、中转或出口".to_string())?;
    let root_domain = root_domain(root)?;
    let prefix = match pool {
        DomainPool::Entry => Some(self::prefix(prefix_value.unwrap_or(""))?),
        // transit and exit roots have no fixed prefix
        _ => None,
    };
    Ok(RootDomainRecord {
        root_domain,
        pool,
        prefix,
        note: clean_note(note)?,
        color: None,
        reason: None,
        pooled: false,
    })
}

pub fn clean_note(note: Option<&str>) -> Result<Option<String>, String> {
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    if let Some(n) = note {
        if n.chars().count() > 500 {
            return Err("备注不能超过 500 个字".to_string());
        }
    }
    Ok(note.map(str::to_string))
}

pub fn name(input: &str, what: &str) -> Result<String, String> {
    let value = input.trim();
    if value.is_empty() {
        return Err(format!("{}不能为空", what));
    }
    if value.chars().count() > 100 {
        return Err(format!("{}不能超过 100 个字", what));
    }
    Ok(value.to_string())
}

/// 先核对原文，防止 URL 解析器自动补斜杠或丢弃空账号。解析结果只用于校验。
pub(crate) fn valid_vpn_purchase_url(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty()
        || authority.contains('@')
        || authority.ends_with(':')
        || value.contains(['\\', '"', '<', '>'])
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(value) else {
        return false;
    };
    url.domain().is_some_and(|domain| {
        domain.len() <= 253 && domain.contains('.') && domain.split('.').all(is_label)
    })
}

/// A target link: http or https with a host
pub fn target_link(input: &str) -> Result<String, String> {
    let value = input.trim();
    if value.is_empty() {
        return Err("目标链接不能为空".to_string());
    }
    if value.len() > 2048 {
        return Err("目标链接太长".to_string());
    }
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("目标链接不能含空格、制表符或换行，请删掉后重试".to_string());
    }
    let rest = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .ok_or_else(|| "目标链接必须以 http:// 或 https:// 开头".to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // user@host: the host is what follows the last @
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => (h, Some(p)),
        _ => (host_port, None),
    };
    if host.is_empty() {
        return Err("目标链接缺少域名，例如 https://example.com".to_string());
    }
    if port.is_some_and(str::is_empty) || port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return Err("目标链接的端口不正确".to_string());
    }
    if !is_complete_host(host) {
        return Err(format!(
            "目标链接的域名「{}」不完整或不合法，需要像 example.com 这样的完整域名",
            host
        ));
    }
    Ok(value.to_string())
}

/// 一个主机名：完整域名（至少两段）、IPv4、IPv6 中括号，或本机调试用的 localhost
fn is_complete_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    if host.starts_with('[') && host.ends_with(']') {
        return host[1..host.len() - 1]
            .parse::<std::net::Ipv6Addr>()
            .is_ok();
    }
    let lower = host.to_ascii_lowercase();
    let labels: Vec<&str> = lower.split('.').collect();
    labels.len() >= 2 && labels.iter().all(|l| is_label(l))
}

/// 主地址保留旧的 IP 和本地调试支持，备用项只收完整域名。
pub fn target_mirrors(link: &str, hosts: &[String], prefix: bool) -> Result<Vec<String>, String> {
    if hosts.is_empty() {
        return Ok(Vec::new());
    }
    let authority = link.split(['/', '?', '#']).nth(2).unwrap_or_default();
    if authority.contains('@') || link.contains(['\\', '"', '<', '>']) {
        return Err("配置域名列表时，原网址不能含登录信息、反斜杠、双引号或尖括号".into());
    }
    let mut seen = std::collections::HashSet::new();
    if let Some(main) = crate::storage::target_host(link) {
        seen.insert(main.to_ascii_lowercase());
    }
    let mut result = Vec::new();
    for (index, raw) in hosts.iter().enumerate() {
        let host = raw.trim().to_ascii_lowercase();
        let invalid = || format!("域名列表第 {} 行请只填完整域名", index + 2);
        if host.ends_with('.') || root_domain(&host).is_err() {
            return Err(invalid());
        }
        let address = crate::storage::with_target_host(link, &host).ok_or_else(invalid)?;
        let parsed = reqwest::Url::parse(&address).map_err(|_| invalid())?;
        if target_link(&address).is_err() || parsed.domain() != Some(host.as_str()) {
            return Err(invalid());
        }
        if prefix && root_domain_target(&address).is_none() {
            return Err(format!(
                "域名列表第 {} 行启用了随机二级前缀，只能使用根域名",
                index + 2
            ));
        }
        if seen.insert(host.clone()) {
            result.push(host);
        }
    }
    Ok(result)
}

/// 根域名：`example.com` 这种只有两段的地址，且没有端口、路径、查询和锚点。
/// 「随机二级前缀」只能加在这种地址前面，`a.example.com` 这类子域名加不了。
pub fn root_domain_target(input: &str) -> Option<String> {
    let value = target_link(input).ok()?;
    let rest = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))?;
    let (authority, tail) = match rest.find(['/', '?', '#']) {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if !tail.is_empty() && tail != "/" {
        return None;
    }
    if authority.contains(':') || authority.contains('@') {
        return None;
    }
    let lower = authority.to_ascii_lowercase();
    let labels: Vec<&str> = lower.split('.').collect();
    if labels.len() != 2 || !labels.iter().all(|l| is_label(l)) {
        return None;
    }
    Some(lower)
}

/// 随机二级前缀的长度，3 到 8，默认 5
pub fn prefix_length(value: Option<i32>) -> Result<i32, String> {
    let length = value.unwrap_or(5);
    if !(3..=8).contains(&length) {
        return Err("二级前缀长度只能是 3 到 8".to_string());
    }
    Ok(length)
}

/// 目标权重，1 到 1000，默认 100
pub fn target_weight(value: Option<i32>) -> Result<i32, String> {
    let weight = value.unwrap_or(100);
    if !(1..=1000).contains(&weight) {
        return Err("权重只能是 1 到 1000 的整数".to_string());
    }
    Ok(weight)
}

pub fn transit_layers(value: Option<i32>) -> Result<i32, String> {
    let layers = value.unwrap_or(2);
    if layers < 0 {
        return Err("中转层数不能小于 0".to_string());
    }
    Ok(layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_domains_are_normalised_and_checked() {
        assert_eq!(root_domain(" Example.COM. ").unwrap(), "example.com");
        assert!(root_domain("").is_err());
        assert!(root_domain("localhost").is_err());
        assert!(root_domain("bad_domain.com").is_err());
        assert!(root_domain("-a.com").is_err());
        assert!(root_domain("例子.com").unwrap_err().contains("punycode"));
        assert!(root_domain("a..com").is_err());
    }

    #[test]
    fn entry_needs_a_prefix_other_pools_drop_it() {
        assert!(new_domain_record("a.com", "entry", None, None).is_err());
        let entry = new_domain_record("a.com", "entry", Some("Go"), None).unwrap();
        assert_eq!(entry.prefix.as_deref(), Some("go"));
        let transit = new_domain_record("b.com", "transit", Some("x"), None).unwrap();
        assert_eq!(transit.prefix, None);
        assert!(!transit.pooled);
        assert!(new_domain_record("b.com", "other", None, None).is_err());
    }

    #[test]
    fn links_are_checked() {
        assert!(target_link("https://example.com/a?b=1").is_ok());
        assert!(target_link("ftp://example.com").is_err());
        assert!(target_link("https://").is_err());
        assert!(target_link("https://exa mple.com").is_err());
    }

    #[test]
    fn half_written_links_are_refused() {
        // 缺一条斜杠、缺协议、缺域名、带空格、带非法字符，都不能保存
        assert!(target_link("https:/fafa.com").is_err());
        assert!(target_link("https:///fafa.com").is_err());
        assert!(target_link("fafa.com").is_err());
        assert!(target_link("//fafa.com").is_err());
        assert!(target_link("https://").is_err());
        assert!(target_link("https://exa mple.com").is_err());
        assert!(target_link("https://fafa.com/a b").is_err());
        assert!(target_link("https://fafa..com").is_err());
        assert!(target_link("https://-fafa.com").is_err());
        assert!(target_link("https://fafa.com:12x/").is_err());
        assert!(target_link("https://fafa.com/").is_ok());
        assert!(target_link("http://fafa.com/path?q=1").is_ok());
        assert!(target_link("https://sub.fafa.com/").is_ok());
        assert!(target_link("http://127.0.0.1:8080/").is_ok());
    }

    #[test]
    fn only_bare_root_domains_can_take_a_prefix() {
        assert_eq!(
            root_domain_target("https://a.com").as_deref(),
            Some("a.com")
        );
        assert_eq!(
            root_domain_target("http://a.com/").as_deref(),
            Some("a.com")
        );
        // 子域名、带路径、带端口、带查询都不能加前缀
        assert!(root_domain_target("https://a.example.com/").is_none());
        assert!(root_domain_target("https://a.com/path").is_none());
        assert!(root_domain_target("https://a.com:8080/").is_none());
        assert!(root_domain_target("https://a.com/?q=1").is_none());
        assert!(root_domain_target("https://sub.a.com/").is_none());
    }

    #[test]
    fn prefix_length_and_weight_are_bounded() {
        assert_eq!(prefix_length(None).unwrap(), 5);
        assert_eq!(prefix_length(Some(3)).unwrap(), 3);
        assert_eq!(prefix_length(Some(8)).unwrap(), 8);
        assert!(prefix_length(Some(2)).is_err());
        assert!(prefix_length(Some(9)).is_err());
        assert_eq!(target_weight(None).unwrap(), 100);
        assert!(target_weight(Some(1)).is_ok());
        assert!(target_weight(Some(0)).is_err());
        assert!(target_weight(Some(1001)).is_err());
    }

    #[test]
    fn negative_layers_are_rejected() {
        assert_eq!(transit_layers(None).unwrap(), 2);
        assert_eq!(transit_layers(Some(0)).unwrap(), 0);
        assert!(transit_layers(Some(-1)).is_err());
    }
}
