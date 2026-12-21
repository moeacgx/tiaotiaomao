# 架构

这是第一版框架。服务器按本文实现，用 Rust。仓库有核心骨架、两个插件（监测插件（拨测）和 Cloudflare 插件）、存储层（SQLite）、跳转引擎、页面层、管理后台和 HTTP 服务。主程序启动后，后台、跳转和两个插件的定时任务都在运行。Cloudflare 插件已接入 Cloudflare API，添加和删除经核心完成。

## 服务器和插件的形态

服务器是一个 Rust 主程序。

插件是编译进主程序的模块，不是可热插拔的动态库。加插件要增加新模块，并重新编译主程序。运行时不能把插件换成另一份动态库。

## 核心拥有什么

核心拥有四样东西：

- 三个域名池
- 跳转引擎
- 三个全局开关
- 插件宿主

三个域名池是入口池、中转池、出口池。

三个全局开关是调度开关、中转页面开关、出口页面开关。开关的行为写在 `docs/spec.md`。

插件宿主调用已经编译进主程序的插件。插件通过宿主向核心上报，或完成自己负责的接入动作。

插件不拥有域名池，不拥有跳转引擎，也不拥有这三个全局开关。

## 存储层

核心持有存储层。存储用 SQLite 单文件数据库，支持持久化和事务。

根域名记录在 `root_domains` 表中，每条记录包含：
- 所属池（entry/transit/exit）
- 固定前缀（仅入口池有，保持不变）
- 备注
- 监测颜色（normal/yellow/red）：监测插件上报，核心保存
- 原因文本：监测插件上报，核心保存
- 入池状态（`pooled`）由核心管理。新接入流程完成公网回源验证后写为 `true`，主动重新验证失败写为 `false`。旧记录仍支持原有 Cloudflare 入池流程
- 接入方式（`access_mode`）记录手动、Cloudflare 或旧流程。验证标记（`access_attempt`）防止迟到的验证覆盖新结果

网址、分类、三个全局开关也存在 SQLite 中。详见 `src/storage/`。

后台「全局开关」通过 `GET` 和 `PUT /admin/api/switches` 读取和保存可选的 `vpn_purchase_url`，沿用管理员会话与同源 JSON 请求。SQLite 的 `switches` 单行表在新建和旧库补列时都将该字段默认为空字符串。服务端先校验购买链接，再用一条 `UPDATE` 更新提交的字段，省略的字段由 `COALESCE` 保留原值。

每条网址的目标网址在 `url_targets` 表里（`src/storage/targets.rs`）：编号、所属网址、链接、权重、是否启用、需 VPN 打开（`vpn_required`）、排序、创建时间，外键指向 `urls` 并级联删除。启动时 `migrate_url_targets` 给旧表补上默认值为 0 的标记列。`Storage::save_url` 在同一事务内提交短链、目标、短码和分类。`urls.link` 同步为第一条目标，供旧代码路径和导出读取。

页面、API 和 MCP 共用 `targets[].vpn_required` 和 `targets[].mirrors`。主机名取自 `link`，`mirrors` 只提交备用域名，空数组清除备用。更新按目标编号匹配，无编号时按相同链接和出现顺序匹配剩余记录，继承省略的设置。旧客户端省略备用字段且行数相同，若仅一条链接变更就沿用剩余目标，多个变更无法确定备用归属时提示带上编号。单独修改或轮换 `link` 只改首个目标，并用保存的备用域名重新生成其候选地址。`with_target_host` 只替换原文中主机名的范围。

`target_candidates` 每个完整地址一行，按 `(target_id, link)` 唯一，保存自增编号、域名次序、状态、HTTP 状态码、耗时、检测开始时间和失败原因。候选随 `url_targets` 级联删除。主地址排序为 0。迁移为每条旧目标补齐主地址，旧 `target_status` 缺少完整地址，升级后重新检测。候选与短链同一事务保存，保留相同地址的编号和结果，删除的地址重新添加时获得新编号。写回只更新仍存在的候选，并比较纳秒级开始时间，拒绝迟到的旧结果。后台接口仍用 Unix 秒显示时间。

`urls` 还有三列：`target_mode`（`single` / `auto` / `board`）、`open_mode`（`direct` / `prefix`）、`prefix_length`（默认 5）。旧库在启动时由 `src/storage/schema.rs` 的 `migrate_url_targets` 就地补列，并把每条网址原来的 `urls.link` 写成它的第一条目标（重复启动不会重复写入）。

Cloudflare 插件写入的 zone ID、`@` 和 `*` 记录 ID、证书状态存在 `cloudflare_metadata` 表里，由核心保存，重启不丢，删除时从这里读。见 `docs/plugins/cloudflare.md`。

## 域名池

域名是池子里的记录。一条根域名记录只放在一个池里。一个主机名只属于一个池。

入口池里的每条根域名有操作者设定的自定义前缀和备注。前缀保持不变。中转池和出口池里的根域名没有固定前缀，二级前缀在抽取时生成。

二级前缀不是池里的另一条记录。`前缀.根域名` 仍然属于这条根域名所在的池。

核心保存监测插件上报的颜色和原因。颜色用在抽取上。原因给人看，不参与抽取。

添加和删除都可以批量进行。批量里的每一条根域名单独处理。删除域名只删除池子里的那条记录，不要求改写已经存下来的主机名，也不改写已经发出的短链。

## 短链和现抽

一条网址选定一个入口。对外短链在选定时确定，形式是 `前缀.入口域名/短码`。短链里只有这个入口，没有中转域名，也没有出口域名。

中转域名和出口域名在请求到来时现抽。抽到的主机名只用于这一次访问，不回写进已经发出的短链。同一条短链，每次访问都重新抽中转和出口的域名与前缀。入口前缀不变。

层与层之间如何记住“这是同一次访问”，实现自己决定。实现不得把整条中转和出口链写进对外短链，也不得附加规避、探测或隐藏手法。

## 解析和 Host

所有域名都解析到同一台服务器。服务器用请求的 Host 判断这个主机名属于哪个池。

入口主机名进入跳转引擎，用短码找到网址。中转主机名和出口主机名是同一次访问里抽出来的后续跳。具体跳法写在 `docs/spec.md`。

手动接入时，操作者配置固定入口或中转和出口的通配 DNS、反代和证书。反代保留原始 Host，并转到程序的 HTTP 监听端口。显式选择 Cloudflare 自动接入时，插件写入代理解析并设 SSL 灵活模式。访客到 Cloudflare 走 HTTPS，Cloudflare 用 HTTP 的 80 端口回源。见 `docs/plugins/cloudflare.md`。

## 跳转引擎

跳转引擎按 `docs/spec.md` 执行一次访问：认出入口，按该网址的中转层数逐层处理中转，再按出口规则结束这一次访问。实现在 `src/core/jump_engine.rs`。

某一层没有可调度域名时，引擎跳过这一层，链路继续。出口池没有可调度域名时，引擎跳过出口，给出直接打开目标的动作。HTTP 层在执行最终动作前处理选线和访问提醒。

可调度由核心的调度开关和根域名颜色一起决定。监测插件不决定能不能抽。

引擎输出每一跳的 `JumpResult`，标记该层是否显示页面（`show_page`）。页面层将其转换为实际的 HTTP 操作。

## 目标网址的检测

检测在 `src/core/probe.rs`：阻塞版 HTTP 客户端，连接超时 5 秒、总超时 10 秒，跟随重定向（最多 10 跳），记录最终状态码和耗时。4xx/5xx 算不可用，2xx 和 3xx 算可用，耗时超过 1000 毫秒的可用线路标成「较慢」。调用方必须把它放在阻塞线程上。

实时检测在 `src/server/selection.rs` 的 `refresh`。服务器复用 30 秒内的结果，每次访问最多并发检测六个过期候选。完成后按短链重新读取当前候选和状态。后台定时探测在 `src/runtime.rs` 的 `target_pass`，和两个插件一样由 `spawn_periodic` 驱动，间隔读 `TIAOTIAOMAO_TARGET_CHECK_SECS`（默认 300 秒，最小 30 秒）。

## 页面层

页面层处理中转页和出口页的显示与嵌套渲染。实现在 `src/page/mod.rs`。

页面层接收跳转引擎的 `JumpResult` 序列，根据每一跳的 `show_page` 标记和出口方式，生成 `PageAction` 序列：

- 中转层开启页面：显示 0.5 秒页面，再跳转到下一跳
- 中转层关闭页面：立即跳转
- 出口层直接跳且开启页面：显示 0.5 秒页面，再跳转到目标链接
- 出口层直接跳且关闭页面：立即跳转到目标链接
- 出口层嵌套且开启页面：显示 0.5 秒页面，再在同一出口域名嵌套目标
- 出口层嵌套且关闭页面：立即在出口域名嵌套目标

0.5 秒是固定值。下一跳的地址由 HTTP 层传给页面层，页面层不写死任何地址。HTTP 层负责实际的页面渲染和重定向，见下一节。

## 目标网址和发布页

入口的 `entry_request` 解析一次访客。`single` 取拖动顺序中首个启用目标的主地址。`auto` 按权重降序、同权重按拖动顺序、目标内按域名次序选出第一个可用或较慢的候选。全部失败与 `board` 共用 `BoardPlan`。所有模式都在入口调用一次 `plan_jump`。

`BoardPlan::attach` 将末跳的外部动作换成站内选线。末层开页面时，先显示该层的 0.5 秒停留页，再在同一主机的下一个序号选线。关页面时直接在该层显示。没有出口就在最后一个实际中转显示，所有层都跳过时绑定本次使用的入口（含历史入口）。只在实际抽到嵌套出口时保留嵌套动作。

`src/server/board.rs` 只接收主机名、状态、耗时、VPN 标记和相对操作路径。完整链接留在服务端。`POST /_hop/<令牌>/<序号>/pick/<标识>` 经过访问、Host、序号和十分钟有效期检查，随机标识仅映射到该访问可选的候选编号。服务端再次查找该短链下仍启用的同一候选，重排不改变选中地址。`prefix` 模式通过 `JumpEngine::apply_prefix` 为该候选生成一次随机前缀，重试和确认复用已确定地址。选线后直接执行末跳，页面服务端渲染，图标复用后台 Tabler sprite。

`src/server/visitor.rs` 从 `ConnectInfo` 取得 TCP 对端。仅 `TIAOTIAOMAO_TRUSTED_PROXIES` 指定的反代可以通过单值 `X-Real-IP` 传入上一跳。复用监测插件的 Cloudflare 双栈网段判断和 Cloudflare 插件的公网单播校验。仅上一跳是 Cloudflare 时读取 `CF-Connecting-IP` 和国家头，必需的地址缺失、重复或无效时按未知处理。发布页只给大陆访客的已标记线路加标签，点选时沿用入口地区，按所选目标的 VPN 标记判断。

普通来源或可信 Cloudflare 请求缺少国家头时，`src/server/geo.rs` 在本地查询 `TIAOTIAOMAO_GEOIP_CSV`。启动加载 DB-IP Country Lite 的 CSV 或 gzip 文件，按 IPv4、IPv6 地址排序保存 CN 区间，每次二分查找。不会把访客地址发往外部服务。库缺失、读取或解析失败、无匹配、非公网地址及非 CN 代码均不触发提醒。部署配置见 [README](../README.md#目标网址访问前提醒)。

单网址或自动选中目标后，`plan_jump` 只在大陆访客选中已标记目标时把最后一个动作换成 `PageAction::VpnWarning`，保存完整目标和实际是否嵌套。提醒替代最后一跳的自动跳转或嵌套，之前各跳照常执行。所有层都跳过时用本次入口主机名保存一跳并直接显示提醒。`POST /_hop/<令牌>/<序号>/continue` 复用 `VisitStore` 校验有效期、Host、序号和动作类型，只能打开已确定的地址。嵌套出口在确认后才渲染 iframe。确认请求不重新抽取或计数。

手动选线命中提醒时，服务端另发本候选的确认标识。`POST /_hop/<令牌>/<序号>/continue/<确认标识>` 再次检查归属和启停，返回选线链接指向同一主机和访问的发布页。两种提醒共用 `serve_page`，渲染 `VpnWarning` 时才从 `switches` 读取购买链接并再次校验。有效链接经 HTML 属性转义后放在确认表单外的「获取 VPN」链接中，使用 `target="_blank"` 和 `rel="noopener noreferrer"`。读取失败、空值或无效值均隐藏购买入口。购买地址只取自服务端配置，继续访问仍只使用 `VisitStore` 中的目标。

## HTTP 服务

主程序是一个 axum 服务，实现在 `src/server/`。后台挂在 `/admin`，其余所有请求都进跳转，用请求的 Host 判断：

- **入口**：Host 是 `前缀.入口域名`，路径是 `/短码`。前缀必须是这条入口根域名上操作者设定的前缀，根域名必须已入池。核心找到网址、读三个全局开关、交给跳转引擎，页面层把结果排成每一跳的动作，服务器回 302 到第一跳。每一层都被跳过时，直接 302 到目标链接、显示访问前提醒或展示发布页。
- **后续跳**：路径是 `/_hop/<令牌>/<序号>`，Host 必须是这一跳抽中的主机名。按这一跳的动作回应：显示 0.5 秒页面、立即 302、展示发布页、显示访问前提醒，或者显示嵌套出口页。
- **其他**：不是空白 404，见 `docs/spec.md` 的「访问不到时」。

一次访问在入口这一步就整条规划好：中转和出口的主机名、每一跳是否停留。规划结果按随机令牌放在进程内存里，十分钟后失效，数量有上限。短链里只有入口，各跳地址只带令牌和序号，选线和确认另带对应的站内操作标识。下一次访问回到入口，重新抽，换新令牌。进程重启后，已经在路上的访问会看到「访问已过期」，重新打开短链即可。

`PublicConfig` 用 `TIAOTIAOMAO_PUBLIC_SCHEME`（默认 `https`）和 `TIAOTIAOMAO_PUBLIC_PORT` 生成短链和后续跳的地址。未配置端口、HTTPS 配置 443 或 HTTP 配置 80 时，生成的地址省略端口。其余端口照写，路径、查询和片段原样保留。本地调试用 `http` 和测试端口。

末跳的选线或提醒确定后，`VisitStore::insert` 按顺序给 `ShowTransit`、`ShowExitThenJump` 和 `ShowExitThenNest` 编号。每个停留页从本次访问的 `Hop` 读取序号和总数，跨域后从上一跳的落点继续。刷新同一页仍显示同一跳。

`src/server/html.rs` 用 `stay.html` 渲染「正在跳转到目标页面」、跳数、进度条和「手动继续」链接。样式和绘图脚本随页面内嵌。页面先按 `PAGE_DISPLAY_DURATION` 注册 500 毫秒的跳转或嵌套计时器，再用 Canvas 绘制本跳的披风猫和链环。超过五跳时镜头跟随猫移动，进度条按总跳数计算。浏览器偏好减少动态效果时只绘制落地姿势。

页面都是中文，脚本不可用时还能手动继续。只跟随和嵌入 `http`、`https` 链接，其他协议的目标链接一律拒绝。每个响应都带 `Cache-Control: no-store`，因为每次访问都要重新抽。

## 浏览统计

入口自动选中目标并成功规划后调用 `count_visit`。需要展示发布页时，`BoardPlan` 保留原短链编号、入口根域名、访客地址和 User-Agent，第一次有效选线通过原子标记计一次。展示、重试、继续访问、返回重选和其他后续跳均不重复计数。写库出错只记日志，跳转照常继续。

数据在五张表里。`visit_daily`、`visitor_daily`、`visitor_salt` 的建表和迁移在 `src/storage/visits.rs`，`visit_hourly` 和 `visit_events` 在 `src/storage/visit_ext.rs`：

- `visit_daily`：每条短链、每个入口根域名、每天、每种访客（`human` 或 `bot`）一行计数。外键指向 `urls` 并级联删除，所以删短链会删它的统计；不指向域名池，入口域名移出池后历史还在。旧版没有 `kind` 列的表在启动时迁移，已有的计数一律算真人。
- `visit_hourly`：同上，按小时一行（主键加 `hour`，0 到 23）。和日报表在同一笔事务里写。
- `visitor_daily`：每天、每条短链、每个入口、每个真人访客标识一行，只记真人，只保留 31 天。
- `visitor_salt`：每天一个随机盐，每天第一次访问时生成，同时清掉过期的访客记录和盐。
- `visit_events`：最近访客明细，一次有效访问一行：时间、日期、短链、入口根域名、类型、访客标识、IP、User-Agent（截到 300 个字符）。`at DESC` 和 `day` 两个索引。没有外键，短链删除后行还在，查询时左连接 `urls` 取名称，取不到就标「短链已删除」。保留最近 7 天、最多 5 万行，写入时每 100 次访问清一次，先删过期日期，再删超出条数的最旧行。

日期运算集中在 `src/stats.rs`：时区只在这里读一次（`TIAOTIAOMAO_TZ_OFFSET_HOURS`，旧名 `MULTIHOP_TZ_OFFSET_HOURS`，默认 8），今日、昨天、近 7 天、近 30 天的起止日期和当前小时都在这里算。真人和蜘蛛的判断在 `src/server/bot_detect.rs`，访客标识和客户端 IP 的取法在 `src/server/visitor.rs`。服务用 `into_make_service_with_connect_info` 启动，统计与访问提醒共用入口解析出的访客地址。

IP 写进 `visit_events` 前经过 `src/server/ip_store.rs`，模式由 `TIAOTIAOMAO_STORE_IP`（旧名 `MULTIHOP_STORE_IP`）决定：`masked`（默认）只留 IPv4 前三段或 IPv6 前三组，`full` 写完整地址，`off` 不写。取值无效时按 `masked` 处理。访客标识不管哪种模式都按真实地址算。设备和系统的解析在 `src/server/ua_info.rs`，只按 User-Agent 关键词匹配。

首页的数据统计页 `/admin/dashboard` 由 `src/admin/pages.rs` 组装 `src/admin/dashboard_templates.rs` 的六块内容，数字来自 `src/admin/stats_api.rs` 里同一组函数，页面和接口不会对不上。五个接口都在 `/admin/api/stats/` 下（`overview`、`hourly`、`daily`、`detail`、`visitors`），都要登录，日期按操作者时区解析，范围最多 366 天，非法日期返回中文错误。页面脚本在 `assets/admin.js` 的 `initDashboard`，每 30 秒重新取一次最近的访客页。图表库是 `src/admin/assets/vendor/chartjs/` 的 Chart.js 4.4.7 UMD 构建，经 `/admin/static/chart.js` 从二进制发出，版本和校验和写在同目录的 `VERSION.txt`，运行时不连 CDN。

后台的统计页 `/admin/stats` 和接口 `/admin/api/stats/entries`、`/admin/api/stats/urls` 由 `src/admin/stats.rs` 里同一个函数生成，页面上的数字就是接口返回的数字。页面脚本在 `assets/admin.js` 的 `initStats`。

短链表的搜索也在这个脚本里（`initStatsSearch`，匹配函数是 `statsMatch`），全部在浏览器里过滤，不请求接口。按短链接口每行除了 `id`、`name`、`entry_domain`、`short_url`、`categories` 和四个时段的计数，还带 `short_code` 和 `target_url`（目标网址）；页面上每一行把名称、短码、入口地址、目标网址写在 `data-name`、`data-code`、`data-entry`、`data-target` 里，搜索只看这四项。

插件页设置由 `src/admin/plugin_templates.rs` 的 `settings_card` 渲染。Cloudflare 页的顶部状态行是 Tabler 设置浮窗入口。拨测页的设置表单在默认折叠的卡片里，通用的折叠脚本在 `admin.js` 里：带 `data-collapse` 的区块，状态存在 localStorage 的 `tiaotiaomao:collapsed:<键名>`（1 收起，0 展开；旧键 `multihop:collapsed:` 仍会读），页面上的 `data-open` 是没有记录时的默认值。缺配置或已停用时，状态行带醒目的徽标和提示，域名状态和检测结果在主页面。

Cloudflare 设置浮窗打开时，如果后台和环境变量都没有有效源站 IP，且输入框尚未改动或填入检测结果，`admin.js` 调用 `POST /admin/api/plugins/cloudflare/detect-source-ip`。接口使用现有的管理员会话和 JSON 请求校验，由服务器独立向固定 HTTPS 地址查询公网出口地址。检测结果只回到表单，保存设置仍走现有的插件配置接口。检测期间关闭浮窗、开始手动编辑或提交表单会忽略这次检测的迟到结果。

## 对外 API 和 MCP

`/api/v1` 和 `POST /mcp` 挂在后台同一个监听上（`src/admin/routes.rs`），只认 API 密钥，不认后台会话。密钥放 `Authorization: Bearer <密钥>` 或 `X-API-Key`。接口：`GET /api/v1/context`（当前密钥的名称、权限、过期时间和版本号，不含密钥）；`GET`、`POST /api/v1/urls`（列表支持 `q` 搜索名称、目标链接、备注和短码，`category` 按分类筛选，`page`、`page_size` 分页，`page_size` 不传或为 0 时返回全部）；`GET`、`PATCH`、`DELETE /api/v1/urls/{id}`；网址对象带 `targets`（数组，顺序就是尝试顺序）、`target_mode`、`open_mode`、`prefix_length`，创建和修改都可以带 `targets`。`POST /api/v1/urls/{id}/rotate`（body 里放 `link`，编号和短码不变，返回 `previous_link`）；`GET /api/v1/urls/{id}/stats?days=7`（1 到 366，默认 7）；`GET /api/v1/domains`；`GET /api/v1/openapi.json`（OpenAPI 3.0 文档，不需要密钥，不含密钥或业务数据，挂在 `route_layer` 之外）。每个网址对象都带 `id`，就是 `urls.id`：自增，删除后不补号，和短码并存。错误统一 `{error:{code,message}}`：401 `unauthorized`、403 `forbidden`、404 `not_found`、409 `conflict`、422 `invalid`、400 `bad_json`。创建和修改走后台同一组函数（`handlers.rs` 的 `create_url_view`、`update_url_view`），规则只有一套；PATCH 是局部更新，没带的字段保持原值。接口的路径、参数、示例和 OpenAPI 文档都由 `src/admin/api_docs.rs` 的 `ENDPOINTS` 一份数据生成，页面和文档不会对不上。

密钥存在 `api_keys` 表（`src/storage/api_keys.rs`）：编号、名称、前缀、SHA-256 哈希、权限、过期时间、创建时间、最近使用时间、是否禁用。格式是 `mh_` 加 32 位随机字符，库里只存哈希，明文只在创建那一次的返回里出现，列表、页面、日志和错误信息里都没有。权限有四项：`urls:read`、`urls:write`、`stats:read`、`domains:read`，逗号分隔存一列；没带写权限的密钥碰写接口返回 403，禁用、过期和删除的密钥一律 401。旧表在启动时迁移：`PRAGMA table_info` 查缺的列，`ALTER TABLE` 补上 `permissions`（默认全部权限）和 `expires_at`，所以升级前发出的密钥继续可用。管理密钥的 `/admin/api/keys` 需要管理员登录。新建默认只选三种读权限，写权限需要明确选择。

后台管理员通过 `PATCH /admin/api/keys/:id` 编辑密钥，沿用创建时的名称、权限和时间校验。只提交改动字段，省略 `expires_at` 保留原有效期，显式 `null` 改为长期有效。SQLite 单条更新仅涉及名称、权限和过期时间，原密钥哈希、前缀、编号、启停状态和使用记录保留。API 与远程 MCP 后续请求按新授权认证，带幂等键的写请求也先检查写权限再重放。

「API 与 MCP」菜单打开 `/admin/api-mcp`，依次提供调用密钥（默认）、API 对接、MCP 接入和调用记录。两个旧地址也走 `pages::integrations`，由 `api_templates.rs` 渲染同一份列表、选择器、创建弹窗和记录。页面脚本按路径和锚点定位内容，`/admin/api` 默认打开接入说明，`/admin/integrations` 默认打开远程 MCP。旧锚点 `#start`、`#reference`、`#scenarios`、`#try` 对应 API 接入说明、接口参考、常见场景和在线试用，`#connect`、`#tools` 对应远程接入和工具参考（含本地 stdio），`#keys`、`#calls` 对应共用密钥和记录。`/admin/api#calls` 首次进入时沿用原来的 API 通道筛选。浏览器历史状态只保存选中的密钥编号，切换接入方式时从列表读取名称、权限、状态和有效期。

API 对接由 `api_docs_templates.rs` 提供认证、JSON、错误、幂等和权限说明，接口参考含参数、响应和 curl、Python、JavaScript 示例。常见场景覆盖批量新增、定时换链接、按编号读统计、编辑和删除。在线试用从浏览器向本站 `/api/v1` 发送请求，需授权时手动粘贴密钥，写请求先弹页内确认框。切换密钥或离开试用会清空输入和结果。MCP 接入提供 Codex、Cursor 配置和工具参考。两种接入的地址都取请求的 `Host` 和协议，优先使用 `TIAOTIAOMAO_PUBLIC_SCHEME`、`TIAOTIAOMAO_PUBLIC_PORT` 的配置，示例仅使用占位符或环境变量。

每个 `/api/v1` 请求都先过 `api_v1::gate`（`src/admin/api_v1.rs`）：认密钥得到 `Caller{key_id,name,permissions,expires_at}`，处理函数用 `caller.require(权限)` 检查；带 `Idempotency-Key`（1 到 64 个字符）的写入检查写权限后查重放表，同一把密钥、同一个值、24 小时内参数相同（method、路径、规范化后的 JSON 的 SHA-256 指纹一样）就返回第一次记下的结果，参数不同返回 409；最后把这次调用写进 `api_calls` 表并截取响应体。并发靠一把全局锁串行化，同一把密钥的同一个 request id 不会同时执行两次。

远程 MCP 是 `POST /mcp`（`src/admin/mcp_http.rs`，Streamable HTTP，一条消息一个 JSON-RPC 请求），`GET /mcp` 返回 405。协议和工单在 `src/mcp/mod.rs` 的 `route`、`src/mcp/tools.rs` 的九个工具里，与 stdio 子命令共用同一份：`tiaotiaomao_context`（旧名 `multihop_context` 仍可调用）、`list_urls`、`get_url`、`create_url`、`update_url`、`rotate_url`、`delete_url`、`get_url_stats`、`list_domains`。`tools/list` 用 `tools::list_for(权限)` 只列这把密钥有权限的工具。工具调用不另走一套规则：`tools::plan` 把它变成一次 `/api/v1` 请求，`mcp_http` 在本进程里对 `api_v1_router` 发起 oneshot，请求扩展里带上 `Caller`、`Channel::Mcp` 和工具名，所以权限、重放和调用记录都是 API 的同一套。写工具必须带 `request_id`（1 到 64 个字符），作为 `Idempotency-Key` 传下去；缺了直接返回 `isError: true` 和中文提示，并记一条失败的调用。

`tiaotiaomao mcp --url <后台地址> --token <密钥>`（也读环境变量 `TIAOTIAOMAO_API_URL`、`TIAOTIAOMAO_API_TOKEN`，旧名 `MULTIHOP_API_URL`、`MULTIHOP_API_TOKEN` 仍可用；`multihop mcp` 是保留的旧入口）启动一个 stdio MCP 服务（`src/mcp/`），按行读写 JSON-RPC，实现 `initialize`、`notifications/initialized`、`tools/list`、`tools/call`、`ping`。工具同样是对 `/api/v1` 的一次 HTTP 调用，写工具把 `request_id` 放进 `Idempotency-Key` 头；MCP 里没有自己的存储和规则。标准输出只写协议，日志写标准错误；失败返回 `isError: true` 和中文原因。这个子命令在 `main.rs` 里和 `update` 一样，在异步运行时之外运行。

调用记录在 `api_calls` 表（`src/storage/api_calls.rs`）：时间、密钥编号和名称、通道（`mcp` 或 `api`）、工具或接口、网址编号、成败和原因（截断到 200 字符）、`request_id`、耗时。只记元数据，不记密钥，也不记请求体。保留最近 30 天且最多 10000 条，每 50 次写入清理一次；后台从 `/admin/api/calls` 按密钥、通道、结果筛选分页读取。远程工具调用记为 `mcp`，stdio 发出的 HTTP 请求记为 `api`。

## 版本和程序更新

版本号只在 `Cargo.toml` 的 `version` 里写一次，程序用 `env!("CARGO_PKG_VERSION")` 读（`src/update/mod.rs` 的 `CURRENT_VERSION`），`--version`、后台页头和更新比较都用它。命令行入口在 `src/main.rs` 开头：先解析参数（`src/update/cli.rs`），`--version`、`--help`、`update` 在这里处理完就退出，其余才启动服务。`update` 用阻塞的网络请求，所以在异步运行时之外运行。

内置更新在 `src/update/`，网络访问藏在 `ReleaseSource` 后面：真实实现 `GithubSource`（`github.rs`）复用 Cloudflare 插件那套阻塞 `reqwest` 加 rustls，测试用本地假 Release（`testing.rs`），不联网。流程：

1. 请求 `https://api.github.com/repos/moeacgx/tiaotiaomao/releases/latest`（仓库原名 `moeacgx/multihop`，GitHub 会重定向旧地址；请求只带固定的 User-Agent，别的什么都不带），取标签（去掉 `v`）和资产列表。仓库还没有 Release 时 GitHub 回 404，这是「暂时没有可用版本」，不是错误。
2. 版本按数字段比较（`version.rs`）：相同或远端更低不更新（`--force` 除外）。查版本不分平台，所有平台都能查。
3. 按平台选资产：只发布 Linux x86_64（glibc）的 `tiaotiaomao-linux-x86_64.tar.gz`，只有它能自动更新。新版更新器找不到新名时退回旧名 `multihop-linux-x86_64.tar.gz`；每次发布两个包都产出，包里分别是 `tiaotiaomao` 和 `multihop`，v1.0.0 及更早的版本只认旧名，靠它才能平滑升级。Windows 能查到新版本，但选不到资产，报「当前是 Windows，自动更新只支持 Linux，请手动下载替换」；其他平台报「暂不支持在当前平台自动更新，请手动下载」。
4. 下载资产和 `SHA256SUMS`，校验 SHA-256，再在内存里解出程序（只按文件名取，不按路径解压，并检查开头的 ELF 标记）。这几步都不写磁盘，所以校验不通过、下载失败、安装包损坏时原程序和目录原样不动。
5. 替换自身（`install.rs`）：先把新程序写成同目录的 `.new` 文件，写完整了才动原程序。Linux 把原程序复制成 `.old`，再用原子 rename 把 `.new`（已设成可执行）覆盖到原位置。`install.rs` 里还保留 Windows 的替换逻辑（当前 exe 改名为 `.old`、再把 `.new` 改名到原位置，第二步失败就把 `.old` 改回去），目前没有 Windows 安装包，用不到。`.old` 保留，下次更新先删。
6. 重启只在后台更新时做（命令行更新只换文件，提示用户自己重启，因为命令行进程不是服务进程）。接口先回复，约 1.5 秒后用 `exec` 换成新程序（同样的参数、工作目录和环境变量）。新程序启动不了时，把 `.old` 改回去，旧程序继续运行。新进程启动时先抢端口（`bind_with_retry`，端口被占用时最多等 30 秒），再启动插件定时任务，所以新旧两个进程不会同时跑定时任务。

`TIAOTIAOMAO_UPDATE_DISABLE=1`（或 `true`，旧名 `MULTIHOP_UPDATE_DISABLE` 仍有效）关闭整个功能：命令报错、后台不显示「检查更新」也不自动检查、两个接口回 403。服务启动时不会联网检查更新。

后台接口：

- `GET /admin/api/update/check`：返回 `current`、`latest`、`has_update`、`can_apply`、`release_url`、`published_at`、`notes`（更新说明，最多 800 字）和中文 `message`（`can_apply` 为 false 时是不能自动更新的原因）。仓库没有 Release 时返回 200，`latest` 为 `null`，`message` 是「暂时没有可用版本」。连不上 GitHub 回 502 和中文原因。
- `POST /admin/api/update/apply`：重新查一次最新版本，有新版才下载、校验、替换，成功回 `ok`、`version`、`restarting` 和「更新完成，正在重启，几秒后自动刷新」。已是最新版本回 409；这个平台不能自动更新回 409；下载失败、校验失败回 502；替换失败回 500，都是中文原因，原程序不受影响。同一时间只允许一个更新。

两个接口都要登录，没登录回 401。页面入口在页头右上角，挨着「当前账号」：版本号和「检查更新」按钮（`admin.js` 的 `initUpdate`）。有新版本时用页内模态框（`askConfirm`）显示当前版本、新版本、发布时间和更新说明摘要，按钮是「立即更新」和「稍后」；这个平台不能自动更新时不给「立即更新」，改成显示原因和下载地址。确认后调 apply，提示「正在下载并校验…」，成功后提示「正在重启，几秒后自动刷新」，每 2 秒探测一次服务，恢复后自动刷新；失败给中文原因，并说明原程序没有被改动。

触发有两种，都只发生在后台页面里：手动点「检查更新」，任何时候都真的去查，查完刷新时间戳；自动检查在每次打开后台页面时判断一次，上次检查的时间存在浏览器 localStorage 的 `tiaotiaomao:last-update-check`（旧键 `multihop:last-update-check` 仍会读），满 24 小时才查，不轮询，没有新版本、没有 Release 或出错都不打扰。

发版由 `.github/workflows/release.yml` 完成：推送 `v*` 标签（或手动指定标签）后，在 Linux 上编译、同时打包成两个资产 `tiaotiaomao-linux-x86_64.tar.gz` 和 `multihop-linux-x86_64.tar.gz`（同一份二进制，后者是给旧版的兼容包），生成列出两个包的 `SHA256SUMS` 并发布 GitHub Release。标签必须和 `Cargo.toml` 的版本一致。流程见 `README.md`。

## 插件运行时

主程序启动时，`src/runtime.rs` 一定启动两个插件的定时任务。每一轮开始前先读当前的启用状态和配置（后台设置优先，其次环境变量）：插件被后台停用，或缺必要的配置，就跳过这一轮，日志里用中文写明原因。在后台改配置或启停，不用重启，下一轮就生效。配置的保存、校验和密钥不回显的规则见 `docs/plugins/cloudflare.md` 和 `docs/plugins/monitor.md`，管理页是 `/admin/plugins`。

- **拨测监测**：有 `BOCE_API_KEY`（后台设置或环境变量）才运行，没有就跳过这一轮。每隔 `TIAOTIAOMAO_MONITOR_INTERVAL_SECS` 秒（旧名 `MULTIHOP_MONITOR_INTERVAL_SECS`，默认 3600，最小 60）探测一轮，探测对象是三个池里已入池的根域名，结果经核心写回颜色和原因。探测失败时保持上一次的颜色。不拨调度开关。
- **Cloudflare**：启用且三个必需项（API 令牌、账号 ID、源站 IP）都有时，每隔 `TIAOTIAOMAO_CLOUDFLARE_SYNC_SECS` 秒（默认 600，最小 30）重试仍待接入的旧流程域名。已登记删除失败的域名跳过。新记录在后台主动发起接入或重试。

后台、跳转和插件各用自己的 SQLite 连接，指向同一个文件。连接开了 WAL，写入撞上时最多等 5 秒。

服务监听 `TIAOTIAOMAO_BIND`（默认 `127.0.0.1`）和 `TIAOTIAOMAO_PORT`（默认 3000，更早的 `ADMIN_PORT` 仍然有效）。环境变量现在统一用 `TIAOTIAOMAO_` 前缀，旧的 `MULTIHOP_` 名字由 `src/env_compat.rs` 读作后备，用到旧名时启动日志提示一次改名。默认数据库文件是 `tiaotiaomao.db`，旧版的 `multihop.db` 还在、新文件还没有时继续用旧文件。
## 插件宿主

宿主只接纳编译进主程序的插件。第一个插件是域名监测，第二个插件是 Cloudflare。

换成另一家监测时，只替换监测插件，再重新编译。核心的池、引擎、三个开关和宿主保留。

## 管理员

第一版只有一个管理员账号，不做注册，也不做第二个角色。这个账号管理三个池、网址、分类和三个全局开关。

管理后台和主程序在同一个 Rust 进程里，挂在 `/admin` 路径下，用 axum 提供服务端渲染的页面和 JSON 接口。

尚未从后台保存账号设置时，用户名取环境变量 `ADMIN_USERNAME`，默认 `admin`。首次启动如果没有设置 `ADMIN_PASSWORD`，程序会生成 24 位随机密码，写入 SQLite 的 `admin_account` 单行记录，并用 `WARN` 日志打印用户名和密码。管理员从日志查看密码登录后，应在后台账号设置中修改密码。显式设置 `ADMIN_PASSWORD` 时沿用该密码，直到从后台保存账号设置。数据库中存用户名、带随机盐的 Argon2 哈希和凭据版本。升级时自动建表，保留现有数据库和账号。保存成功后立即使用新凭据，重启后仍从同一份数据库读取。

登录后的会话用 cookie 维持,标记 HttpOnly 和 SameSite=Lax,路径 `/admin`,默认七天不活动过期;有效期由 `TIAOTIAOMAO_SESSION_HOURS` 调整(旧名 `MULTIHOP_SESSION_HOURS` 仍可用),单位小时,默认 168。Cookie 的 Secure 标记从环境变量 `ADMIN_COOKIE_SECURE` 读取,默认为 `true`,本地调试时可设为 `false`。没登录时,除登录页外的管理路径一律拒绝。登录失败有基本限速:十五分钟内失败五次,封禁五分钟。

会话存在同一 SQLite 文件的 `admin_sessions` 表，由 `src/admin/session_store.rs` 用独立连接在阻塞线程中读写。`data` 保存用户名和登录验证时的凭据版本，`expires_at` 是 Unix 秒。旧会话缺少版本字段时按版本 0 处理，兼容尚未从后台保存过的安装。启动时清理过期行，加载时拒绝过期或版本不符的会话，页面和后台 API 共用这个会话存储。普通重启和升级会保留当前版本的有效会话。退出登录只删除当前会话。

侧栏底部的「账号设置」打开 `GET /admin/account`，分开提交用户名和密码，均需验证当前密码，改密码还要确认新密码。写入接口是 `PUT /admin/api/account/username` 和 `PUT /admin/api/account/password`，要求后台会话和 JSON。页面使用同源相对路径，Cookie 使用 SameSite=Lax。跨域浏览器请求需要通过 CORS 预检，后台未开放 CORS。写入路径不依据代理头或回源协议推断浏览器的来源，因此兼容 Cloudflare Flexible 经 Nginx 以 HTTP 回源。

后台脚本地址带脚本内容哈希，更新后浏览器会请求新版脚本。账号表单等脚本接管后才启用保存。旧页面原生提交 POST 时，服务器不读取凭据，已登录用户会看到带返回链接的 405 页面。收到明确的 JSON 成功响应后，脚本才跳转到同源的 `/admin/login?account_updated=1`。登录页禁止缓存并显示保存成功提示。字段错误显示在相应输入框旁，网络中断或响应无法确认保存结果时，表单提示先核对账号。

保存事务比较旧版本，再同时更新凭据与版本，所有设备的旧会话随即失效。同一版本的并发修改至多一项成功，先前验证的登录或并发写回仍带旧版本，下次加载时会被拒绝。

改动走独立的 JSON 接口，和只读的页面分开。新增根域名时先登记为待验证。删除有 Cloudflare 元数据的域名时可一并删除插件创建的 DNS 记录。

后台的页面全是中文，访问 `/admin` 直接进入：已登录去数据统计页，没登录去登录页。页面有数据统计（首页）、域名池、短链、分类、浏览统计、全局开关、插件管理、拨测监测、Cloudflare 和「API 与 MCP」。每页页头右上角显示当前账号、版本号和「检查更新」（见「版本和程序更新」），页头左边的标题下面放各页自己的操作（比如数据统计页的日期范围和筛选）。页面是服务端渲染的，改动由页面脚本调用 JSON 接口，脚本和样式编进主程序，不用外部资源。

后台和插件定时任务共用 `src/runtime.rs` 里的那一个核心（`Arc<std::sync::Mutex<Core>>`）。后台处理请求时在阻塞线程里拿锁，锁不跨 await；拨测和 Cloudflare 的手动操作用核心的插件宿主里同一份插件实例，不另建。

域名池用 Tabler 浮窗显示「域名接入」指引和验证结果。`POST /admin/api/domains/:domain/access` 要求管理员会话和 JSON，仅接受已登记且格式合格的根域名及接入方式。已配置并启用时，Cloudflare 接入先调用现有插件，再走相同的公网验证。

公网验证使用短链配置的协议与端口，固定一次 DNS 查询得到的公网单播地址，拒绝混有非公网地址的结果。客户端关闭系统代理和重定向，保留 Host 和 TLS 主机名。DNS 查询限时 3 秒，HTTP 请求限时 5 秒，使用只读取响应头的 HEAD。公开路由返回绑定本进程、Host 和随机挑战的回源证明。验证阶段释放核心锁，写回时只有最新的验证标记可以更新入池状态。每个进程最多同时验证四条记录。

后台「网址状态」（`/admin/targets`，`src/admin/targets_api.rs`）按候选地址逐行列出检测结果，失败项高亮，可按状态筛选，能重测单条或全部，并能跳到对应短链的编辑页。接口是 `GET /admin/api/targets/status`（支持 `status` 筛选）、`POST /admin/api/targets/:id/check?candidate=候选编号`（省略候选编号时检测主地址）、`POST /admin/api/targets/check-all`，都要登录。短链编辑页有「目标网址」区块和「打开方式」「跳转方式」两个选择器，逐行校验写在 `assets/admin.js` 里。

短链：
- 创建和编辑时，入口域名必须是入口池里「前缀.根域名」形式的主机名，否则用中文报错。入口根域名还没入池时可以保存，页面提示先完成域名接入验证。
- 短码由存储层在创建时发出，后台接口和表单里都没有填短码的地方。改入口时存储层在新入口下再发一个，旧入口下已经发出的地址继续有效，页面会列出。
- 创建、列表、详情接口都返回 `short_code` 和 `short_url`。`short_url` 由 `PublicConfig` 按「HTTP 服务」一节的规则生成，历史短链地址也用同一规则。库里保存入口主机名和短码，已有记录在读取时直接生成地址。短链页面的地址文本、点击链接、复制按钮和二维码都使用这个地址。
- 短链列表在宽屏是表格，窄屏（≤991px）一条短链一张卡片，两种布局由同一份数据渲染。卡片从上到下是：编号和名称（浏览时右侧有编辑、删除）、备注（单行省略，点开看全文，没有备注就不占行）、最终访问地址及复制、二维码按钮、目标链接、链路图标组和「今日 / 近 7 天」人数、分类徽章。卡片容器是自适应网格（`repeat(auto-fill, minmax(min(100%, 360px), 1fr))`），宽度够放两张就双列、不够就单列（约 768px 起双列），奇数张时最后一张与其它卡片同宽、不拉满整行；卡片内的名称、备注、地址、目标链接单行省略，链路图标组放不下时整组折行，「今日 / 近 7 天」放不下时换到下一行左对齐。链路图标至少 32px 点击区域，宽度 ≥480px 时图标后带极短说明（例如「2 层」「嵌套」「跟随」），更窄时只留图标，点图标用 Tabler 的 tooltip 说明含义。筛选栏分成筛选区和操作区，窄屏时下拉、搜索框各占一行，操作按钮靠右，宽度 ≤400px 时收起总条数。
- 表格行和卡片由 `short_link_cell` 输出二维码按钮，短链列表共用一个 `assets/url-qr.html` 弹窗。点击时 `admin.js` 从当前行的 `.addr-link` 读取原始 `href`，交给浏览器中的 qrcode-generator 2.0.4 生成 SVG。编码器随主程序打包，由 `/admin/static/qrcode.js` 提供，仅在非空短链列表加载。单条编辑保存后，事件委托会读取替换后的行或卡片。

### 短链编辑与批量提交

短链列表默认显示「多选」和「新建短链」。首屏样式收起表格选择列和卡片复选框，模板默认隐藏选择栏和批量编辑按钮。点「多选」后，`admin.js` 切换列表的 `is-selecting` 类，用选择列替代单条操作列，工具栏显示「退出多选」和「批量编辑」。点行或卡片时跳过链接、按钮、复选框及其标签和提示图标，其余区域触发该条复选框。退出或在列表按 Esc 清空勾选，原位恢复浏览和按钮焦点。弹窗或批量编辑区优先响应 Esc。

表格和卡片共用按编号去重的选择集合，全选、半选、计数和编辑范围取当前可见编号。搜索在浏览器内过滤，隐藏的编号移出选择。切换分类时清空勾选，带上搜索参数 `q` 重新请求服务端筛选的列表。

列表的单条编辑用 `assets/url-editor.html` 的 Tabler 弹窗。打开时写入编辑地址，从同源 `/admin/urls/:id/edit` 读取表单，核对编号后将常用字段、线路和折叠设置移入弹窗。线路重排移动完整节点，按当前顺序提交目标编号、完整主链接、备用主机名列表、启用状态、权重和 VPN 标记。弹窗与独立编辑页共用表单校验和提交逻辑。关闭时中止读取、销毁草稿并恢复列表地址、滚动位置和焦点。迟到的响应只对发起读取的编辑实例有效。

提交期间锁定草稿和关闭操作。`PUT /admin/api/urls/:id` 在保存后用返回的 `UrlView` 和列表的同一组模板生成 `row_html` 和 `card_html`，连同 `id`、`categories` 和短链信息返回。脚本按编号替换两种布局中的记录，沿用原列表的访问人数。移出当前分类时移除对应节点，再执行本地搜索、计数和勾选同步。保存失败保留表单，错误显示在相关字段或弹窗正文内。

批量编辑区和步骤在打开时从 `assets/url-batch.html` 的模板挂载。取消时中止预览，恢复原多选列表的勾选、筛选、滚动位置和焦点。提交期间锁定草稿和返回操作，失败时保留草稿并提示错误。成功后按原分类和搜索词重新加载浏览列表，用接口返回的更新数和所选总数显示更新和跳过条数。

分类详情和网址状态页的单条编辑使用页内独立编辑区。取消时中止在途读取，在当前文档内恢复来源列表和焦点。直接访问或刷新单条编辑地址时由服务端渲染独立编辑页，取消地址固定为 `/admin/urls`。

`src/admin/url_batch.rs` 的两个 POST 接口沿用后台管理员会话和同源 JSON 请求规则。`/admin/api/urls/batch/preview` 读取所选短链的实际配置，按分类集合或逐线路原文计算差异。网址复用 `validate::target_link` 和根域名约束，解析只用于校验。页面用文本节点和 `mark` 展示前后值。有效预览凭据由进程内随机盐、操作规则、涉及的原记录和差异生成 SHA-256 摘要。

`/admin/api/urls/batch/apply` 只接收有变化的短链编号、原规则和预览凭据。在同一核心锁和 SQLite 事务内复算并比对，通过后才写分类关系或指定短链下命中线路的 `link`，同步更新对应候选和 `urls.link`。候选地址和次序参与预览摘要，检测状态不参与。冲突、校验或写入失败均整批回滚，重启前的预览需要重新生成。
