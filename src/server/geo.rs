//! 本地 DB-IP Country Lite 的 IPv4 / IPv6 地址范围。只保留国家代码 CN 的区间。

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::net::IpAddr;

use flate2::read::MultiGzDecoder;

#[derive(Default)]
pub(super) struct MainlandRanges(Vec<(IpAddr, IpAddr)>);

impl MainlandRanges {
    pub fn from_env() -> Self {
        let Some(path) = crate::env_compat::var("TIAOTIAOMAO_GEOIP_CSV") else {
            return Self::default();
        };
        match Self::load(&path) {
            Some(ranges) => ranges,
            None => {
                tracing::warn!("本地国家地址库无法加载，缺少可信地区信息的访问按未知地区处理");
                Self::default()
            }
        }
    }

    fn load(path: &str) -> Option<Self> {
        let file = File::open(path).ok()?;
        let reader: Box<dyn Read> = if path.ends_with(".gz") {
            Box::new(MultiGzDecoder::new(file))
        } else {
            Box::new(file)
        };
        let mut ranges = Vec::new();
        for line in BufReader::new(reader).lines() {
            let line = line.ok()?;
            let mut fields = line.trim().split(',');
            let start = fields.next()?.parse::<IpAddr>().ok()?;
            let end = fields.next()?.parse::<IpAddr>().ok()?;
            let country = fields.next()?;
            if start.is_ipv4() != end.is_ipv4()
                || start > end
                || country.len() != 2
                || fields.next().is_some()
            {
                return None;
            }
            if country == "CN" {
                ranges.push((start, end));
            }
        }
        ranges.sort_unstable();
        if ranges.is_empty() || ranges.windows(2).any(|pair| pair[0].1 >= pair[1].0) {
            return None;
        }
        Some(Self(ranges))
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let index = self.0.partition_point(|&(_, end)| end < ip);
        self.0.get(index).is_some_and(|&(start, _)| start <= ip)
    }
}
