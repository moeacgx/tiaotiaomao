//! One description of `/api/v1`, used by the "API 对接" page and by
//! `GET /api/v1/openapi.json`. The page and the machine-readable document are built from
//! `ENDPOINTS`, so adding an interface in one place cannot leave the other behind.
//!
//! `openapi.json` is public on purpose: it holds only descriptions and examples, never a key
//! or a business record.

use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Map, Value};

use super::pages::public_origin;

/// One path, query or body field of an interface
pub struct Param {
    pub name: &'static str,
    /// `path`, `query` or `body`
    pub location: &'static str,
    /// JSON type: `string`, `integer`, `boolean` or `array`
    pub kind: &'static str,
    pub required: bool,
    pub description: &'static str,
    pub example: &'static str,
    /// Allowed values, when the field is an enum
    pub values: &'static [&'static str],
}

/// One interface of `/api/v1`
pub struct Endpoint {
    pub method: &'static str,
    /// OpenAPI form, with `{id}` where a path parameter goes
    pub path: &'static str,
    /// The path used in examples, with a real-looking number and query string
    pub demo_path: &'static str,
    pub summary: &'static str,
    pub description: &'static str,
    /// The permission the key must hold; `None` means any valid key may call it
    pub permission: Option<&'static str>,
    /// Whether the interface needs a key at all
    pub auth: bool,
    pub params: &'static [Param],
    pub body_example: Option<&'static str>,
    pub success_status: u16,
    pub success_example: &'static str,
    /// The most useful error to show beside the success answer
    pub error_status: u16,
    pub error_example: &'static str,
    pub response_schema: &'static str,
    pub request_schema: Option<&'static str>,
}

const P_ID: Param = Param {
    name: "id",
    location: "path",
    kind: "integer",
    required: true,
    description: "网址编号，就是短链列表里的「编号」，不是短码",
    example: "12",
    values: &[],
};

const P_Q: Param = Param {
    name: "q",
    location: "query",
    kind: "string",
    required: false,
    description: "搜索名称、目标链接、备注和短码，包含这段文字即可",
    example: "activity",
    values: &[],
};

const P_CATEGORY: Param = Param {
    name: "category",
    location: "query",
    kind: "integer",
    required: false,
    description: "只列出这个分类编号下的网址",
    example: "3",
    values: &[],
};

const P_PAGE: Param = Param {
    name: "page",
    location: "query",
    kind: "integer",
    required: false,
    description: "第几页，从 1 开始，默认 1",
    example: "1",
    values: &[],
};

const P_PAGE_SIZE: Param = Param {
    name: "page_size",
    location: "query",
    kind: "integer",
    required: false,
    description: "每页多少条，最多 200；不传或为 0 时返回全部",
    example: "20",
    values: &[],
};

const P_DAYS: Param = Param {
    name: "days",
    location: "query",
    kind: "integer",
    required: false,
    description: "统计最近几天，1 到 366，默认 7，今天也计入",
    example: "7",
    values: &[],
};

const P_POOL: Param = Param {
    name: "pool",
    location: "query",
    kind: "string",
    required: false,
    description: "只看某一个域名池，不传时返回全部",
    example: "entry",
    values: &["entry", "transit", "exit"],
};

const P_NAME: Param = Param {
    name: "name",
    location: "body",
    kind: "string",
    required: true,
    description: "名称",
    example: "活动页",
    values: &[],
};

const P_LINK: Param = Param {
    name: "link",
    location: "body",
    kind: "string",
    required: true,
    description: "目标链接，必须以 http:// 或 https:// 开头",
    example: "https://example.com/spring",
    values: &[],
};

const P_ENTRY: Param = Param {
    name: "entry_domain",
    location: "body",
    kind: "string",
    required: true,
    description: "入口域名，「前缀.入口根域名」的形式，可以先查域名池",
    example: "go.example.com",
    values: &[],
};

const P_NOTE: Param = Param {
    name: "note",
    location: "body",
    kind: "string",
    required: false,
    description: "备注",
    example: "春季活动",
    values: &[],
};

const P_PATCH_NAME: Param = Param {
    name: "name",
    location: "body",
    kind: "string",
    required: false,
    description: "新的名称；不传保持原值",
    example: "活动页",
    values: &[],
};

const P_PATCH_LINK: Param = Param {
    name: "link",
    location: "body",
    kind: "string",
    required: false,
    description: "新的目标链接；不传保持原值",
    example: "https://example.com/spring",
    values: &[],
};

const P_PATCH_ENTRY: Param = Param {
    name: "entry_domain",
    location: "body",
    kind: "string",
    required: false,
    description: "新的入口域名；不传保持原值",
    example: "go.example.com",
    values: &[],
};

const P_LAYERS: Param = Param {
    name: "transit_layers",
    location: "body",
    kind: "integer",
    required: false,
    description: "中转层数，默认 2，最少 0",
    example: "2",
    values: &[],
};

const P_EXIT_MODE: Param = Param {
    name: "exit_mode",
    location: "body",
    kind: "string",
    required: false,
    description: "出口方式：direct 直接跳到目标链接，nested 在出口域名上嵌套打开",
    example: "direct",
    values: &["direct", "nested"],
};

const P_TRANSIT_PAGE: Param = Param {
    name: "transit_page_override",
    location: "body",
    kind: "string",
    required: false,
    description: "中转页面：follow 跟随全局，on 强制开，off 强制关",
    example: "follow",
    values: &["follow", "on", "off"],
};

const P_EXIT_PAGE: Param = Param {
    name: "exit_page_override",
    location: "body",
    kind: "string",
    required: false,
    description: "出口页面：follow 跟随全局，on 强制开，off 强制关",
    example: "follow",
    values: &["follow", "on", "off"],
};

const P_CATEGORIES: Param = Param {
    name: "categories",
    location: "body",
    kind: "array",
    required: false,
    description: "分类编号列表",
    example: "[1]",
    values: &[],
};

const P_ROTATE_LINK: Param = Param {
    name: "link",
    location: "body",
    kind: "string",
    required: true,
    description: "新的目标链接，必须以 http:// 或 https:// 开头；编号和短码保持不变",
    example: "https://example.com/summer",
    values: &[],
};

const P_TARGETS: Param = Param {
    name: "targets",
    location: "body",
    kind: "array",
    required: false,
    description: "按顺序提交完整目标列表。每项必填 link，编辑时带目标 id。mirrors 按顺序填写备用主机名，主域名来自 link，传空数组清空备用。weight 默认 100，enabled 默认 true。vpn_required 表示向中国大陆访客显示 VPN 提醒，新增默认 false。已有目标省略这些设置时沿用原值。省略 targets 保留原列表",
    example: r#"[{"link":"https://a.example.com","mirrors":["b.example.net"],"weight":100,"enabled":true,"vpn_required":true}]"#,
    values: &[],
};

const P_TARGET_MODE: Param = Param {
    name: "target_mode",
    location: "body",
    kind: "string",
    required: false,
    description: "打开方式：single 单网址直接跳转，auto 自动挑可用，board 展示发布页",
    example: "single",
    values: &["single", "auto", "board"],
};

const P_OPEN_MODE: Param = Param {
    name: "open_mode",
    location: "body",
    kind: "string",
    required: false,
    description: "跳转方式：direct 直接打开，prefix 在被点击线路自己的根域名前加随机二级前缀（要求启用的线路全是根域名）",
    example: "direct",
    values: &["direct", "prefix"],
};

const P_PREFIX_LENGTH: Param = Param {
    name: "prefix_length",
    location: "body",
    kind: "integer",
    required: false,
    description: "随机二级前缀的长度，3 到 8，默认 5",
    example: "5",
    values: &[],
};

const ID_PARAMS: &[Param] = &[P_ID];
const LIST_PARAMS: &[Param] = &[P_Q, P_CATEGORY, P_PAGE, P_PAGE_SIZE];
const STATS_PARAMS: &[Param] = &[P_ID, P_DAYS];
const DOMAIN_PARAMS: &[Param] = &[P_POOL];
const CREATE_PARAMS: &[Param] = &[
    P_NAME,
    P_LINK,
    P_ENTRY,
    P_NOTE,
    P_LAYERS,
    P_EXIT_MODE,
    P_TRANSIT_PAGE,
    P_EXIT_PAGE,
    P_CATEGORIES,
    P_TARGETS,
    P_TARGET_MODE,
    P_OPEN_MODE,
    P_PREFIX_LENGTH,
];
const PATCH_PARAMS: &[Param] = &[
    P_PATCH_NAME,
    P_PATCH_LINK,
    P_PATCH_ENTRY,
    P_NOTE,
    P_LAYERS,
    P_EXIT_MODE,
    P_TRANSIT_PAGE,
    P_EXIT_PAGE,
    P_CATEGORIES,
    P_TARGETS,
    P_TARGET_MODE,
    P_OPEN_MODE,
    P_PREFIX_LENGTH,
];
const ROTATE_PARAMS: &[Param] = &[P_ID, P_ROTATE_LINK];

const URL_OBJECT: &str = r#"{
  "id": 12,
  "name": "活动页",
  "link": "https://example.com/spring",
  "note": "春季活动",
  "entry_domain": "go.example.com",
  "entry_pooled": true,
  "short_code": "a1b2c3",
  "short_url": "https://go.example.com/a1b2c3",
  "earlier_short_urls": [],
  "transit_layers": 2,
  "exit_mode": "direct",
  "transit_page_override": "follow",
  "exit_page_override": "follow",
  "categories": [{"id": 1, "name": "活动"}],
  "targets": [{"id": 3, "link": "https://example.com/spring", "mirrors": [], "weight": 100, "enabled": true, "vpn_required": false, "sort_order": 0}],
  "target_mode": "single",
  "open_mode": "direct",
  "prefix_length": 5
}"#;

const ERROR_401: &str = r#"{"error":{"code":"unauthorized","message":"缺少或错误的 API 密钥（也可能已禁用或已过期）"}}"#;
const ERROR_403: &str =
    r#"{"error":{"code":"forbidden","message":"这把密钥没有「urls:write」权限"}}"#;
const ERROR_404: &str =
    r#"{"error":{"code":"not_found","message":"这条短链不存在，可能已被删除"}}"#;
const ERROR_409: &str = r#"{"error":{"code":"conflict","message":"同一把密钥下，相同的 Idempotency-Key 只能重试同一个操作"}}"#;
const ERROR_422: &str =
    r#"{"error":{"code":"invalid","message":"link 必须以 http:// 或 https:// 开头"}}"#;
const ERROR_400: &str = r#"{"error":{"code":"bad_json","message":"请求体不是合法的 JSON，请设置 Content-Type: application/json"}}"#;

pub const ENDPOINTS: &[Endpoint] = &[
    Endpoint {
        method: "GET",
        path: "/api/v1/context",
        demo_path: "/api/v1/context",
        summary: "当前密钥",
        description: "返回这把密钥的名称、权限、过期时间和程序版本，用来核对身份。不会返回密钥本身，任何有效密钥都可以调用。",
        permission: None,
        auth: true,
        params: &[],
        body_example: None,
        success_status: 200,
        success_example: r#"{
  "key_name": "同步脚本",
  "permissions": ["urls:read", "urls:write"],
  "expires_at": null,
  "version": "__VERSION__"
}"#,
        error_status: 401,
        error_example: ERROR_401,
        response_schema: "Context",
        request_schema: None,
    },
    Endpoint {
        method: "GET",
        path: "/api/v1/urls",
        demo_path: "/api/v1/urls?q=activity&category=3&page=1&page_size=20",
        summary: "列出网址",
        description: "按条件列出网址。q 在名称、目标链接、备注和短码里搜索；category 按分类筛选；page 和 page_size 分页，page_size 不传或为 0 时返回全部。",
        permission: Some("urls:read"),
        auth: true,
        params: LIST_PARAMS,
        body_example: None,
        success_status: 200,
        success_example: r#"{
  "total": 1,
  "page": 1,
  "page_size": 20,
  "items": [
    {
      "id": 12,
      "name": "活动页",
      "link": "https://example.com/spring",
      "note": "春季活动",
      "entry_domain": "go.example.com",
      "entry_pooled": true,
      "short_code": "a1b2c3",
      "short_url": "https://go.example.com/a1b2c3",
      "earlier_short_urls": [],
      "transit_layers": 2,
      "exit_mode": "direct",
      "transit_page_override": "follow",
      "exit_page_override": "follow",
      "categories": [{"id": 1, "name": "活动"}]
    }
  ]
}"#,
        error_status: 403,
        error_example: ERROR_403,
        response_schema: "UrlList",
        request_schema: None,
    },
    Endpoint {
        method: "POST",
        path: "/api/v1/urls",
        demo_path: "/api/v1/urls",
        summary: "新增网址",
        description: "新增一条网址，返回系统分配的编号、短码和完整短链。name、link、entry_domain 必填，其余字段可以省略。",
        permission: Some("urls:write"),
        auth: true,
        params: CREATE_PARAMS,
        body_example: Some(
            r#"{
  "name": "活动页",
  "link": "https://example.com/spring",
  "entry_domain": "go.example.com",
  "note": "春季活动",
  "transit_layers": 2,
  "exit_mode": "direct",
  "transit_page_override": "follow",
  "exit_page_override": "follow",
  "categories": [1]
}"#,
        ),
        success_status: 201,
        success_example: URL_OBJECT,
        error_status: 422,
        error_example: ERROR_422,
        response_schema: "Url",
        request_schema: Some("UrlCreate"),
    },
    Endpoint {
        method: "GET",
        path: "/api/v1/urls/{id}",
        demo_path: "/api/v1/urls/12",
        summary: "查询单条网址",
        description: "按编号查询一条网址的完整信息，包括短码、完整短链、入口域名、中转层数和分类。",
        permission: Some("urls:read"),
        auth: true,
        params: ID_PARAMS,
        body_example: None,
        success_status: 200,
        success_example: URL_OBJECT,
        error_status: 404,
        error_example: ERROR_404,
        response_schema: "Url",
        request_schema: None,
    },
    Endpoint {
        method: "PATCH",
        path: "/api/v1/urls/{id}",
        demo_path: "/api/v1/urls/12",
        summary: "局部修改网址",
        description: "按编号修改网址，只改传入的字段，其余字段保持原值。分类列表只在传入 categories 时替换。",
        permission: Some("urls:write"),
        auth: true,
        params: PATCH_PARAMS,
        body_example: Some(r#"{"note":"夏季活动","transit_layers":1}"#),
        success_status: 200,
        success_example: URL_OBJECT,
        error_status: 422,
        error_example: ERROR_422,
        response_schema: "Url",
        request_schema: Some("UrlPatch"),
    },
    Endpoint {
        method: "DELETE",
        path: "/api/v1/urls/{id}",
        demo_path: "/api/v1/urls/12",
        summary: "删除网址",
        description: "按编号删除网址。删除后编号不会补号，原短码也不会再分配。",
        permission: Some("urls:write"),
        auth: true,
        params: ID_PARAMS,
        body_example: None,
        success_status: 200,
        success_example: r#"{"deleted":true,"id":12}"#,
        error_status: 404,
        error_example: ERROR_404,
        response_schema: "DeleteResult",
        request_schema: None,
    },
    Endpoint {
        method: "POST",
        path: "/api/v1/urls/{id}/rotate",
        demo_path: "/api/v1/urls/12/rotate",
        summary: "更换目标链接",
        description: "把目标链接换成新的，编号和短码都不变，返回的 previous_link 是原来的目标链接。适合定时更换落地页。",
        permission: Some("urls:write"),
        auth: true,
        params: ROTATE_PARAMS,
        body_example: Some(r#"{"link":"https://example.com/summer"}"#),
        success_status: 200,
        success_example: r#"{
  "id": 12,
  "name": "活动页",
  "link": "https://example.com/summer",
  "note": "夏季活动",
  "entry_domain": "go.example.com",
  "entry_pooled": true,
  "short_code": "a1b2c3",
  "short_url": "https://go.example.com/a1b2c3",
  "earlier_short_urls": [],
  "transit_layers": 1,
  "exit_mode": "direct",
  "transit_page_override": "follow",
  "exit_page_override": "follow",
  "categories": [{"id": 1, "name": "活动"}],
  "previous_link": "https://example.com/spring",
  "rotated": true
}"#,
        error_status: 422,
        error_example: ERROR_422,
        response_schema: "RotateResult",
        request_schema: Some("RotateRequest"),
    },
    Endpoint {
        method: "GET",
        path: "/api/v1/urls/{id}/stats",
        demo_path: "/api/v1/urls/12/stats?days=7",
        summary: "读取访问统计",
        description: "按编号读取最近 days 天的每日访问量，默认 7 天，最多 366 天，今天也计入。日期按运营者设置的时区切分。",
        permission: Some("stats:read"),
        auth: true,
        params: STATS_PARAMS,
        body_example: None,
        success_status: 200,
        success_example: r#"{
  "id": 12,
  "name": "活动页",
  "timezone": "UTC+08:00",
  "from": "2025-01-01",
  "to": "2025-01-07",
  "days": [
    {"day": "2025-01-01", "human": 10, "bot": 2, "visitors": 8, "total": 12}
  ],
  "total": {"total": 12, "human": 10, "bot": 2, "visitors": 8}
}"#,
        error_status: 404,
        error_example: ERROR_404,
        response_schema: "UrlStats",
        request_schema: None,
    },
    Endpoint {
        method: "GET",
        path: "/api/v1/domains",
        demo_path: "/api/v1/domains?pool=entry",
        summary: "列出域名池",
        description: "列出域名池里的根域名，可按 pool 只看入口、中转或出口池。pooled 表示这个根域名当前能不能参与抽取。",
        permission: Some("domains:read"),
        auth: true,
        params: DOMAIN_PARAMS,
        body_example: None,
        success_status: 200,
        success_example: r#"{
  "total": 1,
  "items": [
    {
      "root_domain": "example.com",
      "pool": "entry",
      "prefix": "go",
      "note": "主入口",
      "color": "green",
      "reason": null,
      "pooled": true,
      "last_checked": 1735689600,
      "cloudflare_status": "ok"
    }
  ]
}"#,
        error_status: 403,
        error_example: ERROR_403,
        response_schema: "DomainList",
        request_schema: None,
    },
    Endpoint {
        method: "GET",
        path: "/api/v1/openapi.json",
        demo_path: "/api/v1/openapi.json",
        summary: "接口文档",
        description: "这份 OpenAPI 3.0 文档，包含认证方式、全部路径、参数、响应和错误结构。不需要密钥，也不含任何密钥或业务数据，可以直接交给代码生成工具。",
        permission: None,
        auth: false,
        params: &[],
        body_example: None,
        success_status: 200,
        success_example: r#"{
  "openapi": "3.0.3",
  "info": {"title": "跳跳猫 TiaoTiaoMao 对外 API", "version": "__VERSION__"},
  "paths": {"/api/v1/urls": {"get": {"summary": "列出网址"}}}
}"#,
        error_status: 500,
        error_example: r#"{"error":{"code":"internal","message":"数据库操作失败，请查看服务日志"}}"#,
        response_schema: "OpenApi",
        request_schema: None,
    },
];

/// The three ready-to-run examples of one interface
pub struct Examples {
    pub curl: String,
    pub python: String,
    pub javascript: String,
}

fn headers(ep: &Endpoint) -> Vec<String> {
    let mut out = Vec::new();
    if ep.auth {
        out.push("Authorization: Bearer mh_你的密钥".to_string());
    }
    if ep.method != "GET" && ep.auth {
        out.push("Idempotency-Key: demo-001".to_string());
    }
    if ep.body_example.is_some() {
        out.push("Content-Type: application/json".to_string());
    }
    out
}

/// Examples for one interface. The base address is the caller's own site and the key is a
/// placeholder, so the page never carries a real key.
pub fn examples(ep: &Endpoint, origin: &str) -> Examples {
    let url = format!("{}{}", origin, ep.demo_path);
    let headers = headers(ep);

    let mut curl = format!("curl -X {} \"{}\"", ep.method, url);
    for h in &headers {
        curl.push_str(&format!(" \\\n  -H \"{}\"", h));
    }
    if let Some(body) = ep.body_example {
        curl.push_str(&format!(" \\\n  -d '{}'", body));
    }

    let mut python = String::from("import requests\n\n");
    python.push_str(&format!("url = \"{}\"\n", url));
    if !headers.is_empty() {
        python.push_str("headers = {\n");
        for h in &headers {
            if let Some((name, value)) = h.split_once(": ") {
                python.push_str(&format!("    \"{}\": \"{}\",\n", name, value));
            }
        }
        python.push_str("}\n");
    }
    if let Some(body) = ep.body_example {
        python.push_str(&format!("body = {}\n", body));
    }
    python.push('\n');
    let headers_arg = if headers.is_empty() {
        ""
    } else {
        ", headers=headers"
    };
    let body_arg = if ep.body_example.is_some() {
        ", json=body"
    } else {
        ""
    };
    python.push_str(&format!(
        "res = requests.request(\"{}\", url{}{}, timeout=15)\n",
        ep.method, headers_arg, body_arg
    ));
    python.push_str("print(res.status_code)\nprint(res.json())\n");

    let mut javascript = format!("const url = \"{}\";\n", url);
    if !headers.is_empty() {
        javascript.push_str("const headers = {\n");
        for h in &headers {
            if let Some((name, value)) = h.split_once(": ") {
                javascript.push_str(&format!("  \"{}\": \"{}\",\n", name, value));
            }
        }
        javascript.push_str("};\n");
    }
    if let Some(body) = ep.body_example {
        javascript.push_str(&format!("const body = {};\n", body));
    }
    javascript.push('\n');
    javascript.push_str("const res = await fetch(url, {\n");
    javascript.push_str(&format!("  method: \"{}\"", ep.method));
    if !headers.is_empty() {
        javascript.push_str(",\n  headers: headers");
    }
    if ep.body_example.is_some() {
        javascript.push_str(",\n  body: JSON.stringify(body)");
    }
    javascript.push_str("\n});\n");
    javascript.push_str("console.log(res.status, await res.json());\n");

    Examples {
        curl,
        python,
        javascript,
    }
}

/// An example with `__VERSION__` filled in
pub fn example_text(text: &str) -> String {
    text.replace("__VERSION__", crate::update::CURRENT_VERSION)
}

fn example_value(text: &str) -> Value {
    let text = example_text(text);
    serde_json::from_str(&text).unwrap_or_else(|_| json!(text))
}

fn error_description(code: u16) -> &'static str {
    match code {
        400 => "请求体不是合法的 JSON（bad_json）",
        401 => "密钥缺失、错误、已禁用或已过期（unauthorized）",
        403 => "这把密钥没有所需的权限（forbidden）",
        404 => "网址或接口不存在（not_found）",
        409 => "同一个 Idempotency-Key 用于了另一个操作，或名称冲突（conflict）",
        422 => "参数不合法（invalid）",
        500 => "服务内部错误（internal）",
        _ => "错误",
    }
}

fn tag_for(ep: &Endpoint) -> &'static str {
    if ep.path.contains("/stats") {
        "统计"
    } else if ep.path.contains("/domains") {
        "域名"
    } else if ep.path.contains("/urls") {
        "网址"
    } else if ep.path.contains("openapi") {
        "文档"
    } else {
        "密钥"
    }
}

fn operation_id(ep: &Endpoint) -> String {
    let tail = ep
        .path
        .trim_start_matches("/api/v1/")
        .trim_start_matches('/');
    let clean: String = tail
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("{}_{}", ep.method.to_ascii_lowercase(), clean)
}

fn param_json(p: &Param) -> Value {
    let mut schema = json!({ "type": p.kind });
    if p.kind == "array" {
        schema = json!({ "type": "array", "items": { "type": "integer" } });
    }
    if !p.values.is_empty() {
        schema["enum"] = json!(p.values);
    }
    let mut out = json!({
        "name": p.name,
        "in": p.location,
        "required": p.required,
        "description": p.description,
        "schema": schema,
        "example": p.example,
    });
    if p.location == "body" {
        // body fields describe a schema, not a header/query parameter
        out = json!({
            "type": p.kind,
            "description": p.description,
            "example": p.example,
        });
        if p.kind == "array" {
            let items = if p.name == "targets" {
                crate::mcp::tools::target_schema()
            } else {
                json!({ "type": "integer" })
            };
            out = json!({
                "type": "array",
                "items": items,
                "description": p.description,
                "example": serde_json::from_str::<Value>(p.example).unwrap_or(Value::Null),
            });
        }
        if !p.values.is_empty() {
            out["enum"] = json!(p.values);
        }
    }
    out
}

fn body_schema(name: &str, ep: &Endpoint) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for p in ep.params.iter().filter(|p| p.location == "body") {
        properties.insert(p.name.to_string(), param_json(p));
        if p.required {
            required.push(json!(p.name));
        }
    }
    json!({
        "type": "object",
        "description": name,
        "properties": properties,
        "required": required,
    })
}

fn component_schemas() -> Value {
    let url_props = json!({
        "id": {"type": "integer", "description": "网址编号，就是 urls.id；删除后不补号，和短码并存"},
        "name": {"type": "string", "description": "名称"},
        "link": {"type": "string", "description": "目标链接"},
        "targets": param_json(&P_TARGETS),
        "target_mode": param_json(&P_TARGET_MODE),
        "note": {"type": "string", "nullable": true, "description": "备注"},
        "entry_domain": {"type": "string", "description": "入口域名，「前缀.根域名」"},
        "entry_pooled": {"type": "boolean", "description": "入口根域名当前是否在入口池里；不在时短链暂时打不开"},
        "short_code": {"type": "string", "nullable": true, "description": "短码，和编号并存"},
        "short_url": {"type": "string", "nullable": true, "description": "完整短链"},
        "earlier_short_urls": {"type": "array", "items": {"type": "string"}, "description": "早期入口下发过的短链，继续可用"},
        "transit_layers": {"type": "integer", "description": "中转层数"},
        "exit_mode": {"type": "string", "enum": ["direct", "nested"], "description": "出口方式"},
        "transit_page_override": {"type": "string", "enum": ["follow", "on", "off"], "description": "中转页面"},
        "exit_page_override": {"type": "string", "enum": ["follow", "on", "off"], "description": "出口页面"},
        "categories": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "id": {"type": "integer"},
                    "name": {"type": "string"}
                }
            },
            "description": "所属分类"
        }
    });
    let create = {
        let mut p = url_props.clone();
        if let Some(m) = p.as_object_mut() {
            for key in [
                "id",
                "entry_pooled",
                "short_code",
                "short_url",
                "earlier_short_urls",
            ] {
                m.remove(key);
            }
        }
        json!({
            "type": "object",
            "description": "新增网址的请求体",
            "properties": p,
            "required": ["name", "link", "entry_domain"],
        })
    };
    let patch = {
        let mut p = url_props.clone();
        if let Some(m) = p.as_object_mut() {
            for key in [
                "id",
                "entry_pooled",
                "short_code",
                "short_url",
                "earlier_short_urls",
            ] {
                m.remove(key);
            }
        }
        json!({
            "type": "object",
            "description": "局部修改的请求体，只改传入的字段",
            "properties": p,
        })
    };
    json!({
        "Url": {
            "type": "object",
            "description": "一条网址",
            "properties": url_props
        },
        "UrlCreate": create,
        "UrlPatch": patch,
        "UrlList": {
            "type": "object",
            "description": "一页网址",
            "properties": {
                "total": {"type": "integer", "description": "符合筛选条件的总数"},
                "page": {"type": "integer", "description": "当前页，从 1 开始"},
                "page_size": {"type": "integer", "description": "每页条数；0 表示返回全部"},
                "items": {"type": "array", "items": {"$ref": "#/components/schemas/Url"}}
            }
        },
        "RotateRequest": {
            "type": "object",
            "description": "更换目标链接的请求体",
            "properties": {
                "link": {"type": "string", "description": "新的目标链接，必须以 http:// 或 https:// 开头"}
            },
            "required": ["link"]
        },
        "RotateResult": {
            "allOf": [
                {"$ref": "#/components/schemas/Url"},
                {
                    "type": "object",
                    "properties": {
                        "previous_link": {"type": "string", "description": "换之前的目标链接"},
                        "rotated": {"type": "boolean", "description": "固定为 true"}
                    }
                }
            ]
        },
        "DeleteResult": {
            "type": "object",
            "properties": {
                "deleted": {"type": "boolean"},
                "id": {"type": "integer"}
            }
        },
        "Context": {
            "type": "object",
            "description": "当前密钥的身份和权限，不含密钥本身",
            "properties": {
                "key_name": {"type": "string"},
                "permissions": {"type": "array", "items": {"type": "string"}},
                "expires_at": {"type": "integer", "nullable": true, "description": "Unix 秒；null 表示不过期"},
                "version": {"type": "string"}
            }
        },
        "Domain": {
            "type": "object",
            "description": "域名池里的一个根域名",
            "properties": {
                "root_domain": {"type": "string"},
                "pool": {"type": "string", "enum": ["entry", "transit", "exit"]},
                "prefix": {"type": "string", "nullable": true},
                "note": {"type": "string", "nullable": true},
                "color": {"type": "string", "nullable": true, "description": "监测颜色"},
                "reason": {"type": "string", "nullable": true, "description": "不能参与抽取的原因"},
                "pooled": {"type": "boolean", "description": "当前是否可以参与抽取"},
                "last_checked": {"type": "integer", "nullable": true, "description": "最近一次拨测的 Unix 秒"},
                "cloudflare_status": {"type": "string", "nullable": true}
            }
        },
        "DomainList": {
            "type": "object",
            "properties": {
                "total": {"type": "integer"},
                "items": {"type": "array", "items": {"$ref": "#/components/schemas/Domain"}}
            }
        },
        "Bucket": {
            "type": "object",
            "properties": {
                "total": {"type": "integer", "description": "human + bot"},
                "human": {"type": "integer"},
                "bot": {"type": "integer"},
                "visitors": {"type": "integer", "description": "按天去重后相加的访客数"}
            }
        },
        "StatsDay": {
            "type": "object",
            "properties": {
                "day": {"type": "string", "description": "YYYY-MM-DD"},
                "human": {"type": "integer"},
                "bot": {"type": "integer"},
                "visitors": {"type": "integer"},
                "total": {"type": "integer"}
            }
        },
        "UrlStats": {
            "type": "object",
            "properties": {
                "id": {"type": "integer"},
                "name": {"type": "string"},
                "timezone": {"type": "string"},
                "from": {"type": "string"},
                "to": {"type": "string"},
                "days": {"type": "array", "items": {"$ref": "#/components/schemas/StatsDay"}},
                "total": {"$ref": "#/components/schemas/Bucket"}
            }
        },
        "Error": {
            "type": "object",
            "description": "统一的错误结构",
            "properties": {
                "error": {
                    "type": "object",
                    "properties": {
                        "code": {
                            "type": "string",
                            "enum": ["bad_json", "unauthorized", "forbidden", "not_found", "conflict", "invalid", "internal"]
                        },
                        "message": {"type": "string", "description": "中文说明"}
                    },
                    "required": ["code", "message"]
                }
            },
            "required": ["error"]
        },
        "OpenApi": {
            "type": "object",
            "description": "OpenAPI 3.0 文档"
        }
    })
}

/// The OpenAPI 3.0 document of `/api/v1`
pub fn document(origin: &str) -> Value {
    let mut paths: Map<String, Value> = Map::new();
    for ep in ENDPOINTS {
        let mut responses = Map::new();
        responses.insert(
            ep.success_status.to_string(),
            json!({
                "description": "成功",
                "content": {
                    "application/json": {
                        "schema": {"$ref": format!("#/components/schemas/{}", ep.response_schema)},
                        "example": example_value(ep.success_example)
                    }
                }
            }),
        );
        let mut error_codes = vec![ep.error_status];
        if ep.auth {
            error_codes.push(401);
            if ep.permission.is_some() {
                error_codes.push(403);
            }
        }
        error_codes.push(500);
        error_codes.sort_unstable();
        error_codes.dedup();
        for code in error_codes {
            responses.insert(
                code.to_string(),
                json!({
                    "description": error_description(code),
                    "content": {
                        "application/json": {
                            "schema": {"$ref": "#/components/schemas/Error"},
                            "example": match code {
                                400 => example_value(ERROR_400),
                                401 => example_value(ERROR_401),
                                403 => example_value(ERROR_403),
                                404 => example_value(ERROR_404),
                                409 => example_value(ERROR_409),
                                422 => example_value(ERROR_422),
                                _ => example_value(ep.error_example),
                            }
                        }
                    }
                }),
            );
        }

        let parameters: Vec<Value> = ep
            .params
            .iter()
            .filter(|p| p.location != "body")
            .map(param_json)
            .collect();

        let mut op = json!({
            "tags": [tag_for(ep)],
            "summary": ep.summary,
            "description": ep.description,
            "operationId": operation_id(ep),
            "responses": responses,
        });
        if !parameters.is_empty() {
            op["parameters"] = json!(parameters);
        }
        if ep.auth {
            op["security"] = json!([{"bearerAuth": []}, {"apiKeyAuth": []}]);
        } else {
            op["security"] = json!([]);
        }
        match ep.permission {
            Some(permission) => op["x-permission"] = json!(permission),
            None => op["x-permission"] = json!("none"),
        }
        if let Some(schema) = ep.request_schema {
            let required = ep.method != "PATCH";
            let body = if schema == "UrlCreate" || schema == "UrlPatch" {
                body_schema(ep.summary, ep)
            } else {
                json!({"$ref": format!("#/components/schemas/{}", schema)})
            };
            op["requestBody"] = json!({
                "required": required,
                "content": {"application/json": {"schema": body}}
            });
        }

        let entry = paths
            .entry(ep.path.to_string())
            .or_insert_with(|| json!({}));
        entry[ep.method.to_ascii_lowercase()] = op;
    }

    json!({
        "openapi": "3.0.3",
        "info": {
            "title": "跳跳猫 TiaoTiaoMao 对外 API",
            "version": crate::update::CURRENT_VERSION,
            "description": "用密钥调用跳跳猫管理后台的网址接口：新增、查询、修改、删除、更换目标链接、读取访问统计和域名池。\n\n认证：把密钥放在 Authorization: Bearer <密钥> 或 X-API-Key: <密钥>，密钥在后台「API 与 MCP」的「调用密钥」里创建。\n\n权限：urls:read 管列出和查询，urls:write 管新增、修改、删除和更换链接，stats:read 管访问统计，domains:read 管域名池。没有权限返回 403。\n\n错误：统一是 {\"error\":{\"code\":\"...\",\"message\":\"...\"}}。401 unauthorized、403 forbidden、404 not_found、409 conflict、422 invalid、400 bad_json、500 internal。\n\n幂等：写接口可以带 Idempotency-Key（1 到 64 个字符）。同一把密钥、同一个键，24 小时内参数相同会直接返回第一次的结果；参数不同返回 409。\n\n网址编号：就是 urls.id，自增，删除后不补号；短码是另一件事，和编号并存。"
        },
        "servers": [{"url": origin, "description": "本站后台地址"}],
        "tags": [
            {"name": "网址", "description": "短链的增删改查和更换目标链接"},
            {"name": "统计", "description": "按编号读取访问量"},
            {"name": "域名", "description": "三个域名池"},
            {"name": "密钥", "description": "当前密钥的身份和权限"},
            {"name": "文档", "description": "本 OpenAPI 文档"}
        ],
        "paths": paths,
        "components": {
            "securitySchemes": {
                "bearerAuth": {
                    "type": "http",
                    "scheme": "bearer",
                    "description": "Authorization: Bearer <密钥>"
                },
                "apiKeyAuth": {
                    "type": "apiKey",
                    "in": "header",
                    "name": "X-API-Key",
                    "description": "X-API-Key: <密钥>"
                }
            },
            "schemas": component_schemas()
        }
    })
}

/// `GET /api/v1/openapi.json` — no key needed, no secret inside
pub async fn openapi(headers: HeaderMap) -> Json<Value> {
    Json(document(&public_origin(&headers)))
}
