use crate::plugins::DomainColor;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Domain pool type
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DomainPool {
    Entry,
    Transit,
    Exit,
}

impl fmt::Display for DomainPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DomainPool::Entry => write!(f, "entry"),
            DomainPool::Transit => write!(f, "transit"),
            DomainPool::Exit => write!(f, "exit"),
        }
    }
}

impl FromStr for DomainPool {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "entry" => Ok(DomainPool::Entry),
            "transit" => Ok(DomainPool::Transit),
            "exit" => Ok(DomainPool::Exit),
            _ => Err(()),
        }
    }
}

/// Exit mode for a URL
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(dead_code)] // Public API used in tests
pub enum ExitMode {
    #[default]
    DirectJump,
    Nested,
}

impl fmt::Display for ExitMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExitMode::DirectJump => write!(f, "direct"),
            ExitMode::Nested => write!(f, "nested"),
        }
    }
}

impl FromStr for ExitMode {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "direct" => Ok(ExitMode::DirectJump),
            "nested" => Ok(ExitMode::Nested),
            _ => Err(()),
        }
    }
}

/// Page override setting (three-way)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(dead_code)] // Public API used in tests
pub enum PageOverride {
    #[default]
    FollowGlobal,
    ForceOn,
    ForceOff,
}

impl fmt::Display for PageOverride {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PageOverride::FollowGlobal => write!(f, "follow"),
            PageOverride::ForceOn => write!(f, "on"),
            PageOverride::ForceOff => write!(f, "off"),
        }
    }
}

impl FromStr for PageOverride {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "follow" => Ok(PageOverride::FollowGlobal),
            "on" => Ok(PageOverride::ForceOn),
            "off" => Ok(PageOverride::ForceOff),
            _ => Err(()),
        }
    }
}

/// How a short link picks the target to open (`docs/spec.md`「目标网址」).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TargetMode {
    /// Open the first target, as a short link with one target always did
    #[default]
    Single,
    /// Try the targets in order and open the first one that answers
    Auto,
    /// Never jump: show every line on a board and let the visitor choose
    Board,
}

impl fmt::Display for TargetMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TargetMode::Single => write!(f, "single"),
            TargetMode::Auto => write!(f, "auto"),
            TargetMode::Board => write!(f, "board"),
        }
    }
}

impl FromStr for TargetMode {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "single" => Ok(TargetMode::Single),
            "auto" => Ok(TargetMode::Auto),
            "board" => Ok(TargetMode::Board),
            _ => Err(()),
        }
    }
}

/// How the chosen target is opened (`docs/spec.md`「目标网址」).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OpenMode {
    /// Open the target link as it is
    #[default]
    Direct,
    /// Open it on `<随机前缀>.<这条线路自己的根域名>`
    Prefix,
}

impl fmt::Display for OpenMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenMode::Direct => write!(f, "direct"),
            OpenMode::Prefix => write!(f, "prefix"),
        }
    }
}

impl FromStr for OpenMode {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "direct" => Ok(OpenMode::Direct),
            "prefix" => Ok(OpenMode::Prefix),
            _ => Err(()),
        }
    }
}

/// Root domain record in a pool
#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)] // Public API used in tests
pub struct RootDomainRecord {
    pub root_domain: String,
    pub pool: DomainPool,
    pub prefix: Option<String>, // Only for entry pool
    pub note: Option<String>,
    pub color: Option<DomainColor>, // None if not yet reported
    pub reason: Option<String>,     // None if not yet reported
    pub pooled: bool,               // false = not yet pooled, cannot be drawn
}

/// URL record
#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)] // Public API used in tests
pub struct UrlRecord {
    pub id: Option<i64>,
    pub name: String,
    /// `url_targets` 里排在最前面的那条目标，旧代码路径和导出都读这里
    pub link: String,
    pub note: Option<String>,
    pub entry_domain: String,
    pub transit_layers: i32,                 // default 2, min 0
    pub exit_mode: ExitMode,                 // default DirectJump
    pub transit_page_override: PageOverride, // default FollowGlobal
    pub exit_page_override: PageOverride,    // default FollowGlobal
    pub target_mode: TargetMode,             // default Single
    pub open_mode: OpenMode,                 // default Direct
    pub prefix_length: i32,                  // default 5, 3..=8
}

/// One target of a short link
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[allow(dead_code)] // Public API used in tests
pub struct TargetRecord {
    pub id: i64,
    pub url_id: i64,
    pub link: String,
    /// Larger numbers are tried first; equal weights keep the dragged order
    pub weight: i32,
    pub enabled: bool,
    #[serde(default)]
    pub vpn_required: bool,
    #[serde(default)]
    pub candidates: Vec<Candidate>,
    pub sort_order: i32,
    pub created_at: i64,
}

/// 顺序和地址参与批量预览的校验，定时检测更新不影响预览。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Candidate {
    pub id: i64,
    pub link: String,
    #[serde(skip)]
    pub status: Option<TargetStatusRecord>,
}

/// 服务器检测状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetHealth {
    /// Answers with 2xx, or with a 3xx that the probe recorded as it is
    Available,
    /// Answers, but slowly
    Slow,
    /// Connection failed, timed out, or answered 4xx/5xx
    Down,
    /// Never probed yet
    None,
}

impl TargetHealth {
    pub fn as_str(self) -> &'static str {
        match self {
            TargetHealth::Available => "available",
            TargetHealth::Slow => "slow",
            TargetHealth::Down => "down",
            TargetHealth::None => "unknown",
        }
    }

    /// The Chinese label shown in the admin and on the board page
    pub fn label(self) -> &'static str {
        match self {
            TargetHealth::Available => "可用",
            TargetHealth::Slow => "较慢",
            TargetHealth::Down => "不可用",
            TargetHealth::None => "未检测",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "available" => TargetHealth::Available,
            "slow" => TargetHealth::Slow,
            "down" => TargetHealth::Down,
            _ => TargetHealth::None,
        }
    }

    /// Whether a visit may pick this target
    pub fn usable(self) -> bool {
        matches!(self, TargetHealth::Available | TargetHealth::Slow)
    }
}

impl fmt::Display for TargetHealth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The latest probe result of one target
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[allow(dead_code)] // Public API used in tests
pub struct TargetStatusRecord {
    pub candidate_id: i64,
    pub status: TargetHealth,
    pub http_status: Option<i32>,
    pub latency_ms: Option<i64>,
    /// 检测开始时间，Unix 纳秒，用于拒绝同一秒内迟到的结果。
    pub checked_at: i64,
    pub error: Option<String>,
}

/// Category record
#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)] // Public API used in tests
pub struct CategoryRecord {
    pub id: Option<i64>,
    pub name: String,
    pub note: Option<String>,
}

/// Global switches record
#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)] // Public API used in tests
pub struct SwitchesRecord {
    pub dispatch: bool,     // default false
    pub transit_page: bool, // default true
    pub exit_page: bool,    // default true
}

/// Cloudflare metadata for a root domain
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct CloudflareMetadata {
    pub root_domain: String,
    pub zone_id: String,
    pub at_record_id: Option<String>,       // ID of @ DNS record
    pub wildcard_record_id: Option<String>, // ID of * DNS record
    /// SSL mode is flexible and the edge certificate is active (rows from the strict days: the
    /// origin certificate was issued too)
    pub cert_configured: bool,
    pub ns_switched: bool,
    /// Legacy column from the origin certificate days: new rows leave it empty
    pub cert_path: Option<String>,
    /// Legacy column from the origin certificate days: new rows leave it empty
    pub cert_key_path: Option<String>,
    /// Outcome of the last add attempt: in_progress, success, dns_failed, ssl_failed,
    /// ns_not_switched, config_error, delete_failed (or unknown for rows from older versions).
    /// `cert_failed` is the old name of `ssl_failed` and may still be stored.
    pub status: String,
    /// Step the last attempt stopped at (e.g. "* record")
    pub failed_step: Option<String>,
    /// Reason of the last failure or pending state
    pub last_error: Option<String>,
    /// Cloudflare name servers to switch to while the zone is pending
    pub ns_records: Vec<String>,
    /// The SSL mode Cloudflare confirmed ("flexible"). Empty for rows from the strict days.
    pub ssl_mode: Option<String>,
}
