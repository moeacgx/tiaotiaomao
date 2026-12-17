# 跳跳猫 TiaoTiaoMao

程序名、仓库名和包名都是 `tiaotiaomao`。旧名 `multihop` 仍然可用：`multihop` 这个二进制和 `MULTIHOP_*` 环境变量都保留为兼容别名，用到时会提示改名。

这个仓库已有核心骨架、两个插件（监测插件（拨测）和 Cloudflare 插件）、存储层（SQLite）、跳转引擎、页面层、管理后台和 HTTP 服务。主程序启动后，带 Host 的请求会走完入口、中转、出口到目标链接的整条链路，两个插件的定时任务一直在跑，每一轮读当前配置（后台设置优先，其次环境变量），缺配置或被停用就跳过这一轮。Cloudflare 插件已接入 Cloudflare API：zone、被代理的 `@` 和 `*` 记录、灵活（flexible）SSL 模式和边缘证书（源站不需要证书，Cloudflare 用 HTTP 的 80 端口回源，所以服务器的 80 端口要转到本程序），添加和删除（含批量）经核心完成。配置项见 `docs/plugins/cloudflare.md` 和 `docs/plugins/monitor.md`，在后台「插件管理」里改，保存后不用重启。

在后台「域名池」添加域名后，默认手动设置 DNS 和宝塔或 Nginx 反代，再验证公网回源。入口用固定主机名，中转和出口用通配配置。启用并配置 Cloudflare 插件后，可以选择自动接入。配置步骤见[域名接入规格](docs/spec.md#域名接入)。

## 目标网址访问前提醒

在「短链」新建或编辑时，给需要提醒的线路勾选「需 VPN 打开」。仅中国大陆公网访客选中这条线路时会看到目标域名和「继续访问」按钮。已有线路默认关闭。

在后台「全局开关」填写可选的「VPN 购买链接」并点「保存设置」，所有访问前提醒页就会显示「获取 VPN」。点击后在新标签页打开购买网址，原页仍需手动点「继续访问」。购买链接默认留空，清空后保存即可隐藏购买按钮。

提醒与浏览统计共用下列访客地址来源，访客地址配置变更后重启生效。

- **Cloudflare 直接回源**。程序按 TCP 对端核对 Cloudflare 官方网段，再读取 `CF-Connecting-IP` 和 `CF-IPCountry`。开启 Cloudflare 的 IP 地理位置功能并保留这两个头，国家代码 `CN` 即可触发提醒。
- **宝塔或 Nginx 反代**。将 `TIAOTIAOMAO_TRUSTED_PROXIES` 设为与程序建立连接的反代 CIDR，多个用逗号分隔。同机回环示例为 `127.0.0.1/32,::1/128`。默认列表为空。反代必须用连接来源覆盖 `X-Real-IP`，禁止透传访客提交的同名头。前面还有 Cloudflare 时保留上述两个 CF 头，并让 `X-Real-IP` 传递 Cloudflare 边缘地址。如果 Nginx 已改写 `$remote_addr`，应使用 `$realip_remote_addr` 取得原始对端。

```nginx
proxy_set_header Host $host;
proxy_set_header X-Real-IP $remote_addr;
```

- **普通公网访问或没有 Cloudflare 国家头**。下载 [DB-IP Country Lite](https://db-ip.com/db/download/ip-to-country-lite) 的免费 IPv4/IPv6 CSV 文件，把 `TIAOTIAOMAO_GEOIP_CSV` 指向本地 `.csv.gz` 或解压后的 `.csv` 绝对路径。每行依次为起始地址、结束地址、两位国家代码，无表头。数据由 [DB-IP](https://db-ip.com/) 提供，按 CC BY 4.0 授权。可按月替换文件后重启。程序仅在本地查询，缺少数据或解析失败时按未知地区继续访问。

## 版本和命令行

当前准备发布的版本是 1.7.0。程序里的版本号从 `Cargo.toml` 的 `version` 读取。

```text
tiaotiaomao                    启动服务（默认）
tiaotiaomao update [选项]      从 GitHub Releases 检查并更新到最新版本
tiaotiaomao mcp [选项]         启动 MCP 服务（stdio），让 AI 助手通过 /api/v1 管理网址
tiaotiaomao --version          打印 tiaotiaomao 1.7.0（也可用 -V 或 version）
tiaotiaomao --help             中文帮助（也可用 -h 或 help）

multihop ...                   旧名，与上面完全一样；启动时提示已更名
```

后台每个页面的页头右上角，挨着「当前账号」，显示当前版本号和「检查更新」。

## 发版流程

发版全自动，人只做三步：

1. 更新 `Cargo.toml` 里的版本，提 PR 合并到 `main`。
2. 在 `main` 上给该版本打标签并推送，例如本次为 `git tag v1.7.0 && git push origin v1.7.0`。标签必须和 `Cargo.toml` 的版本一致（`v` 加版本号），不一致工作流会报错停下。
3. `.github/workflows/release.yml` 自动构建并发布 Release：编译 Linux x86_64，打包成固定名字的安装包，生成 `SHA256SUMS`，发布到 GitHub Release，说明是中文，写明这个版本的改动、两种升级方式和配置注意事项。

也可以在 GitHub 的 Actions 页面手动运行 Release 工作流，填一个已经存在的标签，用来重新发布。

Release 里只发布 Linux 的包，文件名固定（内置更新按这些名字找，不要改）：

| 文件 | 内容 |
| --- | --- |
| `tiaotiaomao-linux-x86_64.tar.gz` | `tiaotiaomao`（目标 `x86_64-unknown-linux-gnu`） |
| `multihop-linux-x86_64.tar.gz` | 同一份二进制的兼容包，里面的程序名是旧名 `multihop`；v1.0.0 及更早的版本只认这个名字 |
| `SHA256SUMS` | 上面两个文件的 SHA-256 |

每次发布两个包都产出，旧版才能从 v1.0.0 平滑升上来。新版更新器先找 `tiaotiaomao-*`，找不到再用 `multihop-*`。

## 后台账号和登录会话

从后台左下角的「账号设置」可以修改用户名或密码。两项都需要当前密码，改密码还要确认新密码。保存任一项后，所有设备都要重新登录。

账号设置的保存按钮在页面脚本就绪后可用。保存确认后，页面回到登录页并显示成功提示。填写错误时请查看表单中的说明。若页面提示无法确认保存结果，可先到登录页核对账号。

首次保存前沿用 `ADMIN_USERNAME`（默认 `admin`）和必填的 `ADMIN_PASSWORD`。保存成功后，以程序 SQLite 数据库中的用户名和 Argon2 密码哈希为准。升级时保留现有数据库文件即可。

登录会话也保存在同一个 SQLite 数据库（表 `admin_sessions`）。普通重启或升级会保留有效会话，退出登录只结束当前设备的会话。

不活动多久过期由环境变量 `TIAOTIAOMAO_SESSION_HOURS` 决定（旧名 `MULTIHOP_SESSION_HOURS` 仍可用），单位是小时，默认 `168`（七天），写 0 或非数字时按默认值处理。改动后重启服务生效。

Cookie 的名字不变，标记 HttpOnly、SameSite=Lax，路径 `/admin`；Secure 标记仍由 `ADMIN_COOKIE_SECURE` 控制，默认 `true`，本地调试可设为 `false`。

## 怎么升级

**方式一：手动下载替换。** 停掉服务，下载安装包，用里面的 `tiaotiaomao` 替换原来的程序，再启动。启动时会自动迁移数据库，升级前建议备份数据库文件。Windows 没有发布安装包，请自行编译（`cargo build --release`）后替换 `tiaotiaomao.exe`。

**方式二：用内置更新（Linux）。** 两个入口，做的是同一件事：访问 GitHub Releases 的最新版本，下载安装包和 `SHA256SUMS`，校验 SHA-256，通过才替换程序。校验不通过、下载失败、替换失败都会中止，原来的程序不受影响。

- 后台：页头右上角版本号旁的「检查更新」。已是最新版本会提示当前版本；有新版本会弹出页内确认框，写明当前版本、新版本、发布时间和更新说明摘要，点「立即更新」，程序下载、校验、替换后自己重启，页面会提示「正在重启，几秒后自动刷新」并在服务恢复后自动刷新；点「稍后」就关掉。
  后台还会自动检查：每次打开后台页面时看一下上次检查的时间（浏览器 localStorage 的 `tiaotiaomao:last-update-check`，旧键 `multihop:last-update-check` 仍会读），满 24 小时才查一次，不轮询；有新版本才弹出上面的确认框，没有新版本、没有 Release 或出错都不打扰。手动点「检查更新」不受这个限制，任何时候都真的去查，查完刷新时间。
- 命令行：

  ```text
  tiaotiaomao update --check     只检查有没有新版本，不下载
  tiaotiaomao update             有新版本就问一句，确认后下载、校验、替换
  tiaotiaomao update --yes       不询问，直接更新
  tiaotiaomao update --force     版本相同时也重新安装一次
  ```

  命令行更新只替换程序文件，不会重启服务：替换完成后请自己重启服务，新版本才生效。仓库还没有 Release、或者没有网络时，命令会用中文说明情况，不会崩溃。

替换方式：

- Linux：新程序先写成同目录下的 `.new` 文件、设成可执行，原程序复制成 `.old`，再用原子 rename 把新程序覆盖到原位置，然后重新启动。
- Windows：检查新版本照常可用，但不发布 Windows 安装包，所以不能自动更新，后台会提示「当前是 Windows，自动更新只支持 Linux，请手动下载替换」，不显示「立即更新」。代码里仍保留 Windows 的替换逻辑（正在运行的 exe 不能覆盖但可以改名：当前程序改名为 `tiaotiaomao.exe.old`、新程序写到原位置、第二步失败就把 `.old` 改回去），暂时没有对应的安装包用到它。

旧程序保留为 `.old` 文件，作为退路；下次更新时会先删除它。

服务启动时不会联网检查更新。程序只在这三种情况访问 GitHub：后台页面每天自动检查一次、你点「检查更新」、你运行 `tiaotiaomao update`。请求里只带一个固定的 User-Agent（`tiaotiaomao-updater/版本号`）。其他平台（非 Linux x86_64 glibc）会提示「暂不支持在当前平台自动更新，请手动下载」。

环境变量 `TIAOTIAOMAO_UPDATE_DISABLE=1`（或 `true`，旧名 `MULTIHOP_UPDATE_DISABLE` 同样有效）关闭内置更新：`tiaotiaomao update` 直接报「内置更新已被禁用」，后台不显示「检查更新」，也不会自动检查，两个更新接口一律拒绝；版本号仍然显示。

## API 与 MCP

后台每个网址有一个编号（短链列表的「编号」列，编辑页标题里的「编号 #id」），对外 API 和 MCP 都用它指这一条网址。

**创建密钥。** 登录后台，打开「API 与 MCP」（`/admin/api-mcp`），在默认的「调用密钥」页点「创建密钥」，填名称（一个程序一把，出问题时可以单独禁用或删除），勾选这个程序需要的权限，过期时间可以不填（不过期）：

- `urls:read`：查看和列出网址
- `urls:write`：新增、修改、删除、换链接，要明确勾选才授予
- `stats:read`：查看访问统计
- `domains:read`：查看域名池

默认只勾三个读权限，写权限要自己勾。密钥以 `mh_` 开头，只在创建后显示一次，请当场复制保存；库里只存哈希，丢了只能删除后重建。已有密钥沿用原有授权和有效期。权限不足时 API 返回 403，远程 MCP 只列出有权限的工具，越权调用返回工具错误。禁用、到期或删除后，两个通道都会拒绝认证。

点「编辑」可以改名、调整权限或勾选「修改有效期」重新设置过期时间，清空时间表示长期有效。API 和 MCP 继续使用同一把密钥，下一次请求按新设置授权。已禁用的密钥仍需单独启用。

点密钥旁的「API 对接」或「MCP 接入」，可来回切换并核对同一把密钥的名称、编号、状态、权限和有效期。示例中的 `mh_你的密钥` 要在本地替换。在线试用需手动粘贴，切换密钥或离开试用会清空输入。

**调用 API。** 接口在后台同一个地址的 `/api/v1` 下，只认密钥（`Authorization: Bearer <密钥>` 或 `X-API-Key`），不认后台登录：

```text
GET    /api/v1/context               当前密钥的名称、权限、过期时间和版本号
GET    /api/v1/urls                  列表（?q= 搜索、?category= 分类、?page= 和 ?page_size= 分页）
POST   /api/v1/urls                  新增（name、link、entry_domain 必填）
GET    /api/v1/urls/{id}             查询
PATCH  /api/v1/urls/{id}             局部修改
DELETE /api/v1/urls/{id}             删除
POST   /api/v1/urls/{id}/rotate      换目标链接，body 是 {"link": "..."}，编号和短码不变，返回 previous_link
GET    /api/v1/urls/{id}/stats       最近几天的访问，?days=7（1 到 366）
GET    /api/v1/domains               域名池
GET    /api/v1/openapi.json          OpenAPI 3.0 文档，不需要密钥
```

```text
curl -H "Authorization: Bearer mh_你的密钥" http://127.0.0.1:3000/api/v1/urls
curl -X POST -H "Authorization: Bearer mh_你的密钥" -H "Content-Type: application/json"   -d '{"link":"https://example.com/b"}' http://127.0.0.1:3000/api/v1/urls/12/rotate
```

出错时统一返回 `{"error":{"code":"...","message":"..."}}`：401 `unauthorized`、403 `forbidden`、404 `not_found`、409 `conflict`、422 `invalid`、400 `bad_json`。校验规则和后台表单是同一套。

写入接口（`POST`、`PATCH`、`DELETE`）可以带 `Idempotency-Key` 请求头（1 到 64 个字符）。同一把密钥、同一个值，24 小时内重复调用且参数相同，直接返回第一次的结果，不会重复执行；参数不同返回 409 `conflict`。

**API 对接页与接口文档。** 「API 与 MCP」里的「API 对接」面向写程序、脚本和定时任务的开发者：接入说明、全部接口的 curl / Python（requests）/ JavaScript（fetch）示例、常见场景脚本（批量新增并保存编号、定时更换目标链接、读取统计、按编号编辑或删除）和在线试用。机器可读的 OpenAPI 3.0 文档在 `GET /api/v1/openapi.json`，不需要密钥，可以直接导入代码生成工具；页面和文档由同一份接口表生成，不会一边加了接口另一边漏掉。

**接入远程 MCP。** 后台同一个地址的 `POST /mcp` 就是 MCP 服务（Streamable HTTP，JSON-RPC），认证和接口一样用密钥。Codex 在 `~/.codex/config.toml` 里加：

```toml
[mcp_servers.tiaotiaomao]
url = "https://你的站点/mcp"
bearer_token_env_var = "TIAOTIAOMAO_MCP_KEY"
```

Cursor 在 `~/.cursor/mcp.json` 里加：

```json
{
  "mcpServers": {
    "tiaotiaomao": {
      "url": "https://你的站点/mcp",
      "headers": { "Authorization": "Bearer ${env:TIAOTIAOMAO_MCP_KEY}" }
    }
  }
}
```

两种客户端都在环境变量 `TIAOTIAOMAO_MCP_KEY` 里放密钥（旧名 `MULTIHOP_MCP_KEY` 仍可用），不写进配置文件，改完重启客户端。工具共九个：`tiaotiaomao_context`（核对当前身份和权限，旧名 `multihop_context` 仍可调用）、`list_urls`、`get_url`、`create_url`、`update_url`、`rotate_url`、`delete_url`、`get_url_stats`、`list_domains`。`tools/list` 只列出这把密钥有权限的工具。写工具必须带 `request_id`（1 到 64 个字符），规则和 `Idempotency-Key` 一样：只在重试同一个操作时复用。`GET /mcp` 返回 405。

**接入 `tiaotiaomao mcp`（stdio）。** 也可以在本机启动 stdio 的 MCP 服务，工具和规则与 `/mcp` 相同：

```json
{
  "mcpServers": {
    "tiaotiaomao": {
      "command": "tiaotiaomao",
      "args": ["mcp", "--url", "http://127.0.0.1:3000", "--token", "mh_你的密钥"]
    }
  }
}
```

`--url` 和 `--token` 也可以改用环境变量 `TIAOTIAOMAO_API_URL`、`TIAOTIAOMAO_API_TOKEN`（旧名 `MULTIHOP_API_URL`、`MULTIHOP_API_TOKEN` 仍可用）。标准输出只写协议，日志在标准错误。

**调用记录。** 「API 与 MCP」的「调用记录」按时间列出已认证的调用。远程 MCP 工具记在 MCP 通道，本地 stdio 通过 API 请求后台，记在 API 通道。记录包括密钥、通道（MCP 或 API）、工具或接口、网址编号、结果和原因、`request_id`、耗时，可以按密钥、通道、结果筛选。只记录元数据，不记录密钥和请求体。保留最近 30 天且最多 10000 条，超出自动清理。

## 文档索引

- [AGENTS.md](AGENTS.md)：改动规则，以及核心和插件的边界
- [docs/architecture.md](docs/architecture.md)：服务器形态、核心、三个域名池、三个全局开关、插件宿主
- [docs/spec.md](docs/spec.md)：入口、中转、出口、页面开关、调度、网址和分类
- [docs/plugins/monitor.md](docs/plugins/monitor.md)：域名监测插件
- [docs/plugins/cloudflare.md](docs/plugins/cloudflare.md)：Cloudflare 插件
