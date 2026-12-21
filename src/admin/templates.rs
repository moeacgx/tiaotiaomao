//! Server-rendered HTML of the admin pages. All text is Chinese. Every value that comes from
//! the database or the request goes through `esc` before it reaches the page.

use std::collections::HashMap;
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use crate::admin::handlers::{CategoryView, DomainView, UrlView};
use crate::admin::plugins::{CloudflareConfigView, CloudflareDomainView, MonitorJob};
use crate::storage::{MonitorCheck, SwitchesRecord, TargetRow};

// Official Tabler assets (vendor)
pub const TABLER_CSS: &str = include_str!("assets/vendor/tabler/tabler.min.css");
pub const TABLER_JS: &str = include_str!("assets/vendor/tabler/tabler.min.js");
pub const TABLER_ICONS_SPRITE: &str = include_str!("assets/vendor/tabler/tabler-icons-sprite.svg");

// Custom admin assets
pub const ADMIN_CSS: &str = include_str!("assets/admin.css");
pub const ADMIN_JS: &str = include_str!("assets/admin.js");
static ADMIN_JS_HASH: OnceLock<String> = OnceLock::new();
pub const LOGO_PNG: &[u8] = include_bytes!("../../docs/images/tiaotiaomao-logo.png");

// Chart.js 4.4.7 (UMD build, MIT), only loaded by the dashboard page
pub const CHART_JS: &str = include_str!("assets/vendor/chartjs/chart.umd.js");
// 仅短链列表加载二维码编码器，短链地址由浏览器本地编码。
pub const QRCODE_JS: &str = include_str!("assets/vendor/qrcode-generator/qrcode.js");

/// Escape text for HTML content and attribute values
pub fn esc(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

const MENU: [(&str, &str, &str, &str); 11] = [
    ("dashboard", "/admin/dashboard", "概览", "layout-dashboard"),
    ("domains", "/admin/domains", "域名池", "world"),
    ("urls", "/admin/urls", "短链", "link"),
    ("targets", "/admin/targets", "网址状态", "activity"),
    ("categories", "/admin/categories", "分类", "folder"),
    ("stats", "/admin/stats", "浏览统计", "chart-bar"),
    ("switches", "/admin/switches", "全局开关", "toggle-left"),
    ("plugins", "/admin/plugins", "插件管理", "plug"),
    ("monitor", "/admin/monitor", "拨测监测", "radar"),
    (
        "cloudflare",
        "/admin/cloudflare",
        "Cloudflare",
        "brand-cloudflare",
    ),
    ("integrations", "/admin/api-mcp", "API 与 MCP", "key"),
];

/// The page frame: white sidebar + content
pub fn layout(title: &str, active: &str, user: &str, body: &str, update_enabled: bool) -> String {
    layout_with_actions(title, active, user, "", body, update_enabled)
}

/// The same frame with controls under the page heading (the date range and filters of the data
/// page). `actions` is HTML built by the page (already escaped where it holds data). The right
/// side of the heading always holds the account, the version and "检查更新".
pub fn layout_with_actions(
    title: &str,
    active: &str,
    user: &str,
    actions: &str,
    body: &str,
    update_enabled: bool,
) -> String {
    // top right of the page head, next to the account: the version of this build and, unless
    // the built-in update is turned off, a button to look for a newer one
    let update_button = if update_enabled {
        "<button type=\"button\" class=\"head-update\" data-action=\"check-update\" \
         aria-label=\"检查更新\"><svg class=\"icon\"><use href=\"#icon-refresh\"/></svg>\
         <span data-role=\"label\">检查更新</span></button>"
    } else {
        ""
    };
    let account_current = if active == "account" {
        " aria-current=\"page\""
    } else {
        ""
    };
    let mut menu = String::new();
    for (key, href, label, icon) in MENU {
        let active_class = if key == active { " active" } else { "" };
        menu.push_str(&format!(
            "<a class=\"aside-link{}\" href=\"{}\">\
             <svg class=\"icon\"><use href=\"#icon-{}\"/></svg><span>{}</span></a>",
            active_class, href, icon, label
        ));
    }
    format!(
        r##"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>{title} - 跳跳猫 TiaoTiaoMao</title>
<link rel="stylesheet" href="/admin/static/tabler.css">
<link rel="stylesheet" href="/admin/static/admin.css">
</head>
<body data-page="{active}" class="app">
<div style="display:none">{icons_sprite}</div>
<aside class="app-aside">
<div class="aside-head">
<a class="aside-brand" href="/admin/dashboard">
<span class="brand-mark"><img class="brand-logo" src="/admin/static/logo.png" alt=""></span>
<span>跳跳猫<small class="brand-sub">TiaoTiaoMao 后台管理</small></span>
</a>
<button type="button" class="aside-toggle" aria-label="展开/收起菜单" data-action="toggle-aside">
<svg class="icon"><use href="#icon-menu-2"/></svg>
</button>
</div>
<div class="aside-collapse" id="aside-menu">
<nav class="aside-nav">
{menu}
</nav>
<div class="aside-account">
<div class="aside-user">
<span class="aside-avatar" title="{user}"><svg class="icon"><use href="#icon-user-circle"/></svg></span>
<div style="min-width:0;flex:1">
<div class="aside-user-name">{user}</div>
<small class="aside-user-role">管理员</small>
</div>
<a class="btn btn-ghost btn-sm aside-account-link" href="/admin/account"{account_current}>
<svg class="icon" aria-hidden="true"><use href="#icon-settings"/></svg>账号设置
</a>
</div>
<form method="post" action="/admin/logout" style="margin:0">
<button type="submit" class="btn btn-ghost btn-sm w-100">
<svg class="icon"><use href="#icon-logout"/></svg>退出登录
</button>
</form>
</div>
</div>
</aside>
<div class="app-main">
<div class="app-content">
<div class="page-head">
<div class="page-head-main"><h1>{title}</h1>{actions}</div>
<div class="head-tools">
<span class="head-user">当前账号：{user}</span>
<span class="head-version" data-role="app-version" title="当前版本">v{version}</span>
{update_button}
</div>
</div>
{body}
</div>
</div>
<div id="toasts" aria-live="polite" aria-atomic="true"></div>
<script src="/admin/static/tabler.js"></script>
<script src="/admin/static/admin.js?v={script_hash}"></script>
</body>
</html>"##,
        title = esc(title),
        active = esc(active),
        menu = menu,
        user = esc(user),
        account_current = account_current,
        body = body,
        version = crate::update::CURRENT_VERSION,
        update_button = update_button,
        icons_sprite = TABLER_ICONS_SPRITE,
        script_hash = ADMIN_JS_HASH.get_or_init(|| format!("{:x}", Sha256::digest(ADMIN_JS))),
    )
}

pub fn login_page(error: Option<&str>, account_updated: bool) -> String {
    let error_html = match error {
        Some(e) => format!(
            "<div class=\"alert alert-danger\">\
             <svg class=\"icon alert-icon\"><use href=\"#icon-alert-circle\"/></svg>\
             <div class=\"alert-content\">{}</div></div>",
            esc(e)
        ),
        None if account_updated => {
            "<div class=\"alert alert-success\" role=\"status\">账号设置已保存，请重新登录。</div>"
                .to_string()
        }
        None => String::new(),
    };
    format!(
        r##"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>登录 - 跳跳猫 TiaoTiaoMao</title>
<link rel="stylesheet" href="/admin/static/tabler.css">
<link rel="stylesheet" href="/admin/static/admin.css">
</head>
<body data-page="login">
<div style="display:none">{icons_sprite}</div>
<div class="login-page">
<div class="login-card">
<div class="login-brand">
<span class="brand-mark"><img class="brand-logo" src="/admin/static/logo.png" alt=""></span>
<h1 class="login-title">跳跳猫</h1>
<p class="login-subtitle">TiaoTiaoMao 后台管理</p>
</div>
<div class="login-form">
{error}
<form method="post" action="/admin/login" novalidate>
<div class="mb-3">
<label class="form-label">用户名</label>
<input type="text" name="username" class="form-control" placeholder="admin" required autofocus autocomplete="username">
</div>
<div class="mb-3">
<label class="form-label">密码</label>
<input type="password" name="password" class="form-control" placeholder="••••••••" required autocomplete="current-password">
</div>
<button type="submit" class="btn btn-primary">登录</button>
</form>
</div>
</div>
</div>
</body>
</html>"##,
        error = error_html,
        icons_sprite = TABLER_ICONS_SPRITE,
    )
}

pub(super) fn account_body(username: &str) -> String {
    format!(
        r##"<p class="text-secondary mb-3">保存任一修改后，所有设备都需重新登录。</p>
<div class="alert alert-warning" data-account-unavailable role="status">保存功能正在加载。如果按钮持续不可用，请启用 JavaScript 后刷新页面。</div>
<div class="row g-3">
  <div class="col-12 col-lg-6">
    <form class="card" action="/admin/api/account/username" method="post" data-account-form novalidate>
      <div class="card-header"><h2 class="card-title">修改用户名</h2></div>
      <div class="card-body">
        <div class="form-group mb-3">
          <label class="form-label" for="account-username">新用户名</label>
          <input class="form-control" id="account-username" name="username" type="text" value="{username}" autocomplete="username" aria-describedby="account-username-error" required>
          <div class="form-feedback" id="account-username-error" aria-live="polite"></div>
        </div>
        {name_current}
        <div class="alert alert-danger mt-3 mb-0" data-account-error role="alert" tabindex="-1" hidden></div>
      </div>
      <div class="card-footer"><button type="submit" class="btn btn-primary" disabled>保存用户名</button></div>
    </form>
  </div>
  <div class="col-12 col-lg-6">
    <form class="card" action="/admin/api/account/password" method="post" data-account-form novalidate>
      <div class="card-header"><h2 class="card-title">修改密码</h2></div>
      <div class="card-body">
        <input type="text" name="username" value="{username}" autocomplete="username" hidden>
        {pass_current}
        {pass_new}
        {pass_confirm}
        <div class="alert alert-danger mt-3 mb-0" data-account-error role="alert" tabindex="-1" hidden></div>
      </div>
      <div class="card-footer"><button type="submit" class="btn btn-primary" disabled>保存密码</button></div>
    </form>
  </div>
</div>"##,
        username = esc(username),
        name_current = account_password_field(
            "name-current",
            "current_password",
            "当前密码",
            "current-password"
        ),
        pass_current = account_password_field(
            "pass-current",
            "current_password",
            "当前密码",
            "current-password"
        ),
        pass_new = account_password_field("pass-new", "new_password", "新密码", "new-password"),
        pass_confirm = account_password_field(
            "pass-confirm",
            "confirm_password",
            "确认新密码",
            "new-password"
        ),
    )
}

fn account_password_field(id: &str, name: &str, label: &str, autocomplete: &str) -> String {
    format!(
        r#"<div class="form-group mb-3">
          <label class="form-label" for="account-{id}">{label}</label>
          <input class="form-control" id="account-{id}" name="{name}" type="password" autocomplete="{autocomplete}" aria-describedby="account-{id}-error" required>
          <div class="form-feedback" id="account-{id}-error" aria-live="polite"></div>
        </div>"#
    )
}

// ============================================================================
// Small pieces
// ============================================================================

fn pool_label(pool: &str) -> &'static str {
    match pool {
        "entry" => "入口池",
        "transit" => "中转池",
        _ => "出口池",
    }
}

/// 「链路」列：中转层数、出口方式和中转页 / 出口页覆盖都用图标和徽章表示，说明放在 Tabler
/// 的 tooltip 里。整组图标紧凑排成一行，窄屏放不下时自动折行，不会把表格撑宽。
fn chain_cell(url: &UrlView) -> String {
    chain_chips(url, false)
}

/// 窄屏卡片里的链路图标组：同一组图标，但每个图标后面带一个极短的中文说明，
/// 触屏上点一下图标就能看到完整说明（Tabler 的 tooltip，不是浏览器原生弹窗）。
fn chain_card(url: &UrlView) -> String {
    chain_chips(url, true)
}

fn chain_chips(url: &UrlView, labels: bool) -> String {
    let layers = url.transit_layers;
    let layers_title = format!("中转层数：{}", layers);
    let zero = if layers == 0 { " is-zero" } else { "" };
    let layers_label = chip_label(labels, &format!("{} 层", layers));
    let (exit_icon, exit_title, exit_short) = match url.exit_mode.as_str() {
        "nested" => ("app-window", "出口方式：在出口域名上嵌套打开", "嵌套"),
        _ => ("external-link", "出口方式：直接跳到目标链接", "直跳"),
    };
    format!(
        "<div class=\"chain\">\
         <span class=\"chain-chip chain-layers{zero}\"{trigger} data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"{layers_title}\" tabindex=\"0\" aria-label=\"{layers_title}\"><svg class=\"icon\"><use href=\"#icon-stack-2\"/></svg>{layers_label}</span>\
         <span class=\"chain-chip chain-exit\"{trigger} data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"{exit_title}\" tabindex=\"0\" aria-label=\"{exit_title}\"><svg class=\"icon\"><use href=\"#icon-{exit_icon}\"/></svg>{exit_label}</span>\
         {tp}{ep}</div>",
        trigger = if labels {
            " data-bs-trigger=\"hover focus click\""
        } else {
            ""
        },
        exit_label = chip_label(labels, exit_short),
        tp = override_chip("transit", &url.transit_page_override, labels),
        ep = override_chip("exit", &url.exit_page_override, labels),
    )
}

/// 卡片里图标后面的短说明；表格里不显示
fn chip_label(show: bool, text: &str) -> String {
    if show {
        format!("<span class=\"chain-label\">{}</span>", text)
    } else {
        String::new()
    }
}

/// 一个页面覆盖开关的小图标：跟随全局是灰色线框，强制开是主色实心，强制关是灰色线框加斜杠
fn override_chip(kind: &str, value: &str, labels: bool) -> String {
    let (icon, label) = match kind {
        "transit" => ("door-enter", "中转页"),
        _ => ("door-exit", "出口页"),
    };
    let (state, state_label, short) = match value {
        "on" => ("is-on", "强制开", "开"),
        "off" => ("is-off", "强制关", "关"),
        _ => ("is-follow", "跟随全局", "跟随"),
    };
    let title = format!("{}：{}", label, state_label);
    format!(
        "<span class=\"chain-chip chain-toggle {state}\"{trigger} data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"{title}\" tabindex=\"0\" aria-label=\"{title}\"><svg class=\"icon\"><use href=\"#icon-{icon}\"/></svg>{short_label}</span>",
        trigger = if labels {
            " data-bs-trigger=\"hover focus click\""
        } else {
            ""
        },
        short_label = chip_label(labels, short),
    )
}

/// 分类徽章最多显示两个，其余折成「+N」，悬停列出全部
fn category_cell(url: &UrlView) -> String {
    if url.categories.is_empty() {
        return "<span class=\"sub\">未分类</span>".to_string();
    }
    let mut html = String::from("<div class=\"cat-list\">");
    for c in url.categories.iter().take(2) {
        html.push_str(&format!(
            "<a href=\"/admin/categories/{}\" class=\"badge badge-sm bg-teal-lt\">{}</a>",
            c.id,
            esc(&c.name)
        ));
    }
    if url.categories.len() > 2 {
        let all = esc(&url
            .categories
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join("、"));
        html.push_str(&format!(
            "<span class=\"badge badge-sm bg-secondary-lt cat-more\" data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"全部分类：{all}\" tabindex=\"0\" aria-label=\"全部 {} 个分类：{all}\">+{}</span>",
            url.categories.len(),
            url.categories.len() - 2
        ));
    }
    html.push_str("</div>");
    html
}

fn color_badge(color: Option<&str>) -> String {
    match color {
        Some("normal") => "<span class=\"badge bg-green-lt\">正常</span>".to_string(),
        Some("yellow") => "<span class=\"badge bg-yellow-lt\">黄色</span>".to_string(),
        Some("red") => "<span class=\"badge bg-red-lt\">红色</span>".to_string(),
        _ => "<span class=\"badge bg-secondary-lt\">未检测</span>".to_string(),
    }
}

fn pooled_badge(pooled: bool) -> String {
    if pooled {
        "<span class=\"badge bg-green-lt\">已入池</span>".to_string()
    } else {
        "<span class=\"badge bg-secondary-lt\">未入池</span>".to_string()
    }
}

fn check_icon(ok: bool) -> &'static str {
    if ok {
        "<svg class=\"icon\" style=\"width: 1em; height: 1em; color: #2d8659;\"><use href=\"#icon-check\"/></svg>"
    } else {
        "<svg class=\"icon\" style=\"width: 1em; height: 1em; color: #dc2626;\"><use href=\"#icon-x\"/></svg>"
    }
}

/// A timestamp the page script turns into local time
fn time_cell(ts: Option<i64>) -> String {
    match ts {
        Some(ts) => format!("<time data-ts=\"{}\">—</time>", ts),
        None => "<span class=\"sub\">从未检测</span>".to_string(),
    }
}

fn copy_button(text: &str) -> String {
    format!(
        "<button type=\"button\" class=\"btn btn-sm btn-tint\" data-action=\"copy\" data-text=\"{}\" aria-label=\"复制短链\"><svg class=\"icon\"><use href=\"#icon-copy\"/></svg></button>",
        esc(text)
    )
}

/// 列表、编辑表单和分类详情共用完整短链，只有短链列表提供二维码弹窗。
fn short_link_cell(url: &UrlView, show_qr: bool) -> String {
    let Some(short) = &url.short_url else {
        return "<span class=\"sub\">还没有短码</span>".to_string();
    };
    let mut html = format!(
        "<div class=\"addr-cell\"><a href=\"{0}\" target=\"_blank\" rel=\"noopener noreferrer\" class=\"addr-link\" title=\"{0}\"><code>{0}</code></a>{1}",
        esc(short),
        copy_button(short)
    );
    if show_qr {
        html.push_str(&format!(
            r##"<button type="button" class="btn btn-sm btn-tint" data-action="url-qr" aria-label="查看{}的二维码" aria-haspopup="dialog" aria-controls="url-qr-modal" data-bs-toggle="tooltip" data-bs-trigger="hover" title="查看二维码"><svg class="icon" aria-hidden="true"><use href="#icon-qrcode"/></svg></button>"##,
            esc(&url.name)
        ));
    }
    if !url.entry_pooled {
        html.push_str(
            "<span class=\"addr-flag is-warning\" data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"入口域名未入池，请在域名池完成接入验证\" tabindex=\"0\" aria-label=\"入口域名未入池\"><svg class=\"icon\"><use href=\"#icon-alert-circle\"/></svg></span>",
        );
    }
    if !url.earlier_short_urls.is_empty() {
        let addresses = esc(&url.earlier_short_urls.join("、"));
        html.push_str(&format!(
            "<span class=\"addr-flag\" data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"换入口前发出的地址（仍然有效）：{addresses}\" tabindex=\"0\" aria-label=\"换入口前发出的地址\"><svg class=\"icon\"><use href=\"#icon-arrows-exchange\"/></svg></span>"
        ));
    }
    html.push_str("</div>");
    html
}

fn notice_no_entry() -> String {
    "<div class=\"alert alert-warning\" role=\"alert\"><svg class=\"icon alert-icon\"><use href=\"#icon-alert-circle\"/></svg><div class=\"alert-content\">入口池里还没有域名，短链需要选定一个入口域名。请先到<a href=\"/admin/domains\">域名池</a>添加入口域名。</div></div>".to_string()
}

// ============================================================================
// Domain pools
// ============================================================================

pub fn domains_body(
    domains: &[DomainView],
    cloudflare: bool,
    scheme: &str,
    port: Option<u16>,
) -> String {
    let mut html = String::from(
        r##"<div class="alert alert-info"><svg class="icon alert-icon" aria-hidden="true"><use href="#icon-info-circle"/></svg><div class="alert-content">新域名保存后可在「域名接入」中查看配置指引。验证通过后，域名才可用于跳转。</div></div>
<div class="card">
<div class="card-header"><h3 class="card-title">添加域名</h3></div>
<div class="card-body">
<ul class="nav nav-tabs" role="tablist">
<li class="nav-item"><a class="nav-link active" data-tab="single" role="tab">添加单个</a></li>
<li class="nav-item"><a class="nav-link" data-tab="batch" role="tab">批量粘贴添加</a></li>
</ul>
</div>
<div class="tab-pane active" data-pane="single" role="tabpanel">
<div class="card-body">
<form id="domain-form" novalidate>
<div class="form-grid">
<div class="form-group"><label class="form-label" for="d-pool">域名池<span class="form-required">*</span></label><select id="d-pool" name="pool" class="form-select"><option value="entry">入口池</option><option value="transit">中转池</option><option value="exit">出口池</option></select></div>
<div class="form-group"><label class="form-label" for="d-root">根域名<span class="form-required">*</span></label><input type="text" id="d-root" name="root_domain" class="form-control" placeholder="例如 example.com" autocomplete="off" aria-describedby="d-root-feedback"><div class="form-feedback" id="d-root-feedback"></div></div>
<div class="form-group" data-entry-only style="display: none;"><label class="form-label" for="d-prefix">入口前缀<span class="form-required">*</span></label><input type="text" id="d-prefix" name="prefix" class="form-control" placeholder="例如 go" autocomplete="off" aria-describedby="d-prefix-hint d-prefix-feedback"><div class="form-hint" id="d-prefix-hint">入口地址是「前缀.根域名」，添加后前缀不能改。</div><div class="form-feedback" id="d-prefix-feedback"></div></div>
<div><label class="form-label" for="d-note">备注</label><input type="text" id="d-note" name="note" class="form-control" autocomplete="off"></div>
</div>
<div class="form-actions"><button type="submit" class="btn btn-primary">添加并配置接入</button></div>
<div class="alert alert-danger mt-3" data-domain-add-error role="alert" hidden></div>
</form>
</div>
</div>
<div class="tab-pane" data-pane="batch" role="tabpanel">
<div class="card-body">
<form id="batch-form" novalidate>
<div class="form-grid">
<div class="wide"><label class="form-label" for="b-pool">域名池<span class="form-required">*</span></label><select id="b-pool" name="pool" class="form-select"><option value="entry">入口池</option><option value="transit">中转池</option><option value="exit">出口池</option></select></div>
<div class="wide" data-entry-only style="display: none;"><label class="form-label" for="b-prefix">默认入口前缀</label><input type="text" id="b-prefix" name="prefix" class="form-control" placeholder="例如 go" autocomplete="off"><div class="form-hint">某一行没写前缀时用它。</div></div>
<div class="form-group wide"><label class="form-label" for="b-text">域名列表<span class="form-required">*</span></label><textarea id="b-text" name="text" class="form-control" placeholder="每行一个，例如：&#10;a.example.com&#10;b.example.com&#10;入口池可以写成：根域名 前缀 备注" aria-describedby="b-text-hint b-text-feedback"></textarea><div class="form-hint" id="b-text-hint">每行一个域名。同一行里的根域名、前缀、备注用空格、逗号或制表符分开。每一行单独判断，写错的行不影响其他行。</div><div class="form-feedback" id="b-text-feedback"></div></div>
</div>
<div class="form-actions"><button type="submit" class="btn btn-primary">批量添加</button></div>
<div id="batch-result"></div>
</form>
</div>
</div>
</div>
"##,
    );

    for pool in ["entry", "transit", "exit"] {
        let rows: Vec<&DomainView> = domains.iter().filter(|d| d.pool == pool).collect();
        html.push_str(&format!(
            "<section class=\"card\" id=\"pool-{pool}\" data-pool=\"{pool}\"><div class=\"card-header\"><h3 class=\"card-title\">{label}<span class=\"card-sub\">共 {n} 个，可用 <span data-access-count>{p}</span> 个</span></h3>\
             <div class=\"card-actions\"><button type=\"button\" class=\"btn btn-sm btn-tint-danger\" data-action=\"delete-selected\"><svg class=\"icon\"><use href=\"#icon-trash\"/></svg>删除选中</button></div></div>",
            pool = pool,
            label = pool_label(pool),
            n = rows.len(),
            p = rows.iter().filter(|d| d.pooled).count()
        ));
        if rows.is_empty() {
            html.push_str("<div class=\"card-body\"><div class=\"empty-state\"><div class=\"empty-state-icon\"><svg class=\"icon\"><use href=\"#icon-folder-off\"/></svg></div><div class=\"empty-state-title\">暂无域名</div><div class=\"empty-state-text\">这个池里还没有域名。</div></div></div></section>");
            continue;
        }
        html.push_str("<div class=\"card-body p-0 table-wrap\"><table class=\"table table-hover\"><thead><tr><th style=\"width: 40px;\"><input type=\"checkbox\" data-action=\"select-all\" aria-label=\"全选\" class=\"form-check-input\"></th><th>根域名</th>");
        if pool == "entry" {
            html.push_str("<th>入口地址</th>");
        }
        html.push_str("<th>备注</th><th>接入状态</th><th>监测状态</th><th>上次检测</th><th class=\"nowrap\">操作</th></tr></thead><tbody>");
        for d in rows {
            let entry_cell = if pool == "entry" {
                format!(
                    "<td><code class=\"cell-name\">{}.{}</code></td>",
                    esc(d.prefix.as_deref().unwrap_or("")),
                    esc(&d.root_domain)
                )
            } else {
                String::new()
            };
            let reason = d
                .reason
                .as_deref()
                .map(|r| format!("<span class=\"sub d-block\">{}</span>", esc(r)))
                .unwrap_or_default();
            html.push_str(&format!(
                "<tr data-domain=\"{dom}\" data-prefix=\"{prefix}\" data-pooled=\"{pooled}\" data-note=\"{note_attr}\"><td><input type=\"checkbox\" class=\"row-check form-check-input\" value=\"{dom}\" aria-label=\"选择 {dom}\"></td><td><code class=\"cell-name\">{dom}</code></td>{entry}<td>{note}</td><td><span class=\"badge {access_class}\" data-access-state>{access_status}</span></td><td>{color}{reason}</td><td class=\"nowrap\">{time}</td>\
                 <td><div class=\"cell-actions\"><button type=\"button\" class=\"btn btn-sm btn-tint\" data-action=\"domain-access\" aria-label=\"域名接入 {dom}\">域名接入</button><button type=\"button\" class=\"btn btn-sm btn-tint\" data-action=\"edit-note\" aria-label=\"编辑备注 {dom}\"><svg class=\"icon\"><use href=\"#icon-edit\"/></svg></button><button type=\"button\" class=\"btn btn-sm btn-tint-danger\" data-action=\"delete-domain\" aria-label=\"删除 {dom}\"><svg class=\"icon\"><use href=\"#icon-trash\"/></svg></button></div></td></tr>",
                dom = esc(&d.root_domain),
                prefix = esc(d.prefix.as_deref().unwrap_or("")),
                note_attr = esc(d.note.as_deref().unwrap_or("")),
                entry = entry_cell,
                note = esc(d.note.as_deref().unwrap_or("")),
                pooled = d.pooled,
                access_class = if d.pooled { "bg-green-lt" } else { "bg-secondary-lt" },
                access_status = if d.pooled { "可用" } else { "待验证" },
                color = color_badge(d.color.as_deref()),
                reason = reason,
                time = time_cell(d.last_checked),
            ));
        }
        html.push_str("</tbody></table></div></section>");
    }
    html.push_str(&domain_access_modal(cloudflare, scheme, port));
    html
}

fn domain_access_modal(cloudflare: bool, scheme: &str, port: Option<u16>) -> String {
    let methods = if cloudflare {
        r#"<fieldset class="mb-3"><legend class="form-label">接入方式</legend>
<label class="form-check"><input type="radio" class="form-check-input" name="access_method" value="manual" checked><span class="form-check-label">手动接入</span></label>
<label class="form-check"><input type="radio" class="form-check-input" name="access_method" value="cloudflare"><span class="form-check-label">Cloudflare 自动接入</span></label></fieldset>"#
    } else {
        ""
    };
    let automatic = if cloudflare {
        r#"<p data-access-auto hidden>使用已配置的插件设置代理解析并确认边缘证书，再验证公网连接和回源。源站需将 HTTP 80 端口反代到跳跳猫，并保留原始 Host。</p>"#
    } else {
        ""
    };
    let protocol = if scheme == "http" { "HTTP" } else { "HTTPS" };
    let public_port = port.unwrap_or(if scheme == "http" { 80 } else { 443 });
    let tls = if scheme == "http" {
        ""
    } else {
        "并配置覆盖该主机名的 HTTPS 证书"
    };
    format!(
        r#"<div class="modal modal-blur fade" id="domain-access-modal" tabindex="-1" aria-labelledby="domain-access-title" aria-hidden="true">
<div class="modal-dialog modal-dialog-centered modal-dialog-scrollable" role="document">
<form class="modal-content"><div class="modal-header"><h2 class="modal-title" id="domain-access-title">域名接入</h2><button type="button" class="btn-close" data-bs-dismiss="modal" aria-label="关闭"></button></div>
<div class="modal-body"><p class="d-flex flex-wrap align-items-center gap-2"><span data-access-pool></span><code class="text-break" data-access-host></code><span class="badge" data-access-state></span></p>
{methods}
<div data-access-manual><ol class="ps-3 mb-0">
<li class="mb-2"><strong>设置 DNS 解析</strong><div>在 DNS 服务商添加 <code data-access-host></code> 的 A 或 AAAA 记录，指向服务器公网 IP。</div></li>
<li class="mb-2"><strong>在宝塔或 Nginx 配置反向代理</strong><div>绑定 <code data-access-host></code>，将请求反代到跳跳猫的 HTTP 监听端口（默认 3000）{tls}。Nginx 使用 <code>proxy_set_header Host $host;</code> 保留原始 Host。</div></li>
<li><strong>验证域名</strong><div>通过公网 {protocol} {public_port} 端口检查解析和回源。<span data-access-wildcard hidden>验证会抽取一个随机子域，请让通配解析、反代和证书覆盖随机子域。</span></div></li>
</ol></div>{automatic}
<div class="alert mt-3 mb-0" data-access-feedback role="status" hidden></div></div>
<div class="modal-footer"><button type="button" class="btn" data-bs-dismiss="modal">关闭</button><button type="submit" class="btn btn-primary">验证域名</button></div></form></div></div>"#
    )
}

// ============================================================================
// Short links
// ============================================================================

/// `visits` holds, per short link, the people of today and of the last 7 days.
///
/// 宽屏用表格；窄屏（≤991px）用一张短链一张卡片。两套结构取自同一份数据：表格保持原样，
/// 卡片从上到下逐行左对齐，不依赖表格的列宽。
pub fn urls_body(
    urls: &[UrlView],
    categories: &[CategoryView],
    current: Option<i64>,
    visits: &HashMap<i64, (i64, i64)>,
) -> String {
    let mut options = format!(
        "<option value=\"\"{}>全部分类</option>",
        if current.is_none() { " selected" } else { "" }
    );
    for c in categories {
        options.push_str(&format!(
            "<option value=\"{}\"{}>{}</option>",
            c.id,
            if current == Some(c.id) {
                " selected"
            } else {
                ""
            },
            esc(&c.name)
        ));
    }
    let mut html = format!(
        "<div class=\"page-toolbar urls-toolbar\">\
         <div class=\"urls-toolbar-filters\"><label class=\"page-toolbar-label\" for=\"category-filter\">分类筛选：</label><select id=\"category-filter\" class=\"form-select urls-filter-select\">{}</select>\
         <input type=\"search\" id=\"url-search\" class=\"form-control url-search\" placeholder=\"搜索编号、名称、短码或目标网址\" aria-label=\"搜索短链\" autocomplete=\"off\"></div>\
         <div class=\"urls-toolbar-actions\"><span class=\"page-toolbar-sub\" id=\"url-count\">共 {} 条</span>\
         <button type=\"button\" class=\"btn btn-ghost\" id=\"urls-mode\" aria-pressed=\"false\"><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#icon-circle-check\"/></svg><span>多选</span></button>\
         <a class=\"btn btn-primary\" id=\"urls-create\" href=\"/admin/urls/new\"><svg class=\"icon\"><use href=\"#icon-plus\"/></svg>新建短链</a>\
         <button type=\"button\" class=\"btn btn-primary\" id=\"urls-edit\" hidden disabled>批量编辑</button></div></div>",
        options,
        urls.len()
    );
    html.push_str("<div class=\"card url-list-card\">");
    html.push_str(include_str!("assets/url-batch.html"));
    if urls.is_empty() {
        html.push_str("<div class=\"card-body\"><div id=\"urls-empty\" class=\"empty-state\"><div class=\"empty-state-icon\"><svg class=\"icon\"><use href=\"#icon-link-off\"/></svg></div><div class=\"empty-state-title\">还没有短链</div><div class=\"empty-state-text\">点上面的「新建短链」创建第一条。</div></div></div></div>");
        return html;
    }
    html.push_str("<div class=\"table-wrap urls-wrap\"><table class=\"table table-hover urls-table\"><colgroup><col class=\"col-select\"><col class=\"col-id\"><col class=\"col-name\"><col class=\"col-addr\"><col class=\"col-people\"><col class=\"col-target\"><col class=\"col-chain\"><col class=\"col-cats\"><col class=\"col-actions\"></colgroup><thead><tr><th class=\"td-select\"><span class=\"visually-hidden\">选择</span></th><th>编号</th><th>名称</th><th>最终访问地址</th><th class=\"th-people\" aria-label=\"今日真人 / 近 7 天真人\"><span>今日真人</span><span>近 7 天真人</span></th><th>目标链接</th><th>链路</th><th>分类</th><th class=\"td-actions nowrap\">操作</th></tr></thead><tbody>");
    for u in urls {
        let (today, week) = visits.get(&u.id).copied().unwrap_or((0, 0));
        html.push_str(&url_row(u, today, week));
    }
    html.push_str("</tbody></table></div>");
    // 窄屏卡片：表格在 ≤991px 被隐藏，只显示这一份
    html.push_str("<ul class=\"url-cards\" role=\"list\">");
    for u in urls {
        let (today, week) = visits.get(&u.id).copied().unwrap_or((0, 0));
        html.push_str(&url_card(u, today, week));
    }
    html.push_str("</ul><div id=\"urls-empty\" class=\"empty-state\" role=\"status\" hidden>没有匹配的短链</div></div>");
    html.push_str(include_str!("assets/url-editor.html"));
    html.push_str(include_str!("assets/url-qr.html"));
    html
}

pub(super) fn url_row(u: &UrlView, today: i64, week: i64) -> String {
    let note = u
        .note
        .as_deref()
        .filter(|n| !n.is_empty())
        .map(|n| {
            format!(
                "<div class=\"url-note\" title=\"{}\">{}</div>",
                esc(n),
                esc(n)
            )
        })
        .unwrap_or_default();
    format!(
        "<tr data-id=\"{id}\" data-name=\"{name_attr}\" data-code=\"{code_attr}\" data-entry=\"{entry_attr}\" data-target=\"{target_attr}\">\
         <td class=\"td-select\">{checkbox}</td>\
         <td class=\"td-id\"><span class=\"badge bg-blue-lt\">#{id}</span></td>\
         <td class=\"td-name\"><div class=\"url-name\" title=\"{name_attr}\">{name}</div>{note}</td>\
         <td class=\"td-addr\">{short}</td>\
         <td class=\"td-people\"><span class=\"people-cell\"><span class=\"people-item\"><span class=\"people-label\">今日</span><span class=\"people-num\">{today}</span></span><span class=\"people-sep\">/</span><span class=\"people-item\"><span class=\"people-label\">近 7 天</span><span class=\"people-num\">{week}</span></span></span></td>\
         <td class=\"td-target\"><a class=\"target-link\" href=\"{link}\" target=\"_blank\" rel=\"noopener noreferrer\" title=\"{link}\">{link}</a></td>\
         <td class=\"td-chain\">{chain}</td>\
         <td class=\"td-cats\">{cats}</td>\
         <td class=\"td-actions\"><div class=\"cell-actions\"><a class=\"btn btn-sm btn-tint\" href=\"/admin/urls/{id}/edit\" data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"编辑\" aria-label=\"编辑\"><svg class=\"icon\"><use href=\"#icon-edit\"/></svg></a><button type=\"button\" class=\"btn btn-sm btn-tint-danger\" data-action=\"delete-url\" data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"删除\" aria-label=\"删除\"><svg class=\"icon\"><use href=\"#icon-trash\"/></svg></button></div></td></tr>",
        id = u.id,
        checkbox = url_checkbox(u),
        name_attr = esc(&u.name),
        code_attr = esc(u.short_code.as_deref().unwrap_or("")),
        entry_attr = esc(&u.entry_domain),
        target_attr = esc(&u.link),
        name = esc(&u.name),
        note = note,
        short = short_link_cell(u, true),
        today = today,
        week = week,
        link = esc(&u.link),
        chain = chain_cell(u),
        cats = category_cell(u),
    )
}

fn url_checkbox(url: &UrlView) -> String {
    format!(
        r#"<label class="url-check"><input type="checkbox" class="form-check-input" value="{}" aria-label="选择短链 #{} {}" autocomplete="off"></label>"#,
        url.id,
        url.id,
        esc(&url.name)
    )
}

/// 窄屏下单条短链的卡片：编号和名称同一行，其余字段各占一行，左边线一致。
pub(super) fn url_card(u: &UrlView, today: i64, week: i64) -> String {
    // 没有备注就不生成这一行
    let note = u
        .note
        .as_deref()
        .filter(|n| !n.is_empty())
        .map(|n| {
            format!(
                "<button type=\"button\" class=\"url-card-note\" data-action=\"expand-note\" aria-expanded=\"false\" title=\"{}\" aria-label=\"备注：{}\">{}</button>",
                esc(n),
                esc(n),
                esc(n)
            )
        })
        .unwrap_or_default();
    format!(
        "<li class=\"url-card\" data-id=\"{id}\" data-name=\"{name_attr}\" data-code=\"{code_attr}\" data-entry=\"{entry_attr}\" data-target=\"{target_attr}\">\
         <div class=\"url-card-row url-card-top\">{checkbox}<span class=\"badge bg-blue-lt url-card-id\">#{id}</span><div class=\"url-card-name\" title=\"{name_attr}\">{name}</div>\
         <div class=\"cell-actions url-card-actions\"><a class=\"btn btn-sm btn-tint\" href=\"/admin/urls/{id}/edit\" data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"编辑\" aria-label=\"编辑\"><svg class=\"icon\"><use href=\"#icon-edit\"/></svg></a><button type=\"button\" class=\"btn btn-sm btn-tint-danger\" data-action=\"delete-url\" data-bs-toggle=\"tooltip\" data-bs-placement=\"top\" title=\"删除\" aria-label=\"删除\"><svg class=\"icon\"><use href=\"#icon-trash\"/></svg></button></div></div>\
         {note}\
         <div class=\"url-card-row url-card-addr\">{short}</div>\
         <div class=\"url-card-row url-card-target\"><svg class=\"icon url-card-target-icon\"><use href=\"#icon-link\"/></svg><a class=\"target-link\" href=\"{link}\" target=\"_blank\" rel=\"noopener noreferrer\" title=\"{link}\">{link}</a></div>\
         <div class=\"url-card-row url-card-meta\"><div class=\"url-card-chain\">{chain}</div><div class=\"url-card-people\"><span>今日 <b>{today}</b></span><span class=\"people-sep\">/</span><span>近 7 天 <b>{week}</b></span></div></div>\
         <div class=\"url-card-row url-card-cats\">{cats}</div></li>",
        id = u.id,
        checkbox = url_checkbox(u),
        name_attr = esc(&u.name),
        code_attr = esc(u.short_code.as_deref().unwrap_or("")),
        entry_attr = esc(&u.entry_domain),
        target_attr = esc(&u.link),
        name = esc(&u.name),
        short = short_link_cell(u, true),
        link = esc(&u.link),
        chain = chain_card(u),
        cats = category_cell(u),
    )
}

fn select_options(options: &[(&str, &str)], selected: &str) -> String {
    options
        .iter()
        .map(|(value, label)| {
            format!(
                "<option value=\"{}\"{}>{}</option>",
                value,
                if *value == selected { " selected" } else { "" },
                label
            )
        })
        .collect()
}

/// The create and edit form of a short link. `url` is the link being edited.
pub fn url_form_body(
    url: Option<&UrlView>,
    entries: &[(String, bool)],
    categories: &[CategoryView],
) -> String {
    let mut html = String::new();
    if entries.is_empty() {
        html.push_str(&notice_no_entry());
    }
    let id_attr = url.map(|u| u.id.to_string()).unwrap_or_default();
    let selected_entry = url.map(|u| u.entry_domain.as_str()).unwrap_or("");
    let mut entry_options = String::from("<option value=\"\">请选择入口域名</option>");
    let mut known = false;
    for (host, pooled) in entries {
        known |= host == selected_entry;
        entry_options.push_str(&format!(
            "<option value=\"{h}\"{sel}>{h}{tag}</option>",
            h = esc(host),
            sel = if host == selected_entry {
                " selected"
            } else {
                ""
            },
            tag = if *pooled { "" } else { "（未入池）" }
        ));
    }
    if !selected_entry.is_empty() && !known {
        // the entry domain was deleted from the pool after the link was made
        entry_options.push_str(&format!(
            "<option value=\"{h}\" selected>{h}（已不在入口池）</option>",
            h = esc(selected_entry)
        ));
    }
    let mut category_checks = String::new();
    for c in categories {
        let checked = url
            .map(|u| u.categories.iter().any(|x| x.id == c.id))
            .unwrap_or(false);
        category_checks.push_str(&format!(
            "<label class=\"form-check\"><input type=\"checkbox\" class=\"form-check-input\" name=\"categories\" value=\"{}\"{}> <span class=\"form-check-label\">{}</span></label>",
            c.id,
            if checked { " checked" } else { "" },
            esc(&c.name)
        ));
    }
    if category_checks.is_empty() {
        category_checks = "<span class=\"sub\">还没有分类，可以到<a href=\"/admin/categories\">分类</a>页新建。不选分类也可以。</span>".to_string();
    }
    let short_preview = match url {
        Some(u) => short_link_cell(u, false),
        None => "创建后显示：由系统发出短码，地址是「前缀.入口域名/短码」".to_string(),
    };
    let v = |f: fn(&UrlView) -> String| url.map(f).unwrap_or_default();
    let targets_html = targets_block(url);
    html.push_str(&format!(
        r##"<div class="card">
<div class="card-header"><h3 class="card-title">{title}</h3></div>
<div class="card-body">
<form id="url-form" novalidate data-id="{id}">
<div class="form-grid">
<div><label class="form-label">名称<span class="form-required">*</span></label><input type="text" id="u-name" name="name" class="form-control" value="{name}" autocomplete="off"><div class="form-feedback"></div></div>
<div><label class="form-label">备注</label><input type="text" id="u-note" name="note" class="form-control" value="{note}" autocomplete="off"></div>
<div><label class="form-label">入口域名<span class="form-required">*</span></label><select id="u-entry" name="entry_domain" class="form-select">{entry_options}</select><div class="form-hint">短链的对外地址用这个入口，创建后不会被抽取改写。</div><div class="form-feedback"></div></div>
<div class="wide"><label class="form-label">最终访问地址</label><div class="form-preview" id="short-preview">{short_preview}</div><div class="form-hint">短码由系统在创建时随机发出，之后不会变。改入口域名时，会在新入口下再发一个短码，原来发出的地址继续有效。</div></div>
<div><label class="form-label">中转层数</label><input type="number" id="u-layers" name="transit_layers" class="form-control" min="0" step="1" value="{layers}"><div class="form-hint">默认 2，最少 0。0 表示入口之后直接到出口。</div><div class="form-feedback"></div></div>
<div><label class="form-label">出口方式</label><select id="u-exit" name="exit_mode" class="form-select">{exit_options}</select></div>
<div><label class="form-label">中转页面</label><select id="u-tp" name="transit_page_override" class="form-select">{tp_options}</select><div class="form-hint">跟随全局，或这条短链单独强制开、强制关 0.5 秒停留页。</div></div>
<div><label class="form-label">出口页面</label><select id="u-ep" name="exit_page_override" class="form-select">{ep_options}</select></div>
<div class="wide"><label class="form-label">分类</label><div class="form-check-group">{category_checks}</div></div>
</div>
{targets_html}
<div class="form-actions"><button type="submit" class="btn btn-primary"><svg class="icon"><use href="#icon-device-floppy"/></svg>{submit}</button><a class="btn btn-ghost" href="/admin/urls" data-url-cancel><svg class="icon"><use href="#icon-arrow-left"/></svg>取消</a></div>
</form>
</div>
</div>"##,
        title = match url {
            Some(u) => format!("编辑短链<span class=\"badge bg-blue-lt ms-2\">编号 #{}</span>", u.id),
            None => "新建短链".to_string(),
        },
        id = esc(&id_attr),
        name = esc(&v(|u| u.name.clone())),
        note = esc(&v(|u| u.note.clone().unwrap_or_default())),
        short_preview = short_preview,
        layers = url.map(|u| u.transit_layers).unwrap_or(2),
        entry_options = entry_options,
        exit_options = select_options(
            &[("direct", "直接跳到目标链接"), ("nested", "在出口域名上嵌套打开")],
            url.map(|u| u.exit_mode.as_str()).unwrap_or("direct"),
        ),
        tp_options = select_options(
            &[("follow", "跟随全局"), ("on", "强制开"), ("off", "强制关")],
            url.map(|u| u.transit_page_override.as_str()).unwrap_or("follow"),
        ),
        ep_options = select_options(
            &[("follow", "跟随全局"), ("on", "强制开"), ("off", "强制关")],
            url.map(|u| u.exit_page_override.as_str()).unwrap_or("follow"),
        ),
        category_checks = category_checks,
        targets_html = targets_html,
        submit = if url.is_some() { "保存修改" } else { "创建短链" },
    ));
    html
}

/// 「目标网址」区块：多行、排序、权重、启停，以及打开方式和跳转方式
fn targets_block(url: Option<&UrlView>) -> String {
    let mut rows = String::new();
    if let Some(u) = url {
        for target in &u.targets {
            rows.push_str(&target_row_html(
                Some(target.id),
                &target.link,
                &target.mirrors,
                target.weight,
                target.enabled,
                target.vpn_required,
            ));
        }
    }
    if rows.is_empty() {
        rows.push_str(&target_row_html(None, "", &[], 100, true, false));
    }
    let mode = url.map(|u| u.target_mode.as_str()).unwrap_or("single");
    let open_mode = url.map(|u| u.open_mode.as_str()).unwrap_or("direct");
    let prefix_length = url.map(|u| u.prefix_length).unwrap_or(5);
    format!(
        r##"<div class="targets-block" id="targets-block" data-open-mode="{open_mode}">
<div class="targets-head">
<div><div class="targets-title">目标网址</div><div class="form-hint">一条短链可以对应多条目标网址。拖动左侧手柄调整顺序，权重大的先试，停用的线路不会被使用。</div></div>
</div>
<div class="target-rows" id="target-rows">{rows}</div>
<template id="new-target-row">{empty_row}</template>
<button type="button" class="target-add" data-action="target-add"><svg class="icon"><use href="#icon-plus"/></svg>添加网址</button>
<div class="form-grid targets-options">
<div><label class="form-label">打开方式</label><select id="u-target-mode" name="target_mode" class="form-select">{mode_options}</select>
<div class="form-hint">单网址打开首条启用线路的主地址。自动挑可用按权重和域名顺序选择，全部失败时展示发布页。发布页在最后一跳供访客选线。</div></div>
<div><label class="form-label">跳转方式</label><select id="u-open-mode" name="open_mode" class="form-select">{open_options}</select>
<div class="form-hint" id="prefix-hint">随机二级前缀加在被点击线路自己的域名前面：点 a.com 打开 afad.a.com。只有启用的线路都是根域名时才可选。</div>
<div class="form-feedback" id="prefix-blocked"></div></div>
<div id="prefix-length-wrap"><label class="form-label">前缀长度</label><input type="number" id="u-prefix-length" name="prefix_length" class="form-control" min="3" max="8" step="1" value="{prefix_length}"><div class="form-hint">3 到 8 位小写字母，默认 5 位。</div><div class="form-feedback"></div></div>
</div>
</div>"##,
        rows = rows,
        empty_row = target_row_html(None, "", &[], 100, true, false),
        open_mode = esc(open_mode),
        mode_options = select_options(
            &[
                ("single", "单网址"),
                ("auto", "自动挑可用"),
                ("board", "发布页"),
            ],
            mode,
        ),
        open_options = select_options(
            &[("direct", "直接打开"), ("prefix", "随机二级前缀")],
            open_mode
        ),
        prefix_length = prefix_length,
    )
}

/// 一行目标网址。`id` 是已存在目标的编号，新建的行留空。
fn target_row_html(
    id: Option<i64>,
    link: &str,
    mirrors: &[String],
    weight: i32,
    enabled: bool,
    vpn_required: bool,
) -> String {
    let hosts = crate::storage::target_host(link)
        .into_iter()
        .chain(mirrors.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "<div class=\"target-row\"{id_attr}>\
         <button type=\"button\" class=\"target-grip\" draggable=\"true\" aria-label=\"拖动排序\" title=\"拖动排序\"><svg class=\"icon\"><use href=\"#icon-stack-2\"/></svg></button>\
         <div class=\"target-field\"><input type=\"text\" class=\"form-control target-link\" value=\"{link}\" placeholder=\"https://example.com/page\" autocomplete=\"off\" spellcheck=\"false\">\
         <details class=\"target-domains\"><summary><svg class=\"icon\" aria-hidden=\"true\"><use href=\"#icon-chevron-down\"/></svg>同站多域名<span></span></summary>\
         <label class=\"form-label\">域名列表，每行一个，首行为主域名\
         <textarea rows=\"4\" class=\"form-control target-hosts\" autocapitalize=\"none\" spellcheck=\"false\" autocomplete=\"off\">{hosts}</textarea></label>\
         <div class=\"form-hint\">共用原网址的协议、端口、路径、参数和片段。按行排序，保留首行即可清空备用。</div></details>\
         <div class=\"target-feedback\" role=\"alert\"></div></div>\
         <span class=\"target-weight\"><input type=\"number\" class=\"form-control target-weight-input\" min=\"1\" max=\"1000\" step=\"1\" value=\"{weight}\" aria-label=\"权重\" title=\"权重，1 到 1000\"></span>\
         <label class=\"target-toggle\" title=\"启用或停用这条线路\"><input type=\"checkbox\" class=\"target-enabled\"{checked}><span>启用</span></label>\
         <label class=\"target-toggle\" title=\"中国大陆访客打开此线路前显示 VPN 提醒\"><input type=\"checkbox\" class=\"target-vpn-required\"{vpn_checked}><span>需 VPN 打开</span></label>\
         <button type=\"button\" class=\"btn btn-sm btn-tint-danger target-remove\" aria-label=\"删除这条网址\" title=\"删除\"><svg class=\"icon\"><use href=\"#icon-trash\"/></svg></button></div>",
        id_attr = id.map(|v| format!(" data-id=\"{}\"", v)).unwrap_or_default(),
        hosts = esc(&hosts),
        link = esc(link),
        weight = weight,
        checked = if enabled { " checked" } else { "" },
        vpn_checked = if vpn_required { " checked" } else { "" },
    )
}

// ============================================================================
// 网址状态
// ============================================================================

/// 检测结果的可用状态徽章
fn health_badge(status: &str, label: &str) -> String {
    let class = match status {
        "available" => "bg-green-lt",
        "slow" => "bg-yellow-lt",
        "down" => "bg-red-lt",
        _ => "bg-secondary-lt",
    };
    format!("<span class=\"badge {}\">{}</span>", class, esc(label))
}

/// 延迟：不到一秒写毫秒，超过一秒写秒；没测过写「—」
fn latency_cell(ms: Option<i64>) -> String {
    match ms {
        Some(ms) if ms >= 1000 => format!("{:.1} s", ms as f64 / 1000.0),
        Some(ms) => format!("{} ms", ms),
        None => "—".to_string(),
    }
}

/// `网址状态` 页：列出所有目标网址的检测结果，失败项高亮，可按状态筛选、手动重测
pub fn targets_body(rows: &[TargetRow], status_filter: Option<&str>) -> String {
    let filter = status_filter.unwrap_or("");
    let mut options = String::new();
    for (value, label) in [
        ("", "全部状态"),
        ("available", "可用"),
        ("slow", "较慢"),
        ("down", "不可用"),
        ("unknown", "未检测"),
    ] {
        options.push_str(&format!(
            "<option value=\"{}\"{}>{}</option>",
            value,
            if value == filter { " selected" } else { "" },
            label
        ));
    }
    let shown: Vec<&TargetRow> = rows
        .iter()
        .filter(|row| {
            let status = row
                .status
                .as_ref()
                .map(|s| s.status.as_str())
                .unwrap_or("unknown");
            filter.is_empty() || status == filter
        })
        .collect();
    let down = rows
        .iter()
        .filter(|r| {
            r.status
                .as_ref()
                .map(|s| s.status == crate::storage::TargetHealth::Down)
                .unwrap_or(false)
        })
        .count();

    let mut html = format!(
        "<div class=\"page-toolbar targets-toolbar\"><div class=\"targets-toolbar-filters\">\
         <label class=\"page-toolbar-label\" for=\"target-status-filter\">状态筛选：</label>\
         <select id=\"target-status-filter\" class=\"form-select urls-filter-select\">{options}</select></div>\
         <div class=\"urls-toolbar-actions\"><span class=\"page-toolbar-sub\" id=\"target-count\">共 {} 条 · 失败 {}</span>\
         <button type=\"button\" class=\"btn btn-outline-secondary\" data-action=\"target-check-all\"><svg class=\"icon\"><use href=\"#icon-refresh\"/></svg>全部重测</button></div></div>",
        rows.len(),
        down
    );
    html.push_str("<div class=\"card\"><div class=\"card-body p-0\">");
    if rows.is_empty() {
        html.push_str("<div class=\"p-4\"><div class=\"empty-state\"><div class=\"empty-state-icon\"><svg class=\"icon\"><use href=\"#icon-activity\"/></svg></div><div class=\"empty-state-title\">还没有目标网址</div><div class=\"empty-state-text\">到「短链」里给一条短链填上目标网址，这里就会出现检测结果。</div></div></div>");
        html.push_str("</div></div>");
        return html;
    }
    html.push_str("<div class=\"table-wrap\"><table class=\"table table-hover targets-table\"><thead><tr><th>短链</th><th>目标链接</th><th>状态码</th><th>可用状态</th><th>延迟</th><th>最近检测</th><th>失败原因</th><th class=\"nowrap\">操作</th></tr></thead><tbody>");
    for row in &shown {
        let status = row
            .status
            .as_ref()
            .map(|s| s.status)
            .unwrap_or(crate::storage::TargetHealth::None);
        let failing = matches!(status, crate::storage::TargetHealth::Down);
        let http_status = row
            .status
            .as_ref()
            .and_then(|s| s.http_status)
            .map(|c| c.to_string())
            .unwrap_or_else(|| "—".to_string());
        let error = row
            .status
            .as_ref()
            .and_then(|s| s.error.clone())
            .unwrap_or_default();
        html.push_str(&format!(
            "<tr data-id=\"{id}\" class=\"{row_class}\">\
             <td class=\"td-name\"><a class=\"target-url-link\" href=\"/admin/urls/{url_id}/edit\">#{url_id} {name}</a>{off}</td>\
             <td class=\"td-target\"><a class=\"target-link\" href=\"{link}\" target=\"_blank\" rel=\"noopener noreferrer\" title=\"{link}\">{link}</a></td>\
             <td class=\"td-code\">{http_status}</td>\
             <td class=\"td-status\">{badge}</td>\
             <td class=\"td-latency\">{latency}</td>\
             <td class=\"td-time\">{checked}</td>\
             <td class=\"td-error\"><span class=\"target-error\" title=\"{error_attr}\">{error_text}</span></td>\
             <td class=\"td-actions\"><div class=\"cell-actions\"><button type=\"button\" class=\"btn btn-sm btn-tint\" data-action=\"target-check\" data-id=\"{id}\" data-candidate=\"{candidate}\" title=\"重测\" aria-label=\"重测\"><svg class=\"icon\"><use href=\"#icon-refresh\"/></svg></button><a class=\"btn btn-sm btn-tint\" href=\"/admin/urls/{url_id}/edit\" title=\"编辑短链\" aria-label=\"编辑短链\"><svg class=\"icon\"><use href=\"#icon-edit\"/></svg></a></div></td></tr>",
            id = row.target.id,
            candidate = row.candidate_id,
            url_id = row.url_id,
            name = esc(&row.url_name),
            off = if row.target.enabled {
                String::new()
            } else {
                " <span class=\"badge bg-secondary-lt\">已停用</span>".to_string()
            },
            link = esc(&row.target.link),
            http_status = http_status,
            badge = health_badge(status.as_str(), status.label()),
            latency = latency_cell(row.status.as_ref().and_then(|s| s.latency_ms)),
            checked = time_cell(row.status.as_ref().map(|s| s.checked_at / 1_000_000_000)),
            error_attr = esc(&error),
            error_text = if error.is_empty() {
                "—".to_string()
            } else {
                esc(&error)
            },
            row_class = if failing { "row-fail" } else { "" },
        ));
    }
    html.push_str("</tbody></table></div></div></div>");
    html
}

// ============================================================================
// Categories
// ============================================================================

pub fn categories_body(categories: &[CategoryView]) -> String {
    let mut html = String::from(
        r##"<div class="card">
<div class="card-header"><h3 class="card-title">新建分类</h3></div>
<div class="card-body">
<form id="category-form" novalidate>
<div class="form-grid">
<div><label class="form-label">名称<span class="form-required">*</span></label><input type="text" id="c-name" name="name" class="form-control" autocomplete="off"><div class="form-feedback"></div></div>
<div><label class="form-label">备注</label><input type="text" id="c-note" name="note" class="form-control" autocomplete="off"></div>
</div>
<div class="form-actions"><button type="submit" class="btn btn-primary"><svg class="icon"><use href="#icon-plus"/></svg>新建</button></div>
</form>
</div>
</div>
"##,
    );
    html.push_str("<div class=\"card\"><div class=\"card-header\"><h3 class=\"card-title\">全部分类<span class=\"card-sub\">共 ");
    html.push_str(&categories.len().to_string());
    html.push_str(" 个</span></h3></div>");
    if categories.is_empty() {
        html.push_str("<div class=\"card-body\"><div class=\"empty-state\"><div class=\"empty-state-icon\"><svg class=\"icon\"><use href=\"#icon-folder-off\"/></svg></div><div class=\"empty-state-title\">还没有分类</div><div class=\"empty-state-text\">一条短链可以不选分类，也可以同时放进多个分类。</div></div></div></div>");
    } else {
        html.push_str("<div class=\"card-body p-0 table-wrap\"><table class=\"table table-hover\"><thead><tr><th>名称</th><th>备注</th><th>短链数</th><th class=\"nowrap\">操作</th></tr></thead><tbody>");
        for c in categories {
            html.push_str(&format!(
                "<tr data-id=\"{id}\" data-name=\"{name}\" data-note=\"{note}\"><td><a href=\"/admin/categories/{id}\" class=\"link-primary\"><strong>{name}</strong></a></td><td>{note}</td><td>{count}</td>\
                 <td><div class=\"cell-actions\"><a class=\"btn btn-sm btn-tint\" href=\"/admin/categories/{id}\"><svg class=\"icon\"><use href=\"#icon-eye\"/></svg></a><button type=\"button\" class=\"btn btn-sm btn-tint\" data-action=\"edit-category\"><svg class=\"icon\"><use href=\"#icon-edit\"/></svg></button><button type=\"button\" class=\"btn btn-sm btn-tint-danger\" data-action=\"delete-category\"><svg class=\"icon\"><use href=\"#icon-trash\"/></svg></button></div></td></tr>",
                id = c.id,
                name = esc(&c.name),
                note = esc(c.note.as_deref().unwrap_or("")),
                count = c.url_count,
            ));
        }
        html.push_str("</tbody></table></div></div>");
    }
    html.push_str(
        r##"<div class="modal modal-blur fade mh-dialog" id="category-modal" tabindex="-1" role="dialog" aria-modal="true" aria-labelledby="category-modal-title" aria-hidden="true"><div class="modal-dialog modal-dialog-centered" role="document">
<form class="modal-content" id="category-edit-form" novalidate>
<div class="modal-status bg-primary"></div>
<div class="modal-header"><h5 class="modal-title" id="category-modal-title"><span class="dialog-badge dialog-badge-primary"><svg class="icon"><use href="#icon-edit"/></svg></span><span>编辑分类</span></h5><button type="button" class="btn-close" data-bs-dismiss="modal" aria-label="关闭"></button></div>
<div class="modal-body">
<input type="hidden" name="id">
<div class="form-group"><label class="form-label" for="ce-name">名称<span class="form-required">*</span></label><input type="text" id="ce-name" name="name" class="form-control" autocomplete="off"><div class="form-feedback"></div></div>
<div class="form-group mt-3"><label class="form-label" for="ce-note">备注</label><input type="text" id="ce-note" name="note" class="form-control" autocomplete="off"></div>
</div>
<div class="modal-footer"><button type="button" class="btn btn-ghost" data-bs-dismiss="modal">取消</button><button type="submit" class="btn btn-primary"><svg class="icon"><use href="#icon-device-floppy"/></svg>保存</button></div>
</form></div></div>"##,
    );
    html
}

pub fn category_detail_body(category: &CategoryView, urls: &[UrlView]) -> String {
    let mut html = format!(
        "<div class=\"page-toolbar\"><a href=\"/admin/categories\" class=\"btn btn-ghost\"><svg class=\"icon\"><use href=\"#icon-arrow-left\"/></svg>返回分类列表</a></div>\
         <div class=\"card\"><div class=\"card-header\"><h3 class=\"card-title\">{}<span class=\"card-sub\">共 {} 条短链</span></h3><div class=\"card-actions\"><a class=\"btn btn-sm btn-tint\" href=\"/admin/urls?category={}\">在短链页管理</a></div></div>",
        esc(&category.name),
        urls.len(),
        category.id
    );
    html.push_str("<div class=\"card-body\">");
    if let Some(note) = &category.note {
        html.push_str(&format!("<p class=\"sub\">{}</p>", esc(note)));
    }
    html.push_str("</div>");
    if urls.is_empty() {
        html.push_str("<div class=\"card-body\"><div class=\"empty-state\"><div class=\"empty-state-icon\"><svg class=\"icon\"><use href=\"#icon-link-off\"/></svg></div><div class=\"empty-state-title\">这个分类里还没有短链</div><div class=\"empty-state-text\">可以在短链的编辑页勾选这个分类。</div></div></div></div>");
        return html;
    }
    html.push_str(&format!(
        "<div class=\"card-body p-0 table-wrap\" data-category=\"{}\"><table class=\"table table-hover\"><thead><tr><th>名称</th><th>最终访问地址</th><th>目标链接</th><th class=\"nowrap\">操作</th></tr></thead><tbody>",
        category.id
    ));
    for u in urls {
        html.push_str(&format!(
            "<tr data-id=\"{id}\" data-name=\"{name}\"><td><strong>{name}</strong></td><td class=\"nowrap\"><code class=\"cell-name\">{short}</code></td><td><a href=\"{link}\" target=\"_blank\" rel=\"noopener noreferrer\" class=\"link-external\">{link_short}</a></td>\
             <td><div class=\"cell-actions\"><a class=\"btn btn-sm btn-tint\" href=\"/admin/urls/{id}/edit\"><svg class=\"icon\"><use href=\"#icon-edit\"/></svg></a><button type=\"button\" class=\"btn btn-sm btn-tint-danger\" data-action=\"remove-from-category\"><svg class=\"icon\"><use href=\"#icon-x\"/></svg></button></div></td></tr>",
            id = u.id,
            name = esc(&u.name),
            short = short_link_cell(u, false),
            link = esc(&u.link),
            link_short = if u.link.len() > 60 { format!("{}...", &u.link[..57]) } else { esc(&u.link) },
        ));
    }
    html.push_str("</tbody></table></div></div>");
    html
}

// ============================================================================
// Switches
// ============================================================================

pub fn switches_body(switches: &SwitchesRecord, purchase_url: &str) -> String {
    let row = |key: &str, title: &str, on: bool, desc: &str| {
        format!(
            "<label class=\"switch-row\">\
             <input type=\"checkbox\" name=\"{key}\" data-switch=\"{key}\" aria-label=\"{title}\" aria-checked=\"{on}\" {checked} style=\"position:absolute;opacity:0;pointer-events:none\">\
             <div class=\"switch-row-text\">\
             <span class=\"switch-row-title\">{title}</span>\
             <span class=\"switch-row-desc\">{desc}</span>\
             </div>\
             <div class=\"switch-row-control\">\
             <span class=\"switch-state\">{state}</span>\
             <label class=\"form-switch\"><input type=\"checkbox\" class=\"form-check-input\" {checked} disabled></label>\
             </div>\
             </label>",
            key = key,
            title = title,
            desc = desc,
            on = on,
            state = if on { "开启" } else { "关闭" },
            checked = if on { "checked" } else { "" },
        )
    };
    format!(
        "<div class=\"card card-body p-0\">{}{}{}</div>\
         <form class=\"card card-body\" id=\"vpn-purchase-form\" novalidate>\
         <label class=\"form-label\" for=\"vpn-purchase-url\">VPN 购买链接（可选）</label>\
         <div class=\"vpn-purchase-controls\">\
         <input class=\"form-control\" id=\"vpn-purchase-url\" type=\"url\" name=\"vpn_purchase_url\" value=\"{purchase}\" placeholder=\"https://\" autocomplete=\"off\" spellcheck=\"false\" aria-describedby=\"vpn-purchase-message\" disabled>\
         <button class=\"btn btn-primary\" type=\"submit\" disabled>保存设置</button>\
         <button class=\"btn btn-ghost\" type=\"button\" disabled>清空</button></div>\
         <output class=\"form-hint\" id=\"vpn-purchase-message\" aria-live=\"polite\">所有 VPN 提醒页共用此链接。清空后保存，即可隐藏「获取 VPN」按钮。</output>\
         </form>\
         <div class=\"alert alert-info\"><svg class=\"icon alert-icon\"><use href=\"#icon-info-circle\"/></svg><div class=\"alert-content\"><strong>说明：</strong>三个开关是全局的，三个域名池共用。切换开关立即生效。监测插件只上报颜色，不会自动拨动调度开关；域名恢复正常后开关也停在你设置的位置。</div></div>",
        row(
            "dispatch",
            "调度开关",
            switches.dispatch,
            "关闭（默认）：黄色和红色域名全部退出抽取。开启：黄色和红色域名继续可以被抽到。正常域名不受影响。已选定的入口和已发出的短链不会被改写。"
        ),
        row(
            "transit_page",
            "中转页面开关",
            switches.transit_page,
            "开启（默认）：每个中转层先显示固定 0.5 秒的页面再继续。关闭：立即跳转。每条短链可以单独强制开或强制关。"
        ),
        row(
            "exit_page",
            "出口页面开关",
            switches.exit_page,
            "开启（默认）：出口先停留 0.5 秒，再跳到目标链接或在出口域名上嵌套。关闭：立即跳转。每条短链可以单独覆盖。"
        ),
        purchase = esc(purchase_url),
    )
}

// ============================================================================
// Monitor plugin
// ============================================================================

pub fn monitor_body(
    key_configured: bool,
    job: &MonitorJob,
    domains: &[DomainView],
    log: &[MonitorCheck],
) -> String {
    let mut html = String::new();
    // the settings summary goes to the bottom: the check button and the results come first
    let config_card = format!(
        "<div class=\"card\"><div class=\"card-header\"><h3 class=\"card-title\">配置</h3></div><div class=\"card-body\"><dl class=\"info-list\">\
         <dt>监测服务</dt><dd>拨测官方接口（HTTP、污染、劫持三项探测）</dd>\
         <dt>接口密钥</dt><dd>{key}　<span class=\"sub\">在页面顶部的「插件设置」里填写，或用环境变量 BOCE_API_KEY；密钥保存后只显示末 4 位</span></dd>\
         <dt>探测范围</dt><dd>三个池里的根域名。前缀跟随根域名的颜色。</dd>\
         <dt>颜色规则</dt><dd>不到三分之二的省打不开：正常；达到三分之二但不是全部：黄色，建议处理；全部打不开：红色，立即处理。</dd>\
         <dt>对调度的影响</dt><dd>只上报颜色和原因，不会拨动调度开关。能不能抽取由<a href=\"/admin/switches\">调度开关</a>决定。</dd></dl></div></div>",
        key = if key_configured {
            "<span class=\"badge bg-success-lt\">已配置</span>"
        } else {
            "<span class=\"badge bg-danger-lt\">未配置</span>"
        },
    );
    // next to the button: without a key there is nothing to run
    let missing_alert = if key_configured {
        ""
    } else {
        "<div class=\"alert alert-warning\"><svg class=\"icon alert-icon\"><use href=\"#icon-alert-triangle\"/></svg><div class=\"alert-content\">还没有配置接口密钥，现在不能检测。请点开页面顶部的「插件设置」填写密钥，保存后马上可以检测，不用重启。</div></div>"
    };

    let running = job.running;
    html.push_str(&format!(
        "<div class=\"card\" id=\"monitor-run\" data-running=\"{running}\" data-configured=\"{configured}\"><div class=\"card-header\"><h3 class=\"card-title\">手动检测</h3></div><div class=\"card-body\">{missing_alert}\
         <div class=\"page-toolbar mb-3\"><label class=\"page-toolbar-label\">检测范围：</label><select id=\"run-pool\" class=\"form-select\" style=\"width:auto;max-width:200px\"><option value=\"all\">全部域名池</option><option value=\"entry\">入口池</option><option value=\"transit\">中转池</option><option value=\"exit\">出口池</option></select>\
         <button type=\"button\" class=\"btn btn-primary\" data-action=\"run-monitor\"><svg class=\"icon\"><use href=\"#icon-player-play\"/></svg>立即检测一次</button></div>\
         <div id=\"run-status\" class=\"sub mb-2\">{status}</div><div class=\"progress\"><div class=\"progress-bar\" id=\"run-bar\"></div></div>\
         <div class=\"sub mt-2\">每个域名要等探测结果，可能需要几十秒到两分钟。检测在后台进行，可以离开这个页面。接口失败的域名保持原来的颜色。</div></div></div>",
        running = running,
        missing_alert = missing_alert,
        configured = key_configured,
        status = if running { "检测进行中…" } else { "当前没有检测在运行。" },
    ));

    html.push_str("<div class=\"card\"><div class=\"card-header\"><h3 class=\"card-title\">各域名当前结果</h3></div>");
    if domains.is_empty() {
        html.push_str("<div class=\"card-body\"><div class=\"empty-state\"><div class=\"empty-state-icon\"><svg class=\"icon\"><use href=\"#icon-folder-off\"/></svg></div><div class=\"empty-state-title\">三个池里还没有域名</div></div></div>");
    } else {
        html.push_str("<div class=\"card-body p-0 table-wrap\"><table class=\"table table-hover\"><thead><tr><th>根域名</th><th>所在池</th><th>颜色</th><th>原因</th><th>上次检测</th><th class=\"nowrap\">操作</th></tr></thead><tbody>");
        for d in domains {
            html.push_str(&format!(
                "<tr data-domain=\"{dom}\"><td><code class=\"cell-name\">{dom}</code></td><td>{pool}</td><td>{color}</td><td>{reason}</td><td class=\"nowrap\">{time}</td>\
                 <td><div class=\"cell-actions\"><button type=\"button\" class=\"btn btn-sm btn-tint\" data-action=\"check-one\"><svg class=\"icon\"><use href=\"#icon-refresh\"/></svg></button></div></td></tr>",
                dom = esc(&d.root_domain),
                pool = pool_label(&d.pool),
                color = color_badge(d.color.as_deref()),
                reason = esc(d.reason.as_deref().unwrap_or("—")),
                time = time_cell(d.last_checked),
            ));
        }
        html.push_str("</tbody></table></div>");
    }
    html.push_str("</div>");

    html.push_str(
        "<div class=\"card\"><div class=\"card-header\"><h3 class=\"card-title\">检测记录<span class=\"card-sub\">最近 100 条，含失败的</span></h3></div>",
    );
    if log.is_empty() {
        html.push_str("<div class=\"card-body\"><div class=\"empty-state\"><div class=\"empty-state-icon\"><svg class=\"icon\"><use href=\"#icon-inbox\"/></svg></div><div class=\"empty-state-title\">还没有检测记录</div></div></div>");
    } else {
        html.push_str("<div class=\"card-body p-0 table-wrap\"><table class=\"table\"><thead><tr><th>时间</th><th>根域名</th><th>结果</th><th>说明</th></tr></thead><tbody>");
        for c in log {
            let result = if c.ok {
                color_badge(c.color.as_deref())
            } else {
                "<span class=\"badge bg-red-lt\">检测失败</span>".to_string()
            };
            html.push_str(&format!(
                "<tr><td class=\"nowrap\">{}</td><td><code>{}</code></td><td>{}</td><td>{}</td></tr>",
                time_cell(Some(c.checked_at)),
                esc(&c.root_domain),
                result,
                esc(&c.message)
            ));
        }
        html.push_str("</tbody></table></div>");
    }
    html.push_str("</div>");
    html.push_str(&config_card);
    html
}

// ============================================================================
// Cloudflare plugin
// ============================================================================

pub fn cloudflare_body(config: &CloudflareConfigView, domains: &[CloudflareDomainView]) -> String {
    let mut html = String::new();
    let mut vars = String::new();
    for v in &config.variables {
        vars.push_str(&format!(
            "<dt>{label}</dt><dd>{state}　<code>{name}</code>{value}</dd>",
            label = esc(&v.label),
            state = if v.set {
                "<span class=\"badge bg-success-lt\">已设置</span>"
            } else {
                "<span class=\"badge bg-danger-lt\">未设置</span>"
            },
            name = esc(&v.name),
            value = v
                .value
                .as_deref()
                .map(|x| format!("　{}", esc(x)))
                .unwrap_or_default(),
        ));
    }
    // the status table comes first; the summary of the settings goes to the bottom
    let config_card = format!(
        "<div class=\"card\"><div class=\"card-header\"><h3 class=\"card-title\">配置</h3></div><div class=\"card-body\"><dl class=\"info-list\">{vars}\
         <dt>解析记录类型</dt><dd>{rtype}</dd></dl>{problems}\
         <p class=\"sub mt-3\">配置在页面顶部的「插件设置」里改：后台设置优先，其次是环境变量；令牌保存后只显示末 4 位，保存后不用重启。</p></div></div>",
        vars = vars,
        rtype = config
            .record_type
            .as_deref()
            .map(|t| format!("{}（指向源站地址，开启代理）", t))
            .unwrap_or_else(|| "—".to_string()),
        problems = if config.problems.is_empty() {
            String::new()
        } else {
            format!(
                "<div class=\"alert alert-warning mt-3\"><svg class=\"icon alert-icon\"><use href=\"#icon-alert-triangle\"/></svg><div class=\"alert-content\">{}</div></div>",
                config
                    .problems
                    .iter()
                    .map(|p| esc(p))
                    .collect::<Vec<_>>()
                    .join("<br>")
            )
        },
    );

    let flow = String::from(
        "<div class=\"alert alert-info\"><svg class=\"icon alert-icon\"><use href=\"#icon-info-circle\"/></svg><div class=\"alert-content\"><strong>接入流程：</strong>写入被代理的 <code>@</code> 和 <code>*</code> 记录，把 SSL 设为灵活（flexible）并读回确认，再确认边缘证书。\
         新接入的域名还会验证公网回源。账号里没有这个 Zone 时会自动创建，状态表会列出要切换的 NS。请到域名注册商完成切换，等 NS 生效后再次接入。</div></div>",
    );

    html.push_str(&format!(
        "<div class=\"card\" id=\"cf-card\" data-ready=\"{}\"><div class=\"card-header\"><h3 class=\"card-title\">域名状态<span class=\"card-sub\">共 {} 个</span></h3>\
         <div class=\"card-actions\"><button type=\"button\" class=\"btn btn-sm btn-primary\" data-action=\"cf-add-selected\">接入选中的域名</button></div></div>",
        config.ready,
        domains.len()
    ));
    if domains.is_empty() {
        html.push_str("<div class=\"card-body\"><div class=\"empty-state\"><div class=\"empty-state-icon\"><svg class=\"icon\"><use href=\"#icon-folder-off\"/></svg></div><div class=\"empty-state-title\">三个池里还没有域名</div><div class=\"empty-state-text\">请先到<a href=\"/admin/domains\">域名池</a>添加。</div></div></div></div>");
    } else {
        html.push_str("<div class=\"card-body p-0 table-wrap\"><table class=\"table table-hover\"><thead><tr><th style=\"width:40px\"><input type=\"checkbox\" data-action=\"select-all\" aria-label=\"全选\" class=\"form-check-input\"></th><th>根域名</th><th>所在池</th><th>入池</th><th>接入状态</th><th>停在哪一步</th><th>原因</th><th>要切换的 NS</th><th>SSL 模式</th><th>记录 / 证书</th><th class=\"nowrap\">操作</th></tr></thead><tbody>");
        for d in domains {
            let status_class = match d.status.as_deref() {
                Some("success") => "bg-success-lt",
                Some("ns_not_switched") | Some("in_progress") => "bg-warning-lt",
                Some(_) => "bg-danger-lt",
                None => "bg-secondary-lt",
            };
            let ssl = match d.ssl_mode.as_deref() {
                Some("flexible") => "<span class=\"badge bg-success-lt\">灵活</span>".to_string(),
                Some(other) => format!("<span class=\"badge bg-warning-lt\">{}</span>", esc(other)),
                None if d.zone_id.is_some() => {
                    "<span class=\"badge bg-warning-lt\">不是灵活模式</span>".to_string()
                }
                None => "—".to_string(),
            };
            let flex = if d.needs_flexible {
                "<button type=\"button\" class=\"btn btn-sm btn-ghost-primary\" data-action=\"cf-ssl-flexible\">改为灵活模式</button>"
            } else {
                ""
            };
            let records = if d.zone_id.is_some() {
                format!(
                    "@ {} / * {} / 边缘证书 {} / NS {}",
                    check_icon(d.at_record),
                    check_icon(d.wildcard_record),
                    check_icon(d.cert_configured),
                    if d.ns_switched { "已切" } else { "未切" },
                )
            } else {
                "—".to_string()
            };
            let ns = if d.ns_records.is_empty() {
                "—".to_string()
            } else {
                d.ns_records
                    .iter()
                    .map(|n| format!("<code>{}</code>", esc(n)))
                    .collect::<Vec<_>>()
                    .join("<br>")
            };
            let label = esc(&d.status_label);
            html.push_str(&format!(
                "<tr data-domain=\"{dom}\"><td><input type=\"checkbox\" class=\"row-check form-check-input\" value=\"{dom}\" aria-label=\"选择 {dom}\"></td><td><code class=\"cell-name\">{dom}</code></td><td>{pool}</td><td>{pooled}</td>\
                 <td><span class=\"badge {cls}\">{label}</span></td><td>{step}</td><td>{err}</td><td class=\"small\">{ns}</td><td>{ssl}<div class=\"mt-1\">{flex}</div></td><td class=\"sub small\">{records}</td>\
                 <td><div class=\"cell-actions\"><button type=\"button\" class=\"btn btn-sm btn-tint\" data-action=\"cf-add-one\">{verb}</button></div></td></tr>",
                dom = esc(&d.root_domain),
                pool = pool_label(&d.pool),
                pooled = pooled_badge(d.pooled),
                cls = status_class,
                label = label,
                step = esc(d.failed_step.as_deref().unwrap_or("—")),
                err = esc(d.last_error.as_deref().unwrap_or("—")),
                ns = ns,
                records = records,
                ssl = ssl,
                flex = flex,
                verb = if d.zone_id.is_some() { "重新接入" } else { "接入" },
            ));
        }
        html.push_str("</tbody></table></div></div>");
    }
    html.push_str("<div id=\"cf-result\" class=\"cf-result\" aria-live=\"polite\"></div>");
    html.push_str(&flow);
    html.push_str(&config_card);
    html
}
