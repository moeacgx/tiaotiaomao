//! HTML of the "API 对接" page: six tabs (接入说明, 接口参考, 常见场景, 在线试用, 调用密钥,
//! 调用记录). The endpoint list comes from `api_docs::ENDPOINTS`, the same data the OpenAPI
//! document is built from. Examples always carry `mh_你的密钥`, never a real key.

use super::api_docs::{self, Endpoint, Param};
use super::api_templates;
use super::templates::esc;
use crate::storage::ApiKeyRecord;

fn method_tone(method: &str) -> &'static str {
    match method {
        "GET" => "blue",
        "POST" => "green",
        "PATCH" => "orange",
        "DELETE" => "red",
        _ => "secondary",
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "string" => "字符串",
        "integer" => "整数",
        "boolean" => "布尔",
        "array" => "整数数组",
        _ => "值",
    }
}

fn copy_button(action: &str, target: &str, label: &str) -> String {
    match action {
        "text" => format!(
            r##"<button type="button" class="btn btn-sm btn-tint" data-action="copy-text" data-text="{}"><svg class="icon"><use href="#icon-copy"/></svg>{}</button>"##,
            esc(target),
            esc(label)
        ),
        _ => format!(
            r##"<button type="button" class="btn btn-sm btn-tint" data-action="copy-pre" data-target="{}"><svg class="icon"><use href="#icon-copy"/></svg>{}</button>"##,
            esc(target),
            esc(label)
        ),
    }
}

fn code_block(id: &str, text: &str) -> String {
    format!(
        r##"<pre class="code-block" id="{}"><code>{}</code></pre>"##,
        esc(id),
        esc(text)
    )
}

fn error_rows() -> String {
    let rows = [
        (
            "400",
            "bad_json",
            "请求体不是合法的 JSON，或 Content-Type 不对",
        ),
        (
            "401",
            "unauthorized",
            "缺少密钥，或密钥错误、已禁用、已过期",
        ),
        ("403", "forbidden", "这把密钥没有这个接口要求的权限"),
        ("404", "not_found", "网址编号不存在，或路径写错"),
        (
            "409",
            "conflict",
            "同一个 Idempotency-Key 用于了另一个操作，或名称冲突",
        ),
        ("422", "invalid", "参数不合法，比如链接不是 http/https"),
    ];
    let mut out = String::new();
    for (status, code, meaning) in rows {
        out.push_str(&format!(
            r##"<tr><td class="nowrap"><code>{}</code></td><td class="nowrap"><code>{}</code></td><td>{}</td></tr>"##,
            status,
            code,
            esc(meaning)
        ));
    }
    out
}

fn permission_rows() -> &'static str {
    r##"<tr><td class="nowrap"><code>urls:read</code></td><td>列出网址、查询单条网址</td><td>只读</td></tr>
<tr><td class="nowrap"><code>urls:write</code></td><td>新增、局部修改、删除、更换目标链接</td><td>会改数据，需要明确勾选</td></tr>
<tr><td class="nowrap"><code>stats:read</code></td><td>按编号读取访问统计</td><td>只读</td></tr>
<tr><td class="nowrap"><code>domains:read</code></td><td>列出三个域名池</td><td>只读</td></tr>"##
}

fn start_tab(origin: &str) -> String {
    let base = format!("{}/api/v1", origin);
    format!(
        r##"<div class="api-start">
<div class="card">
<div class="card-header"><h3 class="card-title">接口基础地址</h3><div class="ms-auto api-copy-actions">
<button type="button" class="btn btn-sm btn-tint" data-action="copy-text" data-text="{base}"><svg class="icon"><use href="#icon-copy"/></svg>复制地址</button>
<a class="btn btn-sm btn-tint" href="/api/v1/openapi.json" download="tiaotiaomao-openapi.json"><svg class="icon"><use href="#icon-file-text"/></svg>下载 openapi.json</a>
</div></div>
<div class="card-body">
<pre class="code-block" id="api-base"><code>{base}</code></pre>
<p class="sub mt-2 mb-0">接口和后台在同一个地址，全部在 <code>/api/v1</code> 下。设了 <code>TIAOTIAOMAO_PUBLIC_SCHEME</code>、<code>TIAOTIAOMAO_PUBLIC_PORT</code> 时以它们为准。机器可读的接口文档是 <a href="/api/v1/openapi.json" target="_blank" rel="noopener">/api/v1/openapi.json</a>，不需要密钥，可以直接交给代码生成工具。</p>
</div>
</div>

<div class="card">
<div class="card-header"><h3 class="card-title">认证方式</h3><a class="ms-auto sub" href="/admin/integrations">MCP 管理</a></div>
<div class="card-body">
<p class="sub mt-0">先在「调用密钥」标签创建一把密钥。每次请求带上下面的任意一个请求头，两种写法等价：</p>
<div class="api-auth-grid">
<div>
<div class="api-label">Authorization 请求头</div>
{code_bearer}
<div class="mt-2">{copy_bearer}</div>
</div>
<div>
<div class="api-label">X-API-Key 请求头</div>
{code_xkey}
<div class="mt-2">{copy_xkey}</div>
</div>
</div>
<div class="alert alert-info mt-3"><svg class="icon alert-icon"><use href="#icon-info-circle"/></svg><div class="alert-content">同一把密钥也可以用于远程 MCP（地址 <code>/mcp</code>）。密钥只显示一次，丢了只能删除后重建。不要把它写进网页、仓库或日志。</div></div>
</div>
</div>

<div class="card">
<div class="card-header"><h3 class="card-title">通用约定</h3></div>
<div class="card-body">
<ul class="api-rules">
<li>请求和响应都是 JSON，编码 UTF-8。写接口要带 <code>Content-Type: application/json</code>。</li>
<li>成功时返回 2xx 和 JSON；新增返回 201，其余成功返回 200。</li>
<li>失败时统一返回 <code>{{"error":{{"code":"...","message":"..."}}}}</code>，<code>message</code> 是中文说明，可以直接展示或写进日志。</li>
</ul>
<div class="table-wrap mt-3"><table class="table api-errors"><thead><tr><th>状态码</th><th>code</th><th>含义</th></tr></thead><tbody>{errors}</tbody></table></div>
<div class="api-subsection mt-3">
<div class="api-label">幂等：Idempotency-Key</div>
<p class="sub mt-1">写接口（POST、PATCH、DELETE）可以带 <code>Idempotency-Key</code> 请求头，值是 1 到 64 个字符。同一把密钥、同一个键，24 小时内参数相同会直接返回第一次的结果，不会重复执行；参数不同返回 409。每个新操作换一个新值，只有重试同一个操作时才复用。</p>
</div>
</div>
</div>

<div class="card">
<div class="card-header"><h3 class="card-title">权限</h3></div>
<div class="card-body">
<p class="sub mt-0">密钥创建时勾选权限。没有权限的调用返回 403 <code>forbidden</code>；任何有效密钥都可以调用 <code>/api/v1/context</code> 和读取 <code>/api/v1/openapi.json</code>。</p>
<div class="table-wrap"><table class="table api-perms"><thead><tr><th>权限</th><th>管哪些接口</th><th>说明</th></tr></thead><tbody>{permissions}</tbody></table></div>
</div>
</div>

<div class="card">
<div class="card-header"><h3 class="card-title">网址编号</h3></div>
<div class="card-body">
<p class="sub mt-0">接口里的 <code>id</code> 就是后台短链列表的「编号」，也是数据库里的 <code>urls.id</code>：自增，删除后不补号，适合存进你自己的程序里长期引用。</p>
<p class="sub mb-0">短码是另一件事：短码拼在入口域名后面，给人打开；编号用来调接口。两者同时存在，换目标链接时都不变。</p>
</div>
</div>
</div>"##,
        base = esc(&base),
        code_bearer = code_block(
            "auth-bearer",
            &format!("Authorization: Bearer {}", KEY_PLACEHOLDER)
        ),
        copy_bearer = copy_button("pre", "auth-bearer", "复制写法"),
        code_xkey = code_block("auth-xkey", &format!("X-API-Key: {}", KEY_PLACEHOLDER)),
        copy_xkey = copy_button("pre", "auth-xkey", "复制写法"),
        errors = error_rows(),
        permissions = permission_rows(),
    )
}

fn params_table(params: &[Param]) -> String {
    if params.is_empty() {
        return r##"<p class="sub">这个接口没有参数。</p>"##.to_string();
    }
    let mut rows = String::new();
    for p in params {
        let location = match p.location {
            "path" => "路径",
            "query" => "查询",
            _ => "请求体",
        };
        let required = if p.required {
            r##"<span class="badge bg-red-lt">必填</span>"##
        } else {
            r##"<span class="sub">可选</span>"##
        };
        rows.push_str(&format!(
            r##"<tr><td class="nowrap"><code>{}</code></td><td class="nowrap">{}</td><td class="nowrap">{}</td><td class="nowrap">{}</td><td>{}</td></tr>"##,
            esc(p.name),
            location,
            kind_label(p.kind),
            required,
            esc(p.description)
        ));
    }
    format!(
        r##"<div class="table-wrap"><table class="table api-params"><thead><tr><th>参数</th><th>位置</th><th>类型</th><th>必填</th><th>说明</th></tr></thead><tbody>{}</tbody></table></div>"##,
        rows
    )
}

fn example_tabs(id: &str, examples: &api_docs::Examples) -> String {
    let curl_id = format!("{}-curl", id);
    let python_id = format!("{}-python", id);
    let js_id = format!("{}-js", id);
    format!(
        r##"<div class="code-tabs" data-code-tabs>
<div class="code-tabbar" role="tablist"><button type="button" class="code-tab active" data-code-tab="curl" role="tab" aria-selected="true">curl</button><button type="button" class="code-tab" data-code-tab="python" role="tab" aria-selected="false">Python（requests）</button><button type="button" class="code-tab" data-code-tab="js" role="tab" aria-selected="false">JavaScript（fetch）</button></div>
<div class="code-pane" data-code-pane="curl">{curl}{curl_copy}</div>
<div class="code-pane" data-code-pane="python" hidden>{python}{python_copy}</div>
<div class="code-pane" data-code-pane="js" hidden>{js}{js_copy}</div>
</div>"##,
        curl = code_block(&curl_id, &examples.curl),
        curl_copy = copy_button("pre", &curl_id, "复制 curl"),
        python = code_block(&python_id, &examples.python),
        python_copy = copy_button("pre", &python_id, "复制 Python"),
        js = code_block(&js_id, &examples.javascript),
        js_copy = copy_button("pre", &js_id, "复制 JavaScript"),
    )
}

fn endpoint_html(index: usize, ep: &Endpoint, origin: &str) -> String {
    let tone = method_tone(ep.method);
    let permission = match ep.permission {
        Some(p) => format!(r##"<code>{}</code>"##, esc(p)),
        None if ep.auth => r##"<span class="sub">不需要权限</span>"##.to_string(),
        None => r##"<span class="sub">公开</span>"##.to_string(),
    };
    let success = api_docs::example_text(ep.success_example);
    let error = api_docs::example_text(ep.error_example);
    let examples = api_docs::examples(ep, origin);
    format!(
        r##"<details class="api-endpoint" data-endpoint="{method} {path}">
<summary><span class="badge bg-{tone}-lt api-method">{method}</span><code class="api-path">{path}</code><span class="api-summary">{summary}</span><span class="api-perm">权限 {permission}</span></summary>
<div class="api-endpoint-body">
<p class="sub api-desc">{description}</p>
{params}
<div class="api-io">
<div><div class="api-label">成功响应 {success_status}</div>{success_block}</div>
<div><div class="api-label">错误示例 {error_status}</div>{error_block}</div>
</div>
<div class="api-label mt-3">调用示例（地址已换成本站）</div>
{examples}
</div>
</details>"##,
        method = ep.method,
        path = esc(ep.path),
        tone = tone,
        summary = esc(ep.summary),
        permission = permission,
        description = esc(ep.description),
        params = params_table(ep.params),
        success_status = ep.success_status,
        success_block = code_block(&format!("res-{}-ok", index), &success),
        error_status = ep.error_status,
        error_block = code_block(&format!("res-{}-err", index), &error),
        examples = example_tabs(&format!("ex-{}", index), &examples),
    )
}

fn reference_tab(origin: &str) -> String {
    let mut endpoints = String::new();
    for (index, ep) in api_docs::ENDPOINTS.iter().enumerate() {
        endpoints.push_str(&endpoint_html(index, ep, origin));
    }
    format!(
        r##"<div class="card">
<div class="card-header"><h3 class="card-title">接口清单<span class="card-sub">共 {} 个</span></h3><div class="ms-auto api-copy-actions"><a class="btn btn-sm btn-tint" href="/api/v1/openapi.json" download="tiaotiaomao-openapi.json"><svg class="icon"><use href="#icon-file-text"/></svg>下载 openapi.json</a></div></div>
<div class="card-body">
<p class="sub mt-0">点开任意接口，可以看到参数、成功响应、错误示例，以及 curl、Python（requests）、JavaScript（fetch）三种调用方式。示例里的 <code>mh_你的密钥</code> 要换成你自己的密钥。</p>
<div class="api-endpoints">{endpoints}</div>
</div>
</div>"##,
        api_docs::ENDPOINTS.len(),
        endpoints = endpoints,
    )
}

const KEY_PLACEHOLDER: &str = "mh_你的密钥";

fn scenario_card(
    number: usize,
    title: &str,
    description: &str,
    python: &str,
    curl: &str,
) -> String {
    let py_id = format!("scenario-{}-python", number);
    let curl_id = format!("scenario-{}-curl", number);
    format!(
        r##"<div class="card api-scenario">
<div class="card-header"><h3 class="card-title">{}、{}</h3></div>
<div class="card-body">
<p class="sub mt-0">{}</p>
<div class="code-tabs" data-code-tabs>
<div class="code-tabbar" role="tablist"><button type="button" class="code-tab active" data-code-tab="python" role="tab" aria-selected="true">Python</button><button type="button" class="code-tab" data-code-tab="curl" role="tab" aria-selected="false">curl</button></div>
<div class="code-pane" data-code-pane="python">{}<div class="mt-2">{}</div></div>
<div class="code-pane" data-code-pane="curl" hidden>{}<div class="mt-2">{}</div></div>
</div>
</div>
</div>"##,
        number,
        esc(title),
        esc(description),
        code_block(&py_id, python),
        copy_button("pre", &py_id, "复制 Python 脚本"),
        code_block(&curl_id, curl),
        copy_button("pre", &curl_id, "复制 curl 脚本"),
    )
}

fn scenarios_tab(origin: &str) -> String {
    let scripts = [
        (
            "批量新增网址并保存编号和短码",
            "一次新增多条网址，把接口返回的 id 和 short_code 存下来，后面的编辑、换链接和统计都靠这个编号。",
            r#"import json
import requests

BASE = "__ORIGIN__"
KEY = "mh_你的密钥"
ITEMS = [
    {"name": "活动一", "link": "https://example.com/a", "entry_domain": "go.example.com"},
    {"name": "活动二", "link": "https://example.com/b", "entry_domain": "go.example.com"},
]

saved = []
for i, item in enumerate(ITEMS, start=1):
    res = requests.post(
        f"{BASE}/api/v1/urls",
        headers={
            "Authorization": f"Bearer {KEY}",
            "Idempotency-Key": f"batch-{i}",
        },
        json=item,
        timeout=15,
    )
    res.raise_for_status()
    data = res.json()
    saved.append({"id": data["id"], "short_code": data["short_code"]})
    print(data["id"], data["short_code"], data["short_url"])

with open("urls.json", "w", encoding="utf-8") as f:
    json.dump(saved, f, ensure_ascii=False, indent=2)
"#,
            r#"#!/usr/bin/env bash
set -euo pipefail

BASE="__ORIGIN__"
KEY="mh_你的密钥"

curl -fsS -X POST "$BASE/api/v1/urls" \
  -H "Authorization: Bearer $KEY" \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: batch-001" \
  -d '{"name":"活动一","link":"https://example.com/a","entry_domain":"go.example.com"}' \
  | tee -a urls.jsonl

curl -fsS -X POST "$BASE/api/v1/urls" \
  -H "Authorization: Bearer $KEY" \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: batch-002" \
  -d '{"name":"活动二","link":"https://example.com/b","entry_domain":"go.example.com"}' \
  | tee -a urls.jsonl

# urls.jsonl 每行一条新增结果，里面的 id 和 short_code 就是以后要用的编号和短码
"#,
        ),
        (
            "按编号定时更换目标链接",
            "用 rotate 换目标链接，编号和短码都不变，接口会返回原来的目标链接。放到 cron 或定时任务里，每次换一个 Idempotency-Key。",
            r#"import requests

BASE = "__ORIGIN__"
KEY = "mh_你的密钥"
URL_ID = 12
NEW_LINK = "https://example.com/new-target"

res = requests.post(
    f"{BASE}/api/v1/urls/{URL_ID}/rotate",
    headers={
        "Authorization": f"Bearer {KEY}",
        "Idempotency-Key": "rotate-12-001",
    },
    json={"link": NEW_LINK},
    timeout=15,
)
res.raise_for_status()
data = res.json()
print("编号", data["id"], "短码", data["short_code"])
print("旧链接", data["previous_link"])
print("新链接", data["link"])

# 定时任务每次更换用一个新的 Idempotency-Key，例如 rotate-12-20250101；
# 只有重试同一次更换时才复用同一个值。
"#,
            r#"#!/usr/bin/env bash
set -euo pipefail

BASE="__ORIGIN__"
KEY="mh_你的密钥"
URL_ID=12
NEW_LINK="https://example.com/new-target"

curl -fsS -X POST "$BASE/api/v1/urls/$URL_ID/rotate" \
  -H "Authorization: Bearer $KEY" \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: rotate-12-001" \
  -d "{\"link\":\"$NEW_LINK\"}"
"#,
        ),
        (
            "按编号读取近 7 天统计",
            "按编号读取每天的真人、机器人和访客数，合计在 total 里。days 可以改成 1 到 366。",
            r#"import requests

BASE = "__ORIGIN__"
KEY = "mh_你的密钥"
URL_ID = 12

res = requests.get(
    f"{BASE}/api/v1/urls/{URL_ID}/stats",
    headers={"Authorization": f"Bearer {KEY}"},
    params={"days": 7},
    timeout=15,
)
res.raise_for_status()
data = res.json()

print(data["name"], data["from"], "至", data["to"])
for day in data["days"]:
    print(day["day"], "总访问", day["total"], "真人", day["human"], "机器人", day["bot"])
print("合计", data["total"])
"#,
            r#"#!/usr/bin/env bash
set -euo pipefail

BASE="__ORIGIN__"
KEY="mh_你的密钥"
URL_ID=12

curl -fsS "$BASE/api/v1/urls/$URL_ID/stats?days=7" \
  -H "Authorization: Bearer $KEY"
"#,
        ),
        (
            "按编号编辑或删除",
            "按编号局部修改，只传要改的字段；确认不再需要这条短链时再删除，删除后编号不补号。",
            r#"import requests

BASE = "__ORIGIN__"
KEY = "mh_你的密钥"
URL_ID = 12
headers = {"Authorization": f"Bearer {KEY}"}

res = requests.patch(
    f"{BASE}/api/v1/urls/{URL_ID}",
    headers={**headers, "Idempotency-Key": "edit-12-001"},
    json={"note": "新备注", "transit_layers": 1},
    timeout=15,
)
res.raise_for_status()
print(res.json()["id"], res.json()["note"])

# 确认不再需要这条短链时再删除
res = requests.delete(
    f"{BASE}/api/v1/urls/{URL_ID}",
    headers={**headers, "Idempotency-Key": "delete-12-001"},
    timeout=15,
)
res.raise_for_status()
print(res.json())
"#,
            r#"#!/usr/bin/env bash
set -euo pipefail

BASE="__ORIGIN__"
KEY="mh_你的密钥"
URL_ID=12

curl -fsS -X PATCH "$BASE/api/v1/urls/$URL_ID" \
  -H "Authorization: Bearer $KEY" \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: edit-12-001" \
  -d '{"note":"新备注","transit_layers":1}'

# 确认不再需要这条短链时再删除
curl -fsS -X DELETE "$BASE/api/v1/urls/$URL_ID" \
  -H "Authorization: Bearer $KEY" \
  -H "Idempotency-Key: delete-12-001"
"#,
        ),
    ];

    let mut cards = String::new();
    for (index, (title, description, python, curl)) in scripts.iter().enumerate() {
        cards.push_str(&scenario_card(
            index + 1,
            title,
            description,
            &python.replace("__ORIGIN__", origin),
            &curl.replace("__ORIGIN__", origin),
        ));
    }
    format!(
        r##"<div class="api-scenarios">
<p class="sub">下面每个脚本都是完整的，换成自己的地址、密钥和编号就能运行。脚本里的密钥同样是占位符，不要把自己的密钥提交进仓库。</p>
{cards}
</div>"##,
        cards = cards
    )
}

fn try_forms() -> (String, String) {
    let mut options = String::new();
    let mut forms = String::new();
    for (index, ep) in api_docs::ENDPOINTS.iter().enumerate() {
        options.push_str(&format!(
            r##"<option value="{}">{} {} — {}</option>"##,
            index,
            ep.method,
            esc(ep.path),
            esc(ep.summary)
        ));
        let mut fields = String::new();
        for p in ep.params.iter().filter(|p| p.location == "path") {
            fields.push_str(&format!(
                r##"<div class="form-group"><label class="form-label" for="try-{index}-path-{name}">{name}<span class="form-required">*</span></label><input type="text" class="form-control" id="try-{index}-path-{name}" data-try-path="{name}" value="{example}" autocomplete="off" spellcheck="false"></div>"##,
                index = index,
                name = esc(p.name),
                example = esc(p.example)
            ));
        }
        for p in ep.params.iter().filter(|p| p.location == "query") {
            fields.push_str(&format!(
                r##"<div class="form-group"><label class="form-label" for="try-{index}-query-{name}">{name}</label><input type="text" class="form-control" id="try-{index}-query-{name}" data-try-query="{name}" placeholder="{example}" autocomplete="off" spellcheck="false"></div>"##,
                index = index,
                name = esc(p.name),
                example = esc(p.example)
            ));
        }
        if let Some(body) = ep.body_example {
            fields.push_str(&format!(
                r##"<div class="form-group"><label class="form-label" for="try-{index}-body">JSON 请求体</label><textarea class="form-control code-input" id="try-{index}-body" data-try-body rows="9" spellcheck="false">{body}</textarea></div>"##,
                index = index,
                body = esc(body)
            ));
        }
        if ep.method != "GET" {
            fields.push_str(&format!(
                r##"<div class="form-group"><label class="form-label" for="try-{index}-idem">Idempotency-Key（可选）</label><input type="text" class="form-control" id="try-{index}-idem" data-try-idem placeholder="demo-001" autocomplete="off" spellcheck="false"><div class="form-hint">1 到 64 个字符；重试同一个操作时复用，新的操作换一个。</div></div>"##,
                index = index
            ));
        }
        if fields.is_empty() {
            fields
                .push_str(r##"<p class="sub">这个接口没有路径参数或请求体，直接点「发送」。</p>"##);
        }
        forms.push_str(&format!(
            r##"<div class="try-form" data-try-form="{index}" data-try-method="{method}" data-try-path="{path}" data-try-auth="{auth}" data-try-write="{write}" hidden>{fields}</div>"##,
            index = index,
            method = ep.method,
            path = esc(ep.path),
            auth = ep.auth,
            write = ep.method != "GET",
            fields = fields
        ));
    }
    (options, forms)
}

fn try_tab() -> String {
    let (options, forms) = try_forms();
    format!(
        r##"<div class="try-grid">
<div class="card try-form-card">
<div class="card-header"><h3 class="card-title">发送一次请求</h3><a class="ms-auto sub" href="/api/v1/openapi.json" target="_blank" rel="noopener">openapi.json</a></div>
<div class="card-body">
<div class="form-group"><label class="form-label" for="try-endpoint">接口</label><select id="try-endpoint" class="form-select">{options}</select></div>
<div id="try-fields">{forms}</div>
<div class="form-group"><label class="form-label" for="try-key">API 密钥<span class="form-required">*</span></label><input type="password" id="try-key" class="form-control" autocomplete="new-password" spellcheck="false" placeholder="mh_..."><div class="form-hint">密钥只在浏览器内存里使用，不写入 localStorage，不上传，也不会随页面保存。用完请关闭页面，密钥不会被保存。</div></div>
<div class="form-feedback" id="try-error" role="alert"></div>
<div class="d-flex gap-2 align-items-center mt-3"><button type="button" class="btn btn-primary" id="try-send"><svg class="icon"><use href="#icon-player-play"/></svg>发送</button><span class="sub">写接口发送前会先弹出确认框。</span></div>
</div>
</div>
<div class="card try-result-card">
<div class="card-header"><h3 class="card-title">响应</h3><div class="ms-auto try-meta" id="try-meta" hidden><span class="badge" id="try-status"></span><span class="sub" id="try-time"></span></div></div>
<div class="card-body">
<p class="sub mt-0" id="try-url">发送后在这里显示请求地址、状态码、耗时和响应。</p>
<pre class="code-block try-response" id="try-response" hidden></pre>
</div>
</div>
</div>"##,
        options = options,
        forms = forms
    )
}

pub fn page_body(keys: &[ApiKeyRecord], origin: &str) -> String {
    let keys_pane = format!(
        r##"<div class="alert alert-info"><svg class="icon alert-icon"><use href="#icon-info-circle"/></svg><div class="alert-content">这里创建的密钥同时可用于 API 和 MCP；按这个程序真正需要的接口勾选权限，写权限要明确勾选。</div></div>{}{}"##,
        api_templates::keys_tab(keys),
        api_templates::MODALS
    );
    format!(
        r##"<div class="mcp-tabs" role="tablist">
<button type="button" class="mcp-tab active" data-mcp-tab="start" role="tab">接入说明</button>
<button type="button" class="mcp-tab" data-mcp-tab="reference" role="tab">接口参考</button>
<button type="button" class="mcp-tab" data-mcp-tab="scenarios" role="tab">常见场景</button>
<button type="button" class="mcp-tab" data-mcp-tab="try" role="tab">在线试用</button>
<button type="button" class="mcp-tab" data-mcp-tab="keys" role="tab">调用密钥</button>
<button type="button" class="mcp-tab" data-mcp-tab="calls" role="tab">调用记录</button>
</div>
<div class="mcp-pane" data-mcp-pane="start">{start}</div>
<div class="mcp-pane" data-mcp-pane="reference" hidden>{reference}</div>
<div class="mcp-pane" data-mcp-pane="scenarios" hidden>{scenarios}</div>
<div class="mcp-pane" data-mcp-pane="try" hidden>{trial}</div>
<div class="mcp-pane" data-mcp-pane="keys" hidden>{keys}</div>
<div class="mcp-pane" data-mcp-pane="calls" hidden>{calls}</div>"##,
        start = start_tab(origin),
        reference = reference_tab(origin),
        scenarios = scenarios_tab(origin),
        trial = try_tab(),
        keys = keys_pane,
        calls = api_templates::calls_tab(keys, Some("api")),
    )
}
