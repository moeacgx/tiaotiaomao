//! The nine MCP tools, shared by the stdio command and the remote `/mcp` endpoint. A tool is
//! planned here as one call to `/api/v1` (`plan`) and its answer is turned into a tool result
//! (`outcome`); nothing is stored or checked here, so the API stays the one place the rules and
//! the permissions live. A failure comes back as a result with `isError: true` and a Chinese
//! message.
//!
//! A write tool must carry a `request_id` (1 to 64 characters). It travels to the API as the
//! `Idempotency-Key` header, which makes a retry of the same operation harmless.

use serde_json::{json, Map, Value};

use super::Backend;

pub const READ_URLS: &str = "urls:read";
pub const WRITE_URLS: &str = "urls:write";
pub const READ_STATS: &str = "stats:read";
pub const READ_DOMAINS: &str = "domains:read";

/// The tool every key may call, to check who it is. `tools/list` shows the first name; the
/// other is the pre-rename name, still callable so a configured client keeps working.
pub const CONTEXT_TOOL: &str = "tiaotiaomao_context";
pub const CONTEXT_TOOL_LEGACY: &str = "multihop_context";

fn is_context_tool(name: &str) -> bool {
    name == CONTEXT_TOOL || name == CONTEXT_TOOL_LEGACY
}

/// The permission a tool needs; none for `tiaotiaomao_context`, which every key may call
pub fn required_permission(name: &str) -> Option<&'static str> {
    if is_context_tool(name) {
        return None;
    }
    match name {
        "list_urls" | "get_url" => Some(READ_URLS),
        "create_url" | "update_url" | "rotate_url" | "delete_url" => Some(WRITE_URLS),
        "get_url_stats" => Some(READ_STATS),
        "list_domains" => Some(READ_DOMAINS),
        _ => None,
    }
}

pub fn is_write(name: &str) -> bool {
    matches!(
        name,
        "create_url" | "update_url" | "rotate_url" | "delete_url"
    )
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    let mut properties = match properties {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    let mut required: Vec<&str> = required.to_vec();
    if is_write(name) {
        properties.insert(
            "request_id".to_string(),
            json!({
                "type": "string",
                "minLength": 1,
                "maxLength": 64,
                "description": "本次操作的唯一编号（1 到 64 个字符）。每个新操作用新的值；只有重试同一个操作时才复用，24 小时内相同参数会直接返回第一次的结果，不会重复执行"
            }),
        );
        required.push("request_id");
    }
    json!({
        "name": name,
        "description": description,
        "inputSchema": { "type": "object", "properties": properties, "required": required },
    })
}

/// MCP 和 OpenAPI 共用目标网址输入定义。
pub fn target_schema() -> Value {
    json!({
        "type": "object",
        "required": ["link"],
        "properties": {
            "id": { "type": "integer", "description": "修改已有线路时传目标编号" },
            "link": { "type": "string", "description": "完整的 HTTP 或 HTTPS 网址" },
            "mirrors": { "type": "array", "items": { "type": "string" }, "description": "按顺序填写备用主机名，主域名来自 link。省略沿用原值，空数组清空备用" },
            "weight": { "type": "integer", "minimum": 1, "maximum": 1000, "default": 100 },
            "enabled": { "type": "boolean", "default": true },
            "vpn_required": { "type": "boolean", "description": "中国大陆访客访问前需确认 VPN 提醒。新增默认关闭，修改时省略沿用原值" }
        }
    })
}

fn url_fields() -> Map<String, Value> {
    match json!({
        "name": { "type": "string", "description": "名称" },
        "link": { "type": "string", "description": "目标链接，必须以 http:// 或 https:// 开头" },
        "note": { "type": "string", "description": "备注" },
        "entry_domain": { "type": "string", "description": "入口域名，入口池里「前缀.根域名」的形式，可用 list_domains 查看" },
        "transit_layers": { "type": "integer", "description": "中转层数，默认 2，最少 0" },
        "exit_mode": { "type": "string", "enum": ["direct", "nested"], "description": "出口方式：direct 直接跳到目标链接，nested 在出口域名上嵌套打开" },
        "transit_page_override": { "type": "string", "enum": ["follow", "on", "off"], "description": "中转页面：跟随全局、强制开、强制关" },
        "exit_page_override": { "type": "string", "enum": ["follow", "on", "off"], "description": "出口页面：跟随全局、强制开、强制关" },
        "categories": { "type": "array", "items": { "type": "integer" }, "description": "分类编号列表" },
        "targets": { "type": "array", "items": target_schema(), "description": "按顺序提交完整线路列表" },
        "target_mode": { "type": "string", "enum": ["single", "auto", "board"] },
        "open_mode": { "type": "string", "enum": ["direct", "prefix"] },
        "prefix_length": { "type": "integer", "minimum": 3, "maximum": 8 },
    }) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// Every tool, with its input schema
pub fn list() -> Vec<Value> {
    let id =
        json!({ "type": "integer", "description": "网址编号（后台列表里的「编号」，不是短码）" });
    let mut update = url_fields();
    update.insert("id".to_string(), id.clone());
    vec![
        tool(
            CONTEXT_TOOL,
            "返回当前密钥的名称、权限、过期时间和程序版本（不含密钥本身）。接入后先调用它，核对身份和权限。",
            json!({}),
            &[],
        ),
        tool(
            "list_urls",
            "列出所有网址，返回编号(id)、短码、完整短链、名称、入口域名、目标链接等。可按分类筛选。",
            json!({ "category": { "type": "integer", "description": "只列出这个分类编号下的网址" } }),
            &[],
        ),
        tool("get_url", "按编号查询单个网址。", json!({ "id": id }), &["id"]),
        tool(
            "create_url",
            "新增网址，返回系统分配的编号、短码和完整短链。必填 name、link、entry_domain。",
            Value::Object(url_fields()),
            &["name", "link", "entry_domain"],
        ),
        tool(
            "update_url",
            "按编号修改网址，只改传入的字段，其余保持不变。",
            Value::Object(update),
            &["id"],
        ),
        tool(
            "rotate_url",
            "把编号对应的网址换成新的目标链接，编号和短码不变，返回旧链接 previous_link。",
            json!({ "id": id, "link": { "type": "string", "description": "新的目标链接" } }),
            &["id", "link"],
        ),
        tool(
            "delete_url",
            "按编号删除网址，短链随之失效，不可恢复。",
            json!({ "id": id }),
            &["id"],
        ),
        tool(
            "get_url_stats",
            "查询某个网址最近若干天每天的访问：真人、蜘蛛、独立访客。",
            json!({ "id": id, "days": { "type": "integer", "description": "最近几天，1 到 366，默认 7" } }),
            &["id"],
        ),
        tool(
            "list_domains",
            "列出域名池里的根域名，含入池状态和监测颜色。创建网址时的入口域名从入口池里选。",
            json!({ "pool": { "type": "string", "enum": ["entry", "transit", "exit"], "description": "只看某个池" } }),
            &[],
        ),
    ]
}

/// The tools a key with these permissions may call
pub fn list_for(permissions: &[String]) -> Vec<Value> {
    list()
        .into_iter()
        .filter(|t| {
            let name = t["name"].as_str().unwrap_or("");
            required_permission(name).is_none_or(|p| permissions.iter().any(|x| x == p))
        })
        .collect()
}

fn as_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().trim_start_matches('#').parse().ok(),
        _ => None,
    }
}

fn url_id(args: &Map<String, Value>) -> Result<i64, String> {
    args.get("id")
        .and_then(as_int)
        .filter(|id| *id > 0)
        .ok_or_else(|| "缺少参数 id：需要网址编号（正整数）".to_string())
}

fn optional_int(args: &Map<String, Value>, key: &str) -> Result<Option<i64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => as_int(v)
            .map(Some)
            .ok_or_else(|| format!("参数 {} 必须是整数", key)),
    }
}

/// The request id of a write tool
fn request_id(args: &Map<String, Value>) -> Result<String, String> {
    const HINT: &str = "写入类工具必须带 request_id：1 到 64 个字符的字符串。每个新操作用新的值，只有重试同一个操作时才复用";
    let Some(Value::String(id)) = args.get("request_id") else {
        return Err(format!("缺少 request_id。{}", HINT));
    };
    let len = id.chars().count();
    if id.trim().is_empty() || len > 64 {
        return Err(format!(
            "request_id 不合法（现在是 {} 个字符）。{}",
            len, HINT
        ));
    }
    Ok(id.clone())
}

/// One call to the API
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub method: &'static str,
    pub path: String,
    pub body: Option<Value>,
    /// The `Idempotency-Key` of a write
    pub idempotency_key: Option<String>,
}

fn get(path: String) -> Plan {
    Plan {
        method: "GET",
        path,
        body: None,
        idempotency_key: None,
    }
}

/// What a tool call becomes, or the reason it cannot be made into a call
pub fn plan(name: &str, args: &Value) -> Result<Plan, String> {
    let empty = Map::new();
    let args: &Map<String, Value> = match args {
        Value::Object(map) => map,
        Value::Null => &empty,
        _ => return Err("工具参数必须是 JSON 对象".to_string()),
    };
    let write = |method: &'static str, path: String, body: Option<Value>| {
        Ok(Plan {
            method,
            path,
            body,
            idempotency_key: Some(request_id(args)?),
        })
    };
    // the arguments without the ones that go into the path or the header
    let body_args = || {
        let mut body = args.clone();
        body.remove("id");
        body.remove("request_id");
        body
    };
    match name {
        n if is_context_tool(n) => Ok(get("/api/v1/context".to_string())),
        "list_urls" => Ok(get(match optional_int(args, "category")? {
            Some(c) => format!("/api/v1/urls?category={}", c),
            None => "/api/v1/urls".to_string(),
        })),
        "get_url" => Ok(get(format!("/api/v1/urls/{}", url_id(args)?))),
        "create_url" => write(
            "POST",
            "/api/v1/urls".to_string(),
            Some(Value::Object(body_args())),
        ),
        "update_url" => write(
            "PATCH",
            format!("/api/v1/urls/{}", url_id(args)?),
            Some(Value::Object(body_args())),
        ),
        "rotate_url" => {
            let id = url_id(args)?;
            let link = args
                .get("link")
                .and_then(Value::as_str)
                .ok_or("缺少参数 link：需要新的目标链接")?;
            write(
                "POST",
                format!("/api/v1/urls/{}/rotate", id),
                Some(json!({ "link": link })),
            )
        }
        "delete_url" => write("DELETE", format!("/api/v1/urls/{}", url_id(args)?), None),
        "get_url_stats" => {
            let id = url_id(args)?;
            Ok(get(match optional_int(args, "days")? {
                Some(d) => format!("/api/v1/urls/{}/stats?days={}", id, d),
                None => format!("/api/v1/urls/{}/stats", id),
            }))
        }
        "list_domains" => match args.get("pool") {
            None | Some(Value::Null) => Ok(get("/api/v1/domains".to_string())),
            Some(Value::String(p)) if matches!(p.as_str(), "entry" | "transit" | "exit") => {
                Ok(get(format!("/api/v1/domains?pool={}", p)))
            }
            Some(_) => Err("pool 只能是 entry、transit 或 exit".to_string()),
        },
        other => Err(format!(
            "未知工具「{}」，可用工具：tiaotiaomao_context、list_urls、get_url、create_url、update_url、rotate_url、delete_url、get_url_stats、list_domains",
            other
        )),
    }
}

fn api_error(status: u16, data: &Value) -> String {
    let message = data["error"]["message"].as_str();
    let code = data["error"]["code"].as_str().unwrap_or("error");
    match message {
        Some(message) => format!("操作失败（状态码 {}，{}）：{}", status, code, message),
        None => format!("后台返回了状态码 {}，没有说明原因", status),
    }
}

/// A failed tool result
pub fn failure(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

/// The result of a tool call, from the API's answer: its JSON as text, or `isError` with the reason
pub fn outcome(status: u16, data: &Value) -> Value {
    if (200..300).contains(&status) {
        let text = serde_json::to_string_pretty(data).unwrap_or_default();
        json!({ "content": [{ "type": "text", "text": text }], "isError": false })
    } else {
        failure(&api_error(status, data))
    }
}

/// The result of a `tools/call` made through a backend (the stdio command)
pub fn call(backend: &dyn Backend, name: &str, args: &Value) -> Value {
    let plan = match plan(name, args) {
        Ok(plan) => plan,
        Err(text) => return failure(&text),
    };
    match backend.call(
        plan.method,
        &plan.path,
        plan.body.as_ref(),
        plan.idempotency_key.as_deref(),
    ) {
        Ok((status, data)) => outcome(status, &data),
        Err(text) => failure(&text),
    }
}
