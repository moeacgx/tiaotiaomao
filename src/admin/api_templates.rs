//! HTML of the "MCP 管理" page: four tabs (MCP 接入, 工具参考, 调用密钥, 调用记录). A key's plain
//! text is never in this page's HTML: the script puts it into the dialog from the answer of the
//! create call.

use super::templates::esc;
use crate::mcp::tools;
use crate::storage::ApiKeyRecord;

fn when(ts: Option<i64>, never: &str) -> String {
    match ts {
        Some(t) => format!(r##"<time data-ts="{}"></time>"##, t),
        None => format!(r##"<span class="sub">{}</span>"##, never),
    }
}

fn permission_badges(perms: &[String]) -> String {
    if perms.is_empty() {
        return r##"<span class="sub">—</span>"##.to_string();
    }
    let badges = perms
        .iter()
        .map(|p| {
            let (tone, short) = match p.as_str() {
                "urls:write" => ("orange", "短链写入"),
                "urls:read" => ("blue", "短链读取"),
                "stats:read" => ("teal", "统计读取"),
                "domains:read" => ("purple", "域名读取"),
                _ => ("secondary", p.as_str()),
            };
            format!(r##"<span class="badge bg-{}-lt">{}</span>"##, tone, short)
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!(r##"<span class="nowrap-badges">{}</span>"##, badges)
}

fn key_row(k: &ApiKeyRecord) -> String {
    let (badge, icon, label) = if k.disabled {
        (
            r##"<span class="badge bg-secondary-lt">已禁用</span>"##,
            "player-play",
            "启用",
        )
    } else if k
        .expires_at
        .is_some_and(|at| at <= crate::stats::now_unix())
    {
        (
            r##"<span class="badge bg-red-lt">已过期</span>"##,
            "player-play",
            "启用",
        )
    } else {
        (
            r##"<span class="badge bg-green-lt">启用中</span>"##,
            "ban",
            "禁用",
        )
    };
    format!(
        r##"<tr data-id="{id}" data-name="{name}" data-disabled="{dis}"><td class="nowrap"><strong>{name}</strong></td><td class="nowrap"><code>{prefix}…</code></td><td>{perms}</td><td class="nowrap">{expires}</td><td class="nowrap">{used}</td><td>{badge}</td><td><div class="cell-actions"><button type="button" class="btn btn-sm btn-tint" data-action="toggle-key" aria-label="{label}" title="{label}"><svg class="icon"><use href="#icon-{icon}"/></svg></button><button type="button" class="btn btn-sm btn-tint-danger" data-action="delete-key" aria-label="删除" title="删除"><svg class="icon"><use href="#icon-trash"/></svg></button></div></td></tr>"##,
        id = k.id,
        name = esc(&k.name),
        dis = k.disabled,
        prefix = esc(&k.prefix),
        perms = permission_badges(&k.permissions),
        expires = when(k.expires_at, "不过期"),
        used = when(k.last_used_at, "从未使用"),
    )
}

fn connect_tab(origin: &str) -> String {
    let address = format!("{}/mcp", origin);
    format!(
        r##"<div class="mcp-connect">
<div class="mcp-connect-left">
<div class="card">
<div class="card-header"><h3 class="card-title">接入步骤</h3></div>
<div class="card-body mcp-steps">
<div class="mcp-step"><span class="mcp-step-no">1</span><div><div class="mcp-step-title">创建限定权限的密钥</div><p class="sub">仅授予此客户端所需的工具，写权限需要明确选择。<a href="#keys" data-mcp-tab-link="keys" data-action="new-key">创建 MCP 密钥</a></p></div></div>
<div class="mcp-step"><span class="mcp-step-no">2</span><div><div class="mcp-step-title">配置客户端</div><p class="sub">在客户端环境中设置环境变量 <code>TIAOTIAOMAO_MCP_KEY</code>，值为刚创建的密钥，然后重启客户端。</p></div></div>
<div class="mcp-step"><span class="mcp-step-no">3</span><div><div class="mcp-step-title">验证连接</div><p class="sub">调用 <code>tiaotiaomao_context</code>，核对当前身份和权限。</p></div></div>
</div>
</div>
<div class="card">
<div class="card-header"><h3 class="card-title">MCP 地址</h3><div class="ms-auto d-flex gap-2"><button type="button" class="btn btn-sm btn-tint" data-action="copy-text" data-text="{address}"><svg class="icon"><use href="#icon-copy"/></svg>复制 MCP 地址</button><button type="button" class="btn btn-sm btn-tint" data-action="copy-pre" data-target="mcp-guide"><svg class="icon"><use href="#icon-copy"/></svg>复制接入说明</button></div></div>
<div class="card-body"><pre class="code-block" id="mcp-address"><code>{address}</code></pre></div>
</div>
<div class="card">
<div class="card-header"><h3 class="card-title">执行规则</h3><a class="ms-auto sub" href="#tools" data-mcp-tab-link="tools">工具参考</a></div>
<div class="card-body"><ul class="mcp-rules">
<li>仅可调用明确授权的工具，新增工具不会自动授予现有密钥。</li>
<li>写入调用需提供唯一 <code>request_id</code>，仅在重试同一操作时复用。</li>
<li>密钥到期或撤销后无法调用，可在<a href="#calls" data-mcp-tab-link="calls">调用记录</a>中查看活动。</li>
</ul></div>
</div>
</div>
<div class="mcp-connect-right">
<div class="card">
<div class="card-header"><div class="mcp-client-tabs" role="tablist"><button type="button" class="mcp-client-tab active" data-mcp-client="codex" role="tab">Codex</button><button type="button" class="mcp-client-tab" data-mcp-client="cursor" role="tab">Cursor</button></div></div>
<div class="card-body">
<div class="mcp-client-pane" data-mcp-client-pane="codex">
<p class="sub">加到 <code>~/.codex/config.toml</code>：</p>
<pre class="code-block" id="codex-config"><code>[mcp_servers.tiaotiaomao]
url = "{address}"
bearer_token_env_var = "TIAOTIAOMAO_MCP_KEY"</code></pre>
<div class="mt-3"><button type="button" class="btn btn-sm btn-tint" data-action="copy-pre" data-target="codex-config"><svg class="icon"><use href="#icon-copy"/></svg>复制 Codex 配置</button></div>
</div>
<div class="mcp-client-pane" data-mcp-client-pane="cursor" hidden>
<p class="sub">加到 <code>~/.cursor/mcp.json</code>：</p>
<pre class="code-block" id="cursor-config"><code>{cursor}</code></pre>
<div class="mt-3"><button type="button" class="btn btn-sm btn-tint" data-action="copy-pre" data-target="cursor-config"><svg class="icon"><use href="#icon-copy"/></svg>复制 Cursor 配置</button></div>
</div>
<p class="sub mt-3 mb-0">远程客户端请使用可访问的 HTTPS 地址；密钥保存在本地环境变量里，不写入配置文件。</p>
</div>
</div>
</div>
</div>
<pre class="code-block d-none" id="mcp-guide"><code>MCP 地址：{address}
1. 在本页「调用密钥」创建限定权限的密钥。
2. 在客户端环境中设置环境变量 TIAOTIAOMAO_MCP_KEY=<密钥>，然后重启客户端。
3. 调用 tiaotiaomao_context 核对当前身份和权限。</code></pre>"##,
        address = esc(&address),
        cursor = esc(&serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": { "tiaotiaomao": {
                "url": address,
                "headers": { "Authorization": "Bearer ${env:TIAOTIAOMAO_MCP_KEY}" }
            }}
        }))
        .unwrap_or_default()),
    )
}

fn tools_tab() -> String {
    let mut rows = String::new();
    for t in tools::list() {
        let name = t["name"].as_str().unwrap_or("");
        let description = t["description"].as_str().unwrap_or("");
        let props: Vec<String> = t["inputSchema"]["properties"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let required: Vec<String> = t["inputSchema"]["required"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let chip = |names: &[String]| {
            names
                .iter()
                .map(|n| {
                    format!(
                        r##"<span class="param-chip"><code>{}</code></span>"##,
                        esc(n)
                    )
                })
                .collect::<Vec<_>>()
                .join("")
        };
        let params = if props.is_empty() {
            r##"<span class="sub">无</span>"##.to_string()
        } else if required.is_empty() {
            format!(r##"<div class="params">{}</div>"##, chip(&props))
        } else {
            format!(
                r##"<div class="params">{}</div><div class="sub mt-1">必填：{}</div>"##,
                chip(&props),
                chip(&required)
            )
        };
        let (rw, tone) = if tools::is_write(name) {
            ("写", "orange")
        } else {
            ("读", "blue")
        };
        let perm = tools::required_permission(name).unwrap_or("不需要");
        rows.push_str(&format!(
            r##"<tr><td class="nowrap"><code>{name}</code></td><td>{desc}</td><td>{params}</td><td><span class="badge bg-{tone}-lt">{rw}</span></td><td class="nowrap"><code>{perm}</code></td></tr>"##,
            name = esc(name),
            desc = esc(description),
            params = params,
            tone = tone,
            rw = rw,
            perm = esc(perm),
        ));
    }
    format!(
        r##"<div class="card"><div class="card-header"><h3 class="card-title">工具<span class="card-sub">共 {} 个</span></h3></div>
<div class="card-body p-0 table-wrap"><table class="table table-hover mcp-tools-table"><thead><tr><th>名称</th><th>说明</th><th>参数</th><th>读或写</th><th>需要的权限</th></tr></thead><tbody>{}</tbody></table></div></div>
<div class="card"><div class="card-header"><h3 class="card-title">stdio 接入</h3></div><div class="card-body"><p class="sub">在本机用 <code>tiaotiaomao mcp</code> 以 stdio 方式接入，工具和远程 MCP 相同。需要直接在程序或脚本里调用 HTTP 接口时，看<a href="/admin/api">API 对接</a>页：那里有全部接口、参数、curl / Python / JavaScript 示例和在线试用，这里不再重复。</p>
<pre class="code-block" id="stdio-config"><code>{{
  "mcpServers": {{
    "tiaotiaomao": {{
      "command": "tiaotiaomao",
      "args": ["mcp", "--url", "{origin}", "--token", "mh_你的密钥"]
    }}
  }}
}}</code></pre>
<p class="sub mt-2 mb-0">stdio 方式也可以不写 --url 和 --token，改设环境变量 TIAOTIAOMAO_API_URL 和 TIAOTIAOMAO_API_TOKEN（旧名 MULTIHOP_API_URL、MULTIHOP_API_TOKEN 仍然可用）。</p>
<div class="mt-3 d-flex gap-2"><button type="button" class="btn btn-sm btn-tint" data-action="copy-pre" data-target="stdio-config"><svg class="icon"><use href="#icon-copy"/></svg>复制 stdio 配置</button></div>
</div></div>"##,
        tools::list().len(),
        rows,
        origin = "{{ORIGIN}}",
    )
}

const KEYS_TAB_HEAD: &str = r##"<div class="card"><div class="card-header"><h3 class="card-title">调用密钥<span class="card-sub">共 {count} 把</span></h3><button type="button" class="btn btn-primary ms-auto" data-action="new-key"><svg class="icon"><use href="#icon-plus"/></svg>创建密钥</button></div>"##;

const KEYS_EMPTY: &str = r##"<div class="card-body"><div class="empty-state"><div class="empty-state-icon"><svg class="icon"><use href="#icon-key"/></svg></div><div class="empty-state-title">还没有密钥</div><div class="empty-state-text">一个程序用一把密钥，点右上角「创建密钥」。</div></div></div></div>
<div class="alert alert-info"><svg class="icon alert-icon"><use href="#icon-info-circle"/></svg><div class="alert-content">这里创建的密钥同时可用于 API 和 MCP。权限对两条通道同样生效。没有权限的调用返回 403，禁用的密钥和过期的密钥一样无法调用。</div></div>"##;

const KEYS_TABLE_HEAD: &str = r##"<div class="card-body p-0 table-wrap"><table class="table table-hover mcp-keys-table"><thead><tr><th>名称</th><th>前缀</th><th>权限</th><th>过期时间</th><th>最近使用</th><th>状态</th><th class="nowrap">操作</th></tr></thead><tbody>"##;

pub(super) const MODALS: &str = r##"<div class="modal modal-blur fade mh-dialog" id="key-modal" tabindex="-1" role="dialog" aria-modal="true" aria-labelledby="key-modal-title" aria-hidden="true"><div class="modal-dialog modal-dialog-centered" role="document"><form class="modal-content" id="key-form" novalidate><div class="modal-status bg-primary"></div><div class="modal-header"><h5 class="modal-title" id="key-modal-title"><span class="dialog-badge dialog-badge-primary"><svg class="icon"><use href="#icon-key"/></svg></span><span>创建密钥</span></h5><button type="button" class="btn-close" data-bs-dismiss="modal" aria-label="关闭"></button></div><div class="modal-body">
<p class="sub mt-0">这把密钥同时可用于 API 和 MCP；按这个程序实际需要的接口勾选权限。</p>
<div class="form-group"><label class="form-label" for="key-name">名称<span class="form-required">*</span></label><input type="text" id="key-name" name="name" class="form-control" placeholder="例如：同步脚本" autocomplete="off"><div class="form-feedback"></div><div class="form-hint">一个程序用一把，出问题时可以单独禁用或删除。</div></div>
<div class="form-group mt-3"><label class="form-label">权限</label><div class="form-check-group" id="key-perms">
<label class="form-check"><input type="checkbox" class="form-check-input" name="permissions" value="urls:read" checked> <span class="form-check-label">短链读取 <code>urls:read</code></span></label>
<label class="form-check"><input type="checkbox" class="form-check-input" name="permissions" value="stats:read" checked> <span class="form-check-label">统计读取 <code>stats:read</code></span></label>
<label class="form-check"><input type="checkbox" class="form-check-input" name="permissions" value="domains:read" checked> <span class="form-check-label">域名读取 <code>domains:read</code></span></label>
<label class="form-check"><input type="checkbox" class="form-check-input" name="permissions" value="urls:write"> <span class="form-check-label">短链写入 <code>urls:write</code>（新增、修改、删除，明确勾选才授予）</span></label>
</div><div class="form-feedback"></div></div>
<div class="form-group mt-3"><label class="form-label" for="key-expires">过期时间</label><input type="datetime-local" id="key-expires" name="expires_at" class="form-control"><div class="form-feedback"></div><div class="form-hint">不填表示不过期。</div></div>
</div><div class="modal-footer"><button type="button" class="btn btn-ghost" data-bs-dismiss="modal">取消</button><button type="submit" class="btn btn-primary"><svg class="icon"><use href="#icon-key"/></svg>创建</button></div></form></div></div>
<div class="modal modal-blur fade mh-dialog" id="key-created-modal" tabindex="-1" role="dialog" aria-modal="true" aria-labelledby="key-created-title" aria-hidden="true" data-bs-backdrop="static" data-bs-keyboard="false"><div class="modal-dialog modal-dialog-centered" role="document"><div class="modal-content"><div class="modal-status bg-success"></div><div class="modal-header"><h5 class="modal-title" id="key-created-title"><span class="dialog-badge dialog-badge-primary"><svg class="icon"><use href="#icon-key"/></svg></span><span>密钥已创建</span></h5></div><div class="modal-body"><div class="alert alert-warning" role="alert"><svg class="icon alert-icon"><use href="#icon-alert-triangle"/></svg><div class="alert-content">密钥只显示这一次，请现在复制并保存。关闭后无法再查看，丢了只能删除后重建。</div></div><div class="input-group"><input type="text" id="key-plain" class="form-control" readonly aria-label="新密钥"><button type="button" class="btn btn-primary" data-action="copy-key"><svg class="icon"><use href="#icon-copy"/></svg>复制</button></div></div><div class="modal-footer"><button type="button" class="btn btn-ghost" data-bs-dismiss="modal">我已保存，关闭</button></div></div></div></div>"##;

pub(super) fn keys_tab(keys: &[ApiKeyRecord]) -> String {
    let mut html = KEYS_TAB_HEAD.replace("{count}", &keys.len().to_string());
    if keys.is_empty() {
        html.push_str(KEYS_EMPTY);
    } else {
        html.push_str(KEYS_TABLE_HEAD);
        for key in keys {
            html.push_str(&key_row(key));
        }
        html.push_str("</tbody></table></div></div>");
        html.push_str(r##"<div class="alert alert-info"><svg class="icon alert-icon"><use href="#icon-info-circle"/></svg><div class="alert-content">这里创建的密钥同时可用于 API 和 MCP。权限对两条通道同样生效：没有权限返回 403，禁用的和过期的密钥一律 401。在这个版本之前创建的密钥自动拥有全部权限且不过期，已发出的密钥继续可用。</div></div>"##);
    }
    html
}

pub(super) fn calls_tab(keys: &[ApiKeyRecord], default_channel: Option<&str>) -> String {
    let mut options = String::from(r##"<option value="">全部密钥</option>"##);
    for k in keys {
        options.push_str(&format!(
            r##"<option value="{}">{}</option>"##,
            k.id,
            esc(&k.name)
        ));
    }
    let api_selected = if default_channel == Some("api") {
        " selected"
    } else {
        ""
    };
    format!(
        r##"<div class="card" id="calls-card"><div class="card-header"><h3 class="card-title">调用记录<span class="card-sub" id="calls-count">最近 30 天，最多 10000 条</span></h3></div>
<div class="card-body"><div class="page-toolbar">
<select id="calls-key" class="form-select" style="width:auto;max-width:220px" aria-label="按密钥筛选">{options}</select>
<select id="calls-channel" class="form-select" style="width:auto;max-width:140px" aria-label="按通道筛选"><option value="">全部通道</option><option value="mcp">MCP</option><option value="api"{api_selected}>API</option></select>
<select id="calls-result" class="form-select" style="width:auto;max-width:140px" aria-label="按结果筛选"><option value="">全部结果</option><option value="ok">成功</option><option value="fail">失败</option></select>
<button type="button" class="btn btn-tint" data-action="reload-calls">刷新</button>
</div></div>
<div class="table-wrap"><table class="table table-hover"><thead><tr><th>时间</th><th>密钥</th><th>通道</th><th>工具或接口</th><th>网址编号</th><th>结果</th><th>request_id</th><th class="text-end">耗时</th></tr></thead><tbody id="calls-rows"><tr><td colspan="8" class="text-center sub">加载中…</td></tr></tbody></table></div>
<div class="card-body calls-pager"><span class="sub" id="calls-pager-text"></span><span class="page-toolbar-spacer"></span><button type="button" class="btn btn-sm btn-tint" data-action="calls-prev" data-page="prev">上一页</button><button type="button" class="btn btn-sm btn-tint" data-action="calls-next" data-page="next">下一页</button></div></div>"##,
        options = options,
        api_selected = api_selected,
    )
}

pub fn page_body(keys: &[ApiKeyRecord], origin: &str) -> String {
    format!(
        r##"<div class="mcp-tabs" role="tablist">
<button type="button" class="mcp-tab active" data-mcp-tab="connect" role="tab">MCP 接入</button>
<button type="button" class="mcp-tab" data-mcp-tab="tools" role="tab">工具参考</button>
<button type="button" class="mcp-tab" data-mcp-tab="keys" role="tab">调用密钥</button>
<button type="button" class="mcp-tab" data-mcp-tab="calls" role="tab">调用记录</button>
</div>
<div class="mcp-pane" data-mcp-pane="connect">{connect}</div>
<div class="mcp-pane" data-mcp-pane="tools" hidden>{tools}</div>
<div class="mcp-pane" data-mcp-pane="keys" hidden>{keys}{modals}</div>
<div class="mcp-pane" data-mcp-pane="calls" hidden>{calls}</div>"##,
        connect = connect_tab(origin),
        tools = tools_tab().replace("{{ORIGIN}}", &esc(origin)),
        keys = keys_tab(keys),
        modals = MODALS,
        calls = calls_tab(keys, None),
    )
}
