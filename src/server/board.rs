//! 发布页只接收可公开的主机名、状态和本次访问的站内操作。
use super::html::escape_html;
use crate::storage::TargetHealth;

const ICONS: &str = include_str!("../admin/assets/vendor/tabler/tabler-icons-sprite.svg");

pub struct BoardLine {
    pub host: String,
    pub action: String,
    pub vpn_warning: bool,
    pub status: TargetHealth,
    pub latency_ms: Option<i64>,
}

const STYLE: &str = r#"
* { box-sizing:border-box }
body { margin:0; background:#f4f5f7; color:#182433; font:14px/1.5 system-ui,'PingFang SC','Microsoft YaHei',sans-serif }
main { margin:18px auto; width:min(536px, 100% - 24px); background:white; border:1px solid #e0e6ee; border-radius:14px; padding:16px; box-shadow:0 4px 16px rgb(16 35 67 / 4%) }
header,.stat,.health,button { display:flex; align-items:center; gap:7px }
header { justify-content:space-between; flex-wrap:wrap; margin-bottom:14px }
h1 { margin:0; font-size:17px }
.stat,.health { font-size:12px; color:#54657d; font-variant-numeric:tabular-nums }
.stat::before { content:''; width:7px; height:7px; border-radius:50%; background:#19a766; box-shadow:0 0 0 3px #e8f7ee }
.empty::before { background:currentColor; box-shadow:none }
ol { margin:0; padding:0; list-style:none; display:grid; gap:8px }
li { display:grid; align-items:center; grid-template-columns:27px minmax(0,1fr) auto auto; gap:10px; padding:9px 10px; border:1px solid #e0e6ee; border-radius:11px }
.rank { display:grid; place-items:center; min-height:27px; background:#eff4ff; color:#245bd6; font-size:13px; font-weight:600; border-radius:8px }
strong { overflow-wrap:anywhere; line-height:1.35; font-weight:600 }
.health { flex-wrap:wrap }
.pill { background:#f4f7fc; padding:2px 7px; border-radius:20px; font-size:12px }
.ok { color:#107747; background:#e8f7ee }
.slow,.vpn { color:#844400; background:#fff1cb }
.vpn { display:table; margin-top:4px; font-weight:400 }
button { border:0; background:#2563eb; color:white; border-radius:8px; padding:6px 11px; min-height:36px; font:inherit; font-size:13px; cursor:pointer }
button:hover { background:#194cc6 }
button:focus-visible { outline:2px solid #245bd6; outline-offset:3px }
.icon { width:14px; height:14px; fill:none; stroke:currentColor; stroke-width:2; stroke-linecap:round; stroke-linejoin:round }
@media(max-width:530px) {
    main { padding:12px }
    li { grid-template-columns:26px minmax(0,1fr) auto; gap:4px 9px; padding:9px 8px }
    .rank,form { grid-row:1/3 }
    form { grid-column:3 }
    strong,.health { grid-column:2 }
    button { min-height:44px; padding-inline:8px }
}
"#;

pub fn board_page(lines: &[BoardLine]) -> String {
    let mut rows = String::new();
    let usable = lines.iter().filter(|l| l.status.usable()).count();
    for (index, line) in lines.iter().enumerate() {
        let class = match line.status {
            TargetHealth::Available => "ok",
            TargetHealth::Slow => "slow",
            _ => "",
        };
        let latency = line
            .latency_ms
            .map(|ms| format!("{ms} ms"))
            .unwrap_or_default();
        rows.push_str(&format!(
            r##"<li><span class="rank">{rank}</span><strong dir="ltr">{host}{vpn}</strong>
<div class="health"><span class="pill {class}">{label}</span>{latency}</div>
<form method="post" action="{action}"><button type="submit" aria-label="打开 {host}">打开<svg class="icon" aria-hidden="true"><use href="#icon-external-link"/></svg></button></form></li>"##,
            rank = index + 1,
            host = escape_html(&line.host),
            vpn = if line.vpn_warning { r#"<span class="pill vpn">需 VPN 打开</span>"# } else { "" },
            label = line.status.label(),
            action = escape_html(&line.action),
        ));
    }
    format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>选择线路</title><style>{STYLE}</style></head>
<body><div hidden>{ICONS}</div><main><header><h1>请选择一条线路打开</h1>
<span class="stat{empty}">{usable} / {total} 条可用</span></header>
<ol>{rows}</ol></main></body></html>"#,
        empty = if usable == 0 { " empty" } else { "" },
        total = lines.len(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(host: &str, status: TargetHealth, ms: Option<i64>) -> BoardLine {
        BoardLine {
            vpn_warning: false,
            host: host.to_string(),
            action: "/_hop/abc/0/pick/key".into(),
            status,
            latency_ms: ms,
        }
    }

    #[test]
    fn enabled_lines_open_through_the_visit() {
        let html = board_page(&[
            line("a.com", TargetHealth::Available, Some(42)),
            line("b.com", TargetHealth::Down, None),
        ]);
        assert_eq!(html.matches("action=\"/_hop/abc/0/pick/key\"").count(), 2);
        assert!(html.contains("42 ms"));
        assert!(html.contains("不可用"));
        assert!(html.contains("1 / 2 条可用"));
    }

    #[test]
    fn slow_lines_are_usable_and_keep_millisecond_precision() {
        let html = board_page(&[line("a.com", TargetHealth::Slow, Some(1201))]);
        assert!(html.contains("1201 ms"));
        assert!(html.contains("1 / 1 条可用"));
    }

    #[test]
    fn names_are_escaped() {
        let html = board_page(&[line("<b>x</b>", TargetHealth::None, None)]);
        assert!(!html.contains("<b>x</b>"));
        assert!(html.contains("&lt;b&gt;"));
    }
}
