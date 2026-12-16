//! HTML the visitor sees: the 0.5 second transit and exit pages, the nested exit page and
//! the error pages. All text is Chinese. Nothing here decides where a visit goes.

/// How long a stay page is shown before it moves on, in milliseconds (fixed by the spec)
pub const STAY_MS: u64 = 500;

pub fn escape_html(text: &str) -> String {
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

/// A JavaScript string literal that is safe inside a `<script>` element
fn js_string(text: &str) -> String {
    serde_json::to_string(text)
        .unwrap_or_else(|_| "\"\"".to_string())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// Only web links are followed or embedded. Anything else (`javascript:`, `data:`, ...) is refused.
pub fn is_web_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")) && !url.contains(['\r', '\n'])
}

const STYLE: &str = "body{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;\
background:#f4f6fa;color:#1f2937;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI','PingFang SC','Microsoft YaHei',sans-serif}\
main{text-align:center;padding:2rem}h1{font-size:1.4rem;margin:1rem 0 .5rem}p{margin:.4rem 0;color:#4b5563}\
a{color:#2563eb}.spin{width:2.2rem;height:2.2rem;margin:0 auto;border:.25rem solid #d1d5db;border-top-color:#2563eb;\
border-radius:50%;animation:s .8s linear infinite}@keyframes s{to{transform:rotate(360deg)}}";

fn shell(title: &str, body: &str, script: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"zh-CN\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{title}</title><style>{STYLE}</style></head><body>{body}{script}</body></html>",
        title = escape_html(title),
    )
}

/// 购买链接独立打开，确认表单只提交当前访问的相对路径。
pub fn vpn_warning(
    domain: &str,
    action: &str,
    board_url: Option<&str>,
    purchase_url: Option<&str>,
) -> String {
    let purchase = purchase_url
        .map(|url| {
            format!(
                r#"<a class="purchase" href="{}" target="_blank" rel="noopener noreferrer" aria-label="获取 VPN（新标签页打开）">获取 VPN <span aria-hidden="true">↗</span></a>"#,
                escape_html(url)
            )
        })
        .unwrap_or_default();
    let back = board_url
        .map(|url| format!(r#"<p><a href="{}">返回选线路</a></p>"#, escape_html(url)))
        .unwrap_or_default();
    let body = format!(
        r#"<style>
main{{min-width:0;max-width:26rem;overflow-wrap:anywhere;line-height:1.6}}
.notice{{display:inline-grid;place-items:center;width:2.5rem;height:2.5rem;border-radius:50%;background:#fff0ce;color:#854800;font-size:1.5rem;font-weight:700}}
.actions{{display:flex;flex-wrap:wrap;justify-content:center;gap:10px;margin:1rem 0 .5rem}}
.purchase,.purchase + form{{flex:1 1 140px}}
button,.purchase{{box-sizing:border-box;display:block;min-height:44px;padding:.75rem 1rem;border:1px solid #2563eb;border-radius:10px;font:inherit;font-weight:600;cursor:pointer}}
button{{width:100%;padding-inline:2rem;background:#2563eb;color:#fff}}
.purchase{{background:#fff;color:#1d4ed8;text-decoration:none}}.purchase:hover{{background:#eff6ff}}
@media(max-width:420px){{.purchase,.purchase + form{{flex-basis:100%}}}}
button:hover{{background:#1d4ed8}}button:focus-visible,a:focus-visible{{outline:3px solid #1d4ed8;outline-offset:4px}}
</style><main><span class="notice" aria-hidden="true">!</span><h1>访问前提醒</h1>
<strong dir="ltr">{domain}</strong><p>该站点无国内直连域名，可能需要 VPN 才能访问。</p>
<div class="actions">{purchase}<form method="post" action="{action}"><button type="submit">继续访问</button></form></div>{back}</main>"#,
        domain = escape_html(domain),
        action = escape_html(action),
    );
    shell("访问前提醒", &body, "")
}

/// What a stay page says
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StayKind {
    /// A transit layer
    Transit,
    /// The exit, before jumping to the target or nesting it
    Exit,
}

fn stay_texts(kind: StayKind) -> (&'static str, &'static str) {
    match kind {
        StayKind::Transit => ("正在转接", "请稍候，马上前往下一站。"),
        StayKind::Exit => ("即将到达", "请稍候，正在打开目标页面。"),
    }
}

/// The 0.5 second page: shows a short message, then goes to `next_url`
pub fn stay_page(kind: StayKind, next_url: &str) -> String {
    let (title, hint) = stay_texts(kind);
    let body = format!(
        "<main><div class=\"spin\"></div><h1>{title}</h1><p>{hint}</p>\
<p><a href=\"{href}\">如果没有自动跳转，请点击这里</a></p></main>",
        href = escape_html(next_url),
    );
    let script = format!(
        "<script>setTimeout(function(){{location.replace({url})}},{STAY_MS});</script>",
        url = js_string(next_url),
    );
    shell(title, &body, &script)
}

const FRAME_STYLE: &str =
    "iframe{position:fixed;top:0;left:0;width:100%;height:100%;border:0;background:#fff}";

/// The exit page for nested mode: the target is opened inside this page, on the exit domain.
/// With `stay` the page first shows the short message and puts the target in after 0.5 seconds.
pub fn nested_page(target_url: &str, stay: bool) -> String {
    let src = escape_html(target_url);
    if !stay {
        let body = format!(
            "<style>{FRAME_STYLE}</style><iframe src=\"{src}\" title=\"目标页面\"></iframe>\
<noscript><p><a href=\"{src}\">打开目标页面</a></p></noscript>"
        );
        return shell("目标页面", &body, "");
    }
    let (title, hint) = stay_texts(StayKind::Exit);
    let body = format!(
        "<style>{FRAME_STYLE}iframe[hidden]{{display:none}}</style>\
<main id=\"wait\"><div class=\"spin\"></div><h1>{title}</h1><p>{hint}</p>\
<p><a href=\"{src}\">如果没有自动打开，请点击这里</a></p></main>\
<iframe id=\"frame\" title=\"目标页面\" hidden></iframe>"
    );
    let script = format!(
        "<script>setTimeout(function(){{var f=document.getElementById('frame');\
f.src={url};f.hidden=false;document.getElementById('wait').hidden=true;}},{STAY_MS});</script>",
        url = js_string(target_url),
    );
    shell(title, &body, &script)
}

/// An error page with a Chinese title and explanation
pub fn error_page(title: &str, message: &str) -> String {
    let body = format!(
        "<main><h1>{}</h1><p>{}</p></main>",
        escape_html(title),
        escape_html(message)
    );
    shell(title, &body, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_urls_only() {
        assert!(is_web_url("https://example.com/a?b=1"));
        assert!(is_web_url("HTTP://example.com"));
        assert!(!is_web_url("javascript:alert(1)"));
        assert!(!is_web_url("data:text/html,x"));
        assert!(!is_web_url("//example.com"));
        assert!(!is_web_url("https://example.com/\r\nSet-Cookie: x=1"));
    }

    #[test]
    fn stay_page_is_half_a_second_and_escaped() {
        let page = stay_page(StayKind::Transit, "https://a.com/?x=\"</script><b>");
        assert!(page.contains("},500);"));
        assert!(page.contains("正在转接"));
        assert!(!page.contains("</script><b>"));
        assert!(page.contains("&quot;&lt;/script&gt;"));
        assert_eq!(page.matches("</script>").count(), 1);
    }

    #[test]
    fn nested_page_waits_only_when_asked() {
        let waiting = nested_page("https://t.com/", true);
        assert!(waiting.contains("},500);"));
        assert!(waiting.contains("hidden"));

        let immediate = nested_page("https://t.com/", false);
        assert!(!immediate.contains("setTimeout"));
        assert!(immediate.contains("<iframe src=\"https://t.com/\""));
    }
}
