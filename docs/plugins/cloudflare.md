# Cloudflare 插件

Cloudflare 是第二个插件。它是编译进主程序的模块，不是可热插拔的动态库。核心拥有三个域名池，这个插件只负责把根域名接到 Cloudflare：zone、被代理的 `@` 和 `*` 记录、SSL 灵活模式和边缘证书。边界见 `docs/architecture.md`。

插件通过 Cloudflare v4 API 工作。HTTP 请求用 rustls，不依赖系统 OpenSSL。插件自己不保存任何域名状态：它把做了什么报告给宿主，核心负责存储，并决定这条根域名能不能入池。

## 配置

配置有两个来源，优先级是：后台设置，其次环境变量，都没有就是缺失。后台设置存在数据库的 `plugin_settings` 表里，环境变量由服务启动时读取。Cloudflare 页顶部的「插件设置」入口显示状态徽标（已启用配置完整 / 已启用缺配置 / 已停用），缺配置或已停用时额外显示说明。点入口、从插件管理页进入设置，或在缺配置时尝试接入域名，都会打开同一个设置浮窗。浮窗内可填写、保存和测试连接，失败时保留输入并显示结果。浮窗支持窄屏滚动，可用 Esc 或关闭按钮退出，关闭后焦点回到入口。域名状态和接入结果在主页面，配置摘要放在底部。每一项标出当前用的是「后台设置」「环境变量」还是「未设置」。清除后台设置后，这一项退回读环境变量。

前三项必需（API 令牌、账号 ID、源站 IP）。缺任何一项，这次添加不发任何请求，结果是 `config_error`，原因里列出所有缺的项。SSL 用灵活（flexible）模式，不需要源站证书，所以没有证书目录这一项。

- `CLOUDFLARE_API_TOKEN`：API token，不写入仓库，日志和调试输出里不出现。需要 Zone、DNS 记录和 Zone 设置（SSL）的编辑权限，不需要 Origin CA 权限，权限名以 Cloudflare 控制台为准。
- `CLOUDFLARE_ACCOUNT_ID`：账号 ID，创建 zone 时使用。
- `TIAOTIAOMAO_SOURCE_IP`（旧名 `MULTIHOP_SOURCE_IP`）：源站地址。IPv4 写 A 记录，IPv6 写 AAAA 记录。写不成 IP 地址就是配置错误。
- 已废弃：旧版本的 `MULTIHOP_CERT_DIR`（后台设置或环境变量里留着的都一样）不再读取，不显示，也不报错。
- `TIAOTIAOMAO_CLOUDFLARE_SYNC_SECS`（旧名 `MULTIHOP_CLOUDFLARE_SYNC_SECS`）：定时任务的间隔（秒），可选，整数，至少 30，不填按 600。

### 在后台改配置

- 保存前校验：源站 IP 必须是合法的 IPv4 或 IPv6，同步间隔必须是整数且至少 30。任何一项不合格，整次保存都不写入，返回中文提示。
- 获取源站 IP：打开设置浮窗时，后台设置和环境变量都没有有效源站 IP，且输入框尚未改动或填入检测结果，才自动检测。源站 IP 字段旁可以随时点「自动获取」或「手动编辑」。检测通过已登录后台的 JSON 接口发起，服务器直接请求 `https://api64.ipify.org/`，总超时 5 秒，只接受公网单播 IPv4 或 IPv6。请求不使用访客地址、后台请求头或 Cloudflare 令牌。代理或 NAT 场景中，检测出的公网出口地址可能与实际回源地址不同，请核对或手动填写。
- 检测成功只填表，显式保存后才更新插件配置。检测失败会保留输入，在字段旁提示重试或手动填写。检测中关闭浮窗、开始手动编辑或保存会忽略迟到的结果，连续点击只发起一次检测。
- 密钥不回显：令牌保存后，接口和页面都只显示「已设置（末 4 位 xxxx）」。编辑框默认是空的，空表示不修改；「清除后台设置」按钮删掉后台保存的值，退回读环境变量。令牌不出现在日志和错误里。
- 不用重启：每一次使用配置（定时任务每一轮、后台手动接入、测试连接）都重新读当前值，保存后下一次就是新值。同步间隔在每一轮结束后重新读，从下一次等待起生效。
- 测试连接：Cloudflare 页的「测试连接」用当前配置里的令牌调 `GET /user/tokens/verify`，显示成功或失败。失败只显示中文原因（连不上、令牌不被接受、令牌已过期、返回内容无法识别），不显示 Cloudflare 的原始返回。
- 启停：插件管理页（`/admin/plugins`）可以停用这个插件，停用后定时任务每一轮都跳过。

根域名只接受小写 ASCII 标签，用点分隔，IDN 用 punycode。不合格的根域名在发任何请求之前就被拒绝，因为它会被用作目录名。

## 添加根域名

添加一条根域名按下面的顺序执行。每一步都可以重复执行：重试会接着上次停下的地方继续，不会重复创建。

1. **zone**：先按名字查。账号里已有就直接用，不再创建。没有就创建，并把 Cloudflare 返回的 `name_servers` 带回给调用方。
2. **`@` 和 `*` 记录**：各写一条被代理（`proxied=true`）的记录，内容是源站地址。按完整名字（`根域名`、`*.根域名`）查找已有记录：
   - 已有一条类型、地址、代理状态都符合的，直接使用它的 ID，不重复创建。
   - 同名已有别的记录，不覆盖、不新建，这一步失败，原因里写明冲突的那条。
   - 每写成一条，立刻把 ID 交给核心存储。
3. **SSL 模式**：设为灵活（flexible），API 是 `PATCH /zones/{zone_id}/settings/ssl`，值是 `flexible`。设置后再读回一次，Cloudflare 回报的值不是 `flexible` 就算这一步失败，原因用中文写明。灵活模式下访客到 Cloudflare 是 HTTPS，Cloudflare 到源站是 HTTP，所以不需要源站证书，本机不生成密钥和 CSR，也不写任何证书文件，不调用 Origin CA。
4. **NS 是否已切**：只看 zone 的状态，`active` 是已切，`pending` 是未切。不做任何 DNS 查询。
5. **边缘证书**：访客到 Cloudflare 仍然是 HTTPS，所以这一步保留。用 Cloudflare 的通用证书。证书包类型是 universal、状态是 active，并且覆盖根域名和 `*.根域名`，才算成功。还没有就是失败，稍后重试。

NS 切换不能靠 API 完成，要在注册商或当前的 NS 托管处改成返回的 NS。

## 结果

每次添加都返回一份结果：状态、停在哪一步、原因、zone ID、两条记录 ID、SSL 模式、NS。

| 状态 | 含义 |
| --- | --- |
| `success` | zone 是 active，记录、SSL 灵活模式、边缘证书都就绪 |
| `dns_failed` | zone、`@` 或 `*` 这一步失败 |
| `ssl_failed` | SSL 模式或边缘证书这一步失败（旧版本存下的 `cert_failed` 是它的旧名，页面照常显示） |
| `ns_not_switched` | zone 还是 pending |
| `config_error` | 配置缺失或无效，或根域名不合格，什么都没做 |

失败时结果里写明停在哪一步（zone、`@` 记录、`*` 记录、SSL 模式、边缘证书）和原因。已经写成功的部分照常返回，不会因为后面失败而丢掉。

### NS 未切

zone 是 pending 时，结果是 `ns_not_switched`，带上要切换的 NS。这时 `@`、`*` 记录和 SSL 模式照常完成，边缘证书要等 zone 变成 active 才有，所以不检查。这条根域名不入池。NS 切好之后，对同一条根域名再添加一次：zone、记录、SSL 模式都复用，只补上边缘证书检查，通过就入池。

## 入池

入池由核心决定。核心拿到结果后：

- 状态是 `success`，并且结果已存入存储，才把这条根域名设为已入池。
- 其他任何状态，或者存储失败，这条根域名都保持未入池，原因写在结果里。
- 添加前这条根域名必须已经在池子列表里（未入池）。不在列表里的直接拒绝，不发请求。

## 运行时

定时任务在主程序启动时一定启动。每一轮开始前先读当前的启用状态和配置：插件被后台停用，或三个必需项缺任何一项，就跳过这一轮，日志里写明原因，新添加的根域名也就一直是未入池。服务照常启动，补上配置后下一轮就会运行，不用重启。

定时任务每隔 `TIAOTIAOMAO_CLOUDFLARE_SYNC_SECS` 秒（后台设置或环境变量，默认 600，最小 30）把池子里还没入池的根域名按上面的流程处理一遍，每条单独判断。NS 还没切的根域名，下一轮会再试，切好之后补上边缘证书检查，通过就入池。上次删除失败、正等着重试删除的根域名不会被重新添加。

## 批量

批量添加和批量删除都是逐条处理，一条失败不影响其他条，结果按输入顺序返回。

添加的每条结果包含：是否入池、状态、失败的那一步、原因、新建 zone 时要切换的 NS。删除的每条结果包含：是否已删除、原因。

## 灵活模式和 80 端口回源

SSL 用灵活（flexible）模式：访客到 Cloudflare 是 HTTPS，Cloudflare 到源站是 HTTP。所以源站不需要证书，本机不保存任何密钥或证书文件。

- Cloudflare 用 HTTP 的 80 端口回源，本程序默认监听 3000。部署时要让服务器的 80 端口转到本程序，比如用 nginx 或 Caddy 反代，或者把 `TIAOTIAOMAO_PORT` 设成 80。
- 回源这一段没有加密，这是灵活模式的代价。
- 后台 Cloudflare 页上方有同样的说明。

## 存储

核心把每条根域名的状态存在 SQLite 的 `cloudflare_metadata` 表里，重启不丢：

- `zone_id`、`at_record_id`、`wildcard_record_id`：删除用这三个。
- `cert_configured`、`ns_switched`：SSL 灵活模式和边缘证书是否就绪、NS 是否已切。
- `ssl_mode`：Cloudflare 读回确认过的 SSL 模式（`flexible`）。旧版本用 strict 接入的行这一列是空的。
- `cert_path`、`cert_key_path`：旧版本留下的列，不删除，新接入的域名一律留空，页面不再显示。
- `status` 的旧值 `cert_failed` 仍然能读出来，页面显示为「SSL 或证书失败」，不会报错。
- `status`、`failed_step`、`last_error`：最近一次的状态、停在哪一步、原因。
- `ns_records`：zone 还是 pending 时要切换的 NS。

每一步写成功就存一次，所以 `@` 写成功、`*` 失败时，`@` 的 ID 已经在存储里。下次重试或删除能处理这部分。重试时如果前一次已经存下的记录 ID 这一次没走到，也不会被清掉。

旧版本的数据库在启动时自动补上新增的列，已有的行保留，状态是 `unknown`。

## 删除

删除一条根域名时，核心先从 `cloudflare_metadata` 读出 zone ID 和两条记录 ID，再让插件按 ID 删除 `@` 和 `*`。因为 ID 在存储里，重启之后也能删。

- 两条都删掉（Cloudflare 已经没有的记录也算删掉），核心再删存储里的元数据和池子里的那条记录。
- 有一条删不掉，没删掉的记录 ID 留在存储里，状态是 `delete_failed`，原因写在结果里。这条根域名先退出池子，但记录保留，之后可以重试删除。
- 只写了 `@` 就失败的根域名，删除时只删存在的那一条。

删除只动记录和池子。zone、SSL 模式都不动。核心也不改写已经存下的主机名。

## API 文档引用

对应的端点在代码注释里也写了文档链接：

- 查询 zone：https://developers.cloudflare.com/api/resources/zones/methods/list/
- 创建 zone：https://developers.cloudflare.com/api/resources/zones/methods/create/
- 查询 DNS 记录：https://developers.cloudflare.com/api/resources/dns/subresources/records/methods/list/
- 创建 DNS 记录：https://developers.cloudflare.com/api/resources/dns/subresources/records/methods/create/
- 删除 DNS 记录：https://developers.cloudflare.com/api/resources/dns/subresources/records/methods/delete/
- SSL 模式：https://developers.cloudflare.com/api/resources/zones/subresources/settings/methods/edit/ 和 https://developers.cloudflare.com/ssl/origin-configuration/ssl-modes/
- 通用证书包：https://developers.cloudflare.com/api/resources/ssl/subresources/certificate_packs/methods/list/ 和 https://developers.cloudflare.com/ssl/edge-certificates/universal-ssl/

## 后台手动接入

后台的 Cloudflare 页可以对选中的根域名手动跑一遍添加流程，不必等定时任务。手动接入用的是核心插件宿主里的同一份 Cloudflare 插件，走上面同样的流程，每条单独判断，只有 DNS、SSL 模式和边缘证书都成功才入池。手动接入同样读当前配置（后台设置优先，其次环境变量），保存后不用重启。页面只显示每一项的来源，令牌只显示末 4 位。

## 改为灵活模式

用旧版本（Full strict）接入过、已经入池的域名，定时任务不会去动它们。后台 Cloudflare 页的域名表里，SSL 模式不是 `flexible` 的域名有「改为灵活模式」按钮，点开是页内模态框，确认后调用 `POST /admin/api/plugins/cloudflare/domains/<根域名>/ssl-flexible`。它只重新设置 SSL 模式并读回确认，不重做 zone、记录和证书这些步骤。成功后更新存储里的 `ssl_mode`；失败返回中文原因，存储保持原样。这个域名还没有接入 Cloudflare 时，接口提示先接入。
