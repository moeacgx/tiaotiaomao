# 跳跳猫 TiaoTiaoMao

<img src="docs/images/tiaotiaomao-banner.webp" alt="跳跳猫 · 自托管短链管理，一只橘白猫跃过三个链环" width="100%" />

**跳跳猫** 是一款基于 **Rust、Axum 和 SQLite** 的自托管短链管理工具。每条短链都有固定的入口地址。网站迁移时，在后台更换目标网址，已经印在海报上的二维码和分享出去的链接仍然有效。

<p align="center">
  <a href="https://github.com/moeacgx/tiaotiaomao/releases/latest"><img src="https://img.shields.io/github/v/release/moeacgx/tiaotiaomao?style=for-the-badge&amp;logo=github&amp;label=Release&amp;color=6549db" alt="GitHub 最新版本" /></a>
  <img src="https://img.shields.io/badge/Rust-Axum-20232a?style=for-the-badge&amp;logo=rust&amp;logoColor=white" alt="Rust 与 Axum" />
  <img src="https://img.shields.io/badge/SQLite-003b57?style=for-the-badge&amp;logo=sqlite&amp;logoColor=white" alt="SQLite" />
  <a href="https://github.com/moeacgx/tiaotiaomao/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/moeacgx/tiaotiaomao/ci.yml?branch=main&amp;style=for-the-badge&amp;label=CI" alt="主分支持续集成状态" /></a>
</p>

<p align="center">
  <a href="#快速开始"><b>快速开始</b></a> ·
  <a href="#创建第一条短链">创建第一条短链</a> ·
  <a href="#部署配置">部署配置</a> ·
  <a href="#api-与-mcp">API 与 MCP</a> ·
  <a href="#版本更新">版本更新</a> ·
  <a href="#文档索引">文档索引</a>
</p>

## 核心功能

- **短链管理**　按编号、名称、短码或目标网址搜索。批量调整分类或替换网址时，可以逐条预览改动。
- **多线路与备用域名**　可按权重和可用性自动选线，也可以在最后一跳让访客手动选择。切换同站备用域名时保留路径、查询参数和片段。
- **域名调度**　入口使用固定主机名，每次访问时重新选择中转和出口。支持手动接入、Cloudflare 自动接入和域名拨测。
- **访问分析**　按短链或入口域名查看真人访问、蜘蛛访问和独立访客。首页展示访问趋势和最近访客，一次访问经过多次跳转只计一次。
- **自动化**　脚本通过 HTTP API 管理短链，AI 客户端通过 MCP 调用工具。两者共用密钥、权限和调用记录。

## 快速开始

管理后台、跳转服务和插件都编译在 `tiaotiaomao` 中，数据保存在 SQLite。只体验后台时，在本机启动程序即可。对外发布短链还需一个能配置 DNS 的域名。

### 下载 Linux 版

[最新版本](https://github.com/moeacgx/tiaotiaomao/releases/latest)提供 Linux x86_64（glibc）安装包。在空目录中用 Bash 下载并校验，看到校验结果为 `OK` 后再启动。

```bash
release=https://github.com/moeacgx/tiaotiaomao/releases/latest/download
archive=tiaotiaomao-linux-x86_64.tar.gz
curl -fLO "$release/$archive"
curl -fLO "$release/SHA256SUMS"
sha256sum --check --ignore-missing SHA256SUMS && tar -xzf "$archive"
```

<details>
<summary>从源码编译（含 Windows）</summary>

安装 Rust 稳定版和本机 C 编译工具链。SQLite 随程序一起编译。

```bash
git clone https://github.com/moeacgx/tiaotiaomao.git
cd tiaotiaomao
cargo build --locked --release --bin tiaotiaomao
```

编译产物在 `target/release/`。Linux 下进入该目录后按下文启动。Windows 下在项目根目录用 PowerShell 7.1 或更高版本运行以下命令，然后打开下文的登录地址。

```powershell
$env:ADMIN_PASSWORD = Read-Host '设置初始管理员密码' -MaskInput
$env:ADMIN_COOKIE_SECURE = 'false'
.\target\release\tiaotiaomao.exe
```

</details>

### 首次登录

在程序所在目录运行以下 Bash 命令。密码在输入时隐藏，`ADMIN_COOKIE_SECURE=false` 仅用于本机 HTTP 调试。通过 HTTPS 部署时使用默认值 `true`。

```bash
read -rsp '设置初始管理员密码 ' ADMIN_PASSWORD
echo
ADMIN_PASSWORD="${ADMIN_PASSWORD:?请输入非空密码}" ADMIN_COOKIE_SECURE=false ./tiaotiaomao
```

打开 <http://127.0.0.1:3000/admin/login>，用 `admin` 和刚才输入的密码登录。首次在 **账号设置** 保存用户名或密码后，程序会从数据库读取账号信息，所有设备需重新登录。在此之前，每次启动都要提供 `ADMIN_PASSWORD`。

## 创建第一条短链

只需一个入口域名就能发布短链。下面以 `go.example.com` 为例，实际配置时换成自己的域名。

1. 在 **域名池** 选择 **入口池**，填写根域名 `example.com` 和入口前缀 `go`，点击 **添加并配置接入**。保存后前缀固定。
2. 打开 **域名接入**，将 `go.example.com` 解析到服务器。在宝塔或 Nginx 配置 HTTPS 证书，反向代理到 `http://127.0.0.1:3000` 并保留原始 `Host`。
3. 点击 **验证域名**。状态从「待验证」变为「可用」后，进入 **短链 → 新建短链**。
4. 填写名称和完整目标网址，选择刚验证的入口域名，打开方式选 **单网址**。保存后复制 **最终访问地址**，例如 `https://go.example.com/k7mt9p3`。

打开短链，确认能到达目标页。在 **短链** 列表点击复制按钮右侧的二维码图标，即可在电脑或手机上查看二维码、复制完整短链。

二维码在浏览器本地生成，内容是入口短链。以后在 **短链 → 编辑** 更换目标网址，原短链和已分享的二维码都会指向新地址。

> 二维码功能在 v1.8.0 之后加入。使用 v1.8.0 安装包时，可按上文的「从源码编译」步骤体验该功能。

### 中转和出口如何工作

以单网址直接跳转为例，**入口固定，中转和出口可选**。每次访问都会重新选择可用的中转和出口域名。

```mermaid
flowchart LR
    A["固定入口"] -->|有可用中转且层数大于 0| B["逐层中转"]
    A -->|跳过中转| C{"有可用出口？"}
    B --> C
    C -->|有| D["出口域名"]
    C -->|无| E["目标网址"]
    D --> E
```

每条短链默认中转 2 层，可设为 0。出口单独计算。接入中转或出口时，DNS、反代和 HTTPS 证书都要覆盖 `*.根域名`，以便每次使用随机子域。详见[域名接入](docs/spec.md#域名接入)和[跳转规则](docs/spec.md#一次访问)。

## 部署配置

程序的监听地址用于接收反代转发的请求，公网地址用于生成短链和验证域名。例如 Nginx 对外提供 HTTPS 443 时，程序仍可监听本机的 3000 端口。

| 环境变量 | 默认值 | 用途 |
| --- | --- | --- |
| `ADMIN_USERNAME` | `admin` | 初始管理员用户名 |
| `ADMIN_PASSWORD` | 首次保存账号前必填 | 初始管理员密码 |
| `ADMIN_COOKIE_SECURE` | `true` | 仅通过 HTTPS 发送后台会话 Cookie |
| `TIAOTIAOMAO_BIND` | `127.0.0.1` | 服务监听地址 |
| `TIAOTIAOMAO_PORT` | `3000` | 服务监听端口 |
| `TIAOTIAOMAO_PUBLIC_SCHEME` | `https` | 公网访问协议，可改为 `http` |
| `TIAOTIAOMAO_PUBLIC_PORT` | 协议默认端口 | 公网访问端口，标准端口在短链中省略 |
| `TIAOTIAOMAO_DB_PATH` | `./tiaotiaomao.db` | SQLite 数据库路径，相对路径以启动目录为准 |
| `TIAOTIAOMAO_SESSION_HOURS` | `168` | 后台会话闲置超时时长（小时） |

长期部署建议将 `TIAOTIAOMAO_DB_PATH` 设为固定的绝对路径。账号、短链、域名、插件配置、统计和有效会话都保存在同一个数据库中。普通重启会保留有效会话。

<details>
<summary>Nginx 反向代理与 Cloudflare 接入</summary>

在已配置域名和证书的 Nginx 站点中，将请求转发给同机的跳跳猫。程序按 `Host` 识别入口和后续每一跳。

```nginx
location / {
    proxy_pass http://127.0.0.1:3000;
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
}
```

也可以在 **插件管理 → Cloudflare** 填写 API 令牌、账号 ID 和源站 IP，再在 **域名接入** 选择 **Cloudflare 自动接入**。插件配置代理 DNS 记录和灵活 SSL 模式，确认边缘证书后再验证公网回源。若提示切换 NS，请在域名注册商处修改后重试。

灵活模式下，访客到 Cloudflare 使用 HTTPS，Cloudflare 到源站使用明文 HTTP。源站需将 **80 端口** 的请求转发给跳跳猫并保留 `Host`。后台插件设置优先于环境变量，保存后下次调用即生效。详见 [Cloudflare 插件](docs/plugins/cloudflare.md)。

</details>

### 目标网址访问前提醒

在短链的目标线路上勾选 **需 VPN 打开** 后，选中该线路的中国大陆公网访客会先看到目标域名，点击 **继续访问** 后跳转。在 **全局开关** 保存可选的 **VPN 购买链接**，提醒页会显示 **获取 VPN**，在新标签页打开。清空并保存即可隐藏该按钮。

<details>
<summary>配置访客地址和地区识别</summary>

访问提醒和浏览统计共用访客地址。修改环境变量后重启服务。

- **宝塔或 Nginx 反代**。将 `TIAOTIAOMAO_TRUSTED_PROXIES` 设为直接连接程序的反代 CIDR，默认留空。同机示例为 `127.0.0.1/32,::1/128`。按上面的配置覆盖 `X-Real-IP`，避免透传访客填写的同名请求头。
- **Cloudflare 回源**。启用 IP 地理位置并保留 `CF-Connecting-IP` 和 `CF-IPCountry`。程序核对上一跳属于 Cloudflare 官方网段后才读取这两个头。中间还有 Nginx 时，`X-Real-IP` 应传递 Cloudflare 边缘地址。若已改写 `$remote_addr`，请改用 `$realip_remote_addr`。
- **普通公网访问或缺少国家头**。下载 [DB-IP Country Lite](https://db-ip.com/db/download/ip-to-country-lite) 的 IPv4/IPv6 数据，将 `TIAOTIAOMAO_GEOIP_CSV` 指向本地 `.csv.gz` 或 `.csv` 绝对路径。每行依次为起始地址、结束地址和两位国家代码，无表头。数据由 [DB-IP](https://db-ip.com/) 提供，按 CC BY 4.0 授权。

仅识别为 `CN` 的公网地址触发提醒。地区未知或地址库加载失败时按常规流程访问。最近访客的 IP 默认脱敏，可通过 `TIAOTIAOMAO_STORE_IP` 选择 `masked`、`full` 或 `off`。详见[浏览统计](docs/spec.md#浏览统计)。

</details>

## API 与 MCP

在 **API 与 MCP → 调用密钥 → 创建密钥** 为每个客户端单独创建一把密钥。以 `mh_` 开头的明文只显示一次，请当场保存。新密钥默认勾选三项读取权限，修改短链需额外勾选 `urls:write`。

### 通过 API 查询短链

在本机的另一个 Bash 终端输入密钥，先查看当前权限，再列出前 10 条短链。返回结果中的 `id` 是后台显示的**编号**，`short_url` 是可以分享的**短链**。

```bash
read -rsp '输入调用密钥 ' TIAOTIAOMAO_API_TOKEN
echo
api=http://127.0.0.1:3000/api/v1
curl -fsS -H "Authorization: Bearer $TIAOTIAOMAO_API_TOKEN" "$api/context"
curl -fsS -H "Authorization: Bearer $TIAOTIAOMAO_API_TOKEN" "$api/urls?page_size=10"
```

<details>
<summary>接口、权限和更换目标网址示例</summary>

以下路径相对于 `/api/v1`。认证支持 `Authorization: Bearer <密钥>` 或 `X-API-Key`。后台的 **API 对接** 提供 curl、Python、JavaScript 示例和在线试用。

| 方法与路径 | 所需权限 | 用途 |
| --- | --- | --- |
| `GET /context` | 任意有效密钥 | 查看名称、权限、有效期和版本 |
| `GET /urls` | `urls:read` | 用 `q` 搜索、`category` 筛选、`page` 和 `page_size` 分页 |
| `GET /urls/{id}` | `urls:read` | 按编号查询短链 |
| `POST /urls` | `urls:write` | 新增短链，填写 `name`、`link` 和 `entry_domain` |
| `PATCH /urls/{id}` | `urls:write` | 局部修改 |
| `POST /urls/{id}/rotate` | `urls:write` | 更换目标网址并返回 `previous_link` |
| `DELETE /urls/{id}` | `urls:write` | 删除短链 |
| `GET /urls/{id}/stats` | `stats:read` | 查询最近 `days` 天的统计，默认 7，范围 1 到 366 |
| `GET /domains` | `domains:read` | 查看域名池 |
| `GET /openapi.json` | 公开 | 获取 OpenAPI 3.0 文档 |

例如，将编号 `12` 的短链指向新网址。请先将编号和目标替换为实际值。操作成功后，编号和短码保持不变。

```bash
curl -fsS -X POST "$api/urls/12/rotate" \
  -H "Authorization: Bearer $TIAOTIAOMAO_API_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"link":"https://example.com/new"}'
```

错误响应形如 `{"error":{"code":"forbidden","message":"…"}}`。`401` 表示认证失败，`403` 表示权限不足，`404` 表示资源不存在，`409` 表示冲突，`400` 或 `422` 分别表示 JSON 格式或参数有误。

</details>

### 接入 MCP 客户端

远程客户端使用 **MCP 接入** 页给出的 HTTPS 地址（`POST /mcp`，Streamable HTTP）。将密钥放入客户端环境变量 `TIAOTIAOMAO_MCP_KEY`，把示例域名替换为自己的站点。重启客户端后，调用 `tiaotiaomao_context` 核对身份和权限。

<details>
<summary>Codex、Cursor 和本地 stdio 配置</summary>

**Codex** · `~/.codex/config.toml`

```toml
[mcp_servers.tiaotiaomao]
url = "https://admin.example.com/mcp"
bearer_token_env_var = "TIAOTIAOMAO_MCP_KEY"
```

**Cursor** · `~/.cursor/mcp.json`

```json
{
  "mcpServers": {
    "tiaotiaomao": {
      "url": "https://admin.example.com/mcp",
      "headers": { "Authorization": "Bearer ${env:TIAOTIAOMAO_MCP_KEY}" }
    }
  }
}
```

**本地 stdio** · 将 `tiaotiaomao` 加入 `PATH`，在客户端环境中设置 `TIAOTIAOMAO_API_URL`（例如 `http://127.0.0.1:3000`）和 `TIAOTIAOMAO_API_TOKEN`，再使用以下配置。命令行也支持 `--url` 和 `--token`。

```json
{
  "mcpServers": {
    "tiaotiaomao": {
      "command": "tiaotiaomao",
      "args": ["mcp"]
    }
  }
}
```

远程 MCP 只列出已授权的工具。本地 stdio 会列出全部工具，调用时由 API 校验权限。

| 用途 | 工具 |
| --- | --- |
| 身份与权限 | `tiaotiaomao_context`（兼容 `multihop_context`） |
| 查询短链 | `list_urls`、`get_url` |
| 修改短链 | `create_url`、`update_url`、`rotate_url`、`delete_url` |
| 统计与域名 | `get_url_stats`、`list_domains` |

</details>

**写入重试**　API 写请求可带 `Idempotency-Key`，MCP 写工具必须提供 `request_id`，长度均为 1 到 64 个字符。同一把密钥在 24 小时内以相同标识重试相同请求时，服务返回首次结果。用同一标识提交不同参数会发生冲突。

**密钥管理**　在后台可修改密钥名称、权限和有效期，或禁用、删除密钥。变更从下一次请求生效。**调用记录** 按密钥、通道和结果筛选，保留最近 30 天、最多 10,000 条。远程工具记为 MCP，本地 stdio 记为 API。详见[接口与鉴权机制](docs/architecture.md#对外-api-和-mcp)。

## 版本更新

升级前备份 SQLite 数据库。启动时程序会自动迁移现有数据。可用 `./tiaotiaomao --version` 查看当前版本，用 `./tiaotiaomao --help` 查看命令说明。

- **后台更新**　Linux x86_64（glibc）在页头点击 **检查更新 → 立即更新**。程序下载、校验、替换并自动重启，服务恢复后页面会刷新。
- **命令行更新**　在上述平台运行 `./tiaotiaomao update --check` 检查版本，运行 `./tiaotiaomao update` 确认安装。替换完成后手动重启服务。
- **手动更新**　停止服务，替换可执行文件，沿用原数据库路径并重新启动。Windows 等其他平台可从源码编译对应版本。

<details>
<summary>更新选项、旧版迁移和发版流程</summary>

打开后台页面时，如果距上次检查已满 24 小时，浏览器会自动检查更新。手动检查可随时触发。设置 `TIAOTIAOMAO_UPDATE_DISABLE=1` 或 `true` 可关闭后台和命令行的内置更新。

`update --yes` 跳过确认，`update --force` 允许重装相同版本。更新器依据 `SHA256SUMS` 校验安装包后才替换程序，旧程序保留为 `.old`，直到下次更新。

旧命令 `multihop` 和 `MULTIHOP_*` 环境变量仍可用，新变量优先。未指定数据库路径且启动目录只有旧库 `multihop.db` 时，程序会继续使用它。

**维护者发版**

1. 更新 [Cargo.toml](Cargo.toml) 中的版本号，同步 [Cargo.lock](Cargo.lock)，通过 PR 合入 `main`。
2. 给对应提交打上与版本号一致的 `vX.Y.Z` 标签，并将该标签推送到 GitHub。
3. [Release 工作流](.github/workflows/release.yml)核对版本、构建并发布 `tiaotiaomao-linux-x86_64.tar.gz`、兼容包 `multihop-linux-x86_64.tar.gz` 和 `SHA256SUMS`。重新发布时，可在 Actions 中手动指定已有标签。

</details>

## 文档索引

- [域名接入](docs/spec.md#域名接入) · [目标网址与选线](docs/spec.md#目标网址) · [常见访问错误](docs/spec.md#访问不到时)
- [域名监测插件](docs/plugins/monitor.md) · [Cloudflare 插件](docs/plugins/cloudflare.md)
- [系统架构](docs/architecture.md) · [功能规格](docs/spec.md) · [开发约定](AGENTS.md)
