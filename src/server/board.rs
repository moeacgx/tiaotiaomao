//! 发布页：`target_mode` 是发布页，或自动挑可用时全都不可用，访客看到这一页。
//! 站点名取短链名称，每条线路显示可用状态和延迟，不可用的按钮置灰。
//! 移动端优先，不出现横向滚动，不弹任何浏览器原生窗口。

use crate::storage::TargetHealth;

/// Official Tabler icon sprite (same file the admin pages use)
const ICONS: &str = include_str!("../admin/assets/vendor/tabler/tabler-icons-sprite.svg");

/// 发布页上的一条线路
pub struct BoardLine {
    pub target_id: i64,
    pub vpn_warning: bool,
    /// 显示给访客的地址（目标网址的主机名）
    pub host: String,
    /// 完整目标网址，作为按钮的说明
    pub link: String,
    pub status: TargetHealth,
    pub latency_ms: Option<i64>,
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// `42 ms` / `1.2 s` / `—`
fn latency_text(ms: Option<i64>) -> String {
    match ms {
        Some(ms) if ms >= 1000 => format!("{:.1} s", ms as f64 / 1000.0),
        Some(ms) if ms >= 0 => format!("{} ms", ms),
        _ => "—".to_string(),
    }
}

/// 目标网址的主机名，作为线路的短名
pub fn host_of(link: &str) -> String {
    let rest = link
        .strip_prefix("https://")
        .or_else(|| link.strip_prefix("http://"))
        .unwrap_or(link);
    rest.split(['/', '?', '#'])
        .next()
        .unwrap_or(rest)
        .to_string()
}

const STYLE: &str = "\
*{box-sizing:border-box}\
body{margin:0;background:#f4f5f7;color:#1f2328;font:14px/1.55 system-ui,-apple-system,'Segoe UI','PingFang SC','Microsoft YaHei',sans-serif}\
.page{max-width:560px;margin:0 auto;padding:18px 16px 40px}\
.head{background:linear-gradient(180deg,#f8fafc,#fff);border:1px solid #e5e7eb;border-radius:18px 18px 0 0;border-bottom:0;padding:20px 18px 14px}\
.brand{display:flex;align-items:center;gap:11px}\
.logo{width:38px;height:38px;border-radius:12px;background:#2563eb;color:#fff;display:grid;place-items:center;flex:none}\
.logo .icon{width:20px;height:20px}\
.brand b{display:block;font-size:16px;line-height:1.25;word-break:break-word}\
.brand span{display:block;color:#6b7280;font-size:12px}\
.stat{margin-top:13px;display:flex;align-items:center;gap:8px;font-size:12px;color:#6b7280}\
.dot{width:7px;height:7px;border-radius:50%;background:#16a34a;box-shadow:0 0 0 3px #e8f7ee;flex:none}\
.rows{background:#fff;border:1px solid #e5e7eb;border-top:0;border-radius:0 0 18px 18px;padding:14px;display:flex;flex-direction:column;gap:10px}\
.row{display:flex;align-items:center;gap:11px;padding:12px 13px;border:1px solid #e5e7eb;border-radius:14px;background:#fff;min-width:0}\
.idx{width:30px;height:30px;border-radius:9px;background:#eff4ff;color:#2563eb;display:grid;place-items:center;font-weight:600;font-size:13px;flex:none}\
.meta{min-width:0;flex:1}\
.meta b{display:block;font-size:14px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}\
.meta small{display:block;color:#6b7280;font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}\
.pill{font-size:11px;padding:2px 8px;border-radius:999px;flex:none}\
.pill.ok{background:#e8f7ee;color:#16a34a}\
.pill.slow{background:#fdf3e3;color:#d97706}\
.pill.off{background:#f3f4f6;color:#9ca3af}\
.pill.vpn{display:inline-block;background:#fff1cb;color:#844400;font-size:12px;margin-top:4px}\
.lat{font-size:11px;color:#6b7280;flex:none;font-variant-numeric:tabular-nums}\
.go{flex:none;border:0;background:#2563eb;color:#fff;border-radius:10px;padding:8px 14px;font-size:13px;font-weight:500;text-decoration:none;display:inline-flex;align-items:center;gap:5px}\
.go .icon{width:14px;height:14px}\
.go.ghost{background:#f3f4f6;color:#9ca3af;pointer-events:none}\
.foot{margin-top:14px;color:#9ca3af;font-size:12px;text-align:center}\
.icon{width:16px;height:16px;fill:none;stroke:currentColor;stroke-width:2;stroke-linecap:round;stroke-linejoin:round}\
.upd{display:inline-flex;align-items:center;gap:4px}\
@media(max-width:380px){.lat{display:none}.pill.vpn{padding:2px 4px;overflow-wrap:anywhere}}";

/// 发布页 HTML
pub fn board_page(site_name: &str, code: &str, lines: &[BoardLine], summary: &str) -> String {
    let mut rows = String::new();
    let usable = lines.iter().filter(|l| l.status.usable()).count();
    for (index, line) in lines.iter().enumerate() {
        let (class, label) = match line.status {
            TargetHealth::Available => ("ok", "可用"),
            TargetHealth::Slow => ("slow", "较慢"),
            TargetHealth::Down => ("off", "不可用"),
            TargetHealth::None => ("off", "未检测"),
        };
        let button = if line.status.usable() {
            format!(
                "<a class=\"go\" href=\"/{code}/t/{id}\"><svg class=\"icon\"><use href=\"#icon-external-link\"/></svg>打开</a>",
                code = escape(code),
                id = line.target_id,
            )
        } else {
            "<span class=\"go ghost\" aria-disabled=\"true\">打开</span>".to_string()
        };
        rows.push_str(&format!(
            "<div class=\"row\"><div class=\"idx\">{index}</div>\
             <div class=\"meta\"><b title=\"{link}\">{host}</b><small title=\"{link}\">{link}</small>{vpn}</div>\
             <span class=\"pill {class}\">{label}</span><span class=\"lat\">{latency}</span>{button}</div>",
            index = index + 1,
            link = escape(&line.link),
            host = escape(&line.host),
            vpn = if line.vpn_warning { r#"<span class="pill vpn">需 VPN 打开</span>"# } else { "" },
            latency = latency_text(line.latency_ms),
        ));
    }
    if rows.is_empty() {
        rows.push_str(
            "<div class=\"row\"><div class=\"meta\"><b>还没有可用的线路</b><small>请稍后再试</small></div></div>",
        );
    }
    format!(
        "<!doctype html>\n<html lang=\"zh-CN\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{title}</title><style>{STYLE}</style></head>\
<body><div style=\"display:none\">{icons}</div><div class=\"page\">\
<div class=\"head\"><div class=\"brand\"><span class=\"logo\"><svg class=\"icon\"><use href=\"#icon-route\"/></svg></span>\
<div><b>{name}</b><span>请选择一条线路打开</span></div></div>\
<div class=\"stat\"><span class=\"dot\"></span><span>{usable} / {total} 条可用{summary}</span></div></div>\
<div class=\"rows\">{rows}</div>\
<div class=\"foot\">所有地址指向同一站点，不可用的线路可以稍后重试</div></div></body></html>",
        title = escape(site_name),
        icons = ICONS,
        name = escape(site_name),
        usable = usable,
        total = lines.len(),
        summary = escape(summary),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: i64, host: &str, status: TargetHealth, ms: Option<i64>) -> BoardLine {
        BoardLine {
            target_id: id,
            vpn_warning: false,
            host: host.to_string(),
            link: format!("https://{}/", host),
            status,
            latency_ms: ms,
        }
    }

    #[test]
    fn available_lines_link_and_down_lines_do_not() {
        let html = board_page(
            "示例站",
            "abc",
            &[
                line(7, "a.com", TargetHealth::Available, Some(42)),
                line(8, "b.com", TargetHealth::Down, None),
            ],
            "",
        );
        assert!(html.contains("/abc/t/7"));
        assert!(html.contains("42 ms"));
        assert!(html.contains("ghost"));
        assert!(html.contains("1 / 2 条可用"));
    }

    #[test]
    fn latency_is_written_in_seconds_above_one_thousand() {
        assert_eq!(latency_text(Some(42)), "42 ms");
        assert_eq!(latency_text(Some(1200)), "1.2 s");
        assert_eq!(latency_text(None), "—");
    }

    #[test]
    fn names_are_escaped() {
        let html = board_page("<b>x</b>", "abc", &[], "");
        assert!(!html.contains("<b>x</b>"));
        assert!(html.contains("&lt;b&gt;"));
    }
}
