# 跳跳猫 TiaoTiaoMao

<img src="docs/images/tiaotiaomao-banner.webp" alt="跳跳猫 · 自托管短链管理，一只橘白猫跃过三个链环" width="100%" />

<p align="center">
  <img src="docs/images/tiaotiaomao-logo.png" alt="跳跳猫 Logo" width="96" />
</p>

<p align="center">
  <a href="https://github.com/moeacgx/tiaotiaomao/releases/latest"><img src="https://img.shields.io/github/v/release/moeacgx/tiaotiaomao?style=for-the-badge&amp;logo=github&amp;label=Release&amp;color=6549db" alt="GitHub 最新版本" /></a>
  <img src="https://img.shields.io/badge/Rust-Axum-20232a?style=for-the-badge&amp;logo=rust&amp;logoColor=white" alt="Rust 与 Axum" />
  <img src="https://img.shields.io/badge/SQLite-003b57?style=for-the-badge&amp;logo=sqlite&amp;logoColor=white" alt="SQLite" />
  <a href="https://github.com/moeacgx/tiaotiaomao/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/moeacgx/tiaotiaomao/ci.yml?branch=main&amp;style=for-the-badge&amp;label=CI" alt="主分支持续集成状态" /></a>
</p>

<p align="center">
  <a href="https://t.me/zhanzhangck"><img src="https://img.shields.io/badge/Telegram-站长仓库-blue?logo=telegram" alt="Telegram 频道：站长仓库" /></a>
  <a href="https://t.me/vpsbbq"><img src="https://img.shields.io/badge/Telegram-NexHub_AI社区-blue?logo=telegram" alt="Telegram 交流群：NexHub AI 社区" /></a>
</p>

**跳跳猫** 是一个基于 Rust、Axum 和 SQLite 的自托管短链管理工具。短链入口固定，目标网址可以随时更换，已经分享出去的链接和二维码继续有效。

## ✨ 核心功能

- 🔗 **短链管理**　创建、编辑、搜索、批量修改和删除短链。
- 📱 **二维码**　从短链列表直接查看二维码，复制或分享完整短链。
- 🧭 **多线路跳转**　按权重和可用性选择目标，支持备用域名、随机中转和出口。
- 🌐 **域名调度**　管理入口、中转和出口域名，支持手动接入、Cloudflare 接入和域名拨测。
- 📊 **访问分析**　查看真人访问、蜘蛛访问、独立访客、访问趋势和最近访客。
- 🤖 **API 与 MCP**　通过 HTTP API 或 MCP 管理短链，支持密钥、权限和调用记录。
- 🛡️ **访问前提醒**　为指定目标设置 VPN 提醒，并按访客地区决定是否显示。

## 🖼️ 界面预览

截图使用演示数据，点击缩略图可查看大图。

<table>
  <tr>
    <td align="center" width="33%">
      <a href="docs/images/ui/dashboard.webp"><img src="docs/images/ui/thumbs/dashboard.webp" alt="今日分时访问量与近七天访问趋势" width="100%" /></a><br />
      <strong>数据概览</strong>
    </td>
    <td align="center" width="33%">
      <a href="docs/images/ui/links.webp"><img src="docs/images/ui/thumbs/links.webp" alt="短链列表、分类筛选和访问量" width="100%" /></a><br />
      <strong>短链管理</strong>
    </td>
    <td align="center" width="33%">
      <a href="docs/images/ui/domains.webp"><img src="docs/images/ui/thumbs/domains.webp" alt="入口池、中转池和出口池的域名与监测状态" width="100%" /></a><br />
      <strong>域名池</strong>
    </td>
  </tr>
  <tr>
    <td align="center">
      <a href="docs/images/ui/edit.webp"><img src="docs/images/ui/thumbs/edit.webp" alt="编辑短链的目标网址、线路权重和中转层数" width="100%" /></a><br />
      <strong>多线路配置</strong>
    </td>
    <td align="center">
      <a href="docs/images/ui/qr.webp"><img src="docs/images/ui/thumbs/qr.webp" alt="查看二维码并复制完整短链" width="100%" /></a><br />
      <strong>短链二维码</strong>
    </td>
    <td align="center">
      <a href="docs/images/ui/redirect.webp"><img src="docs/images/ui/thumbs/redirect.webp" alt="披风猫跳向下一个链环，显示第 2 跳的进度" width="100%" /></a><br />
      <strong>多跳进度</strong>
    </td>
  </tr>
</table>

## 🐳 Docker 部署（推荐）

准备好 Docker 后，在服务器执行：

```bash
git clone https://github.com/moeacgx/tiaotiaomao.git
cd tiaotiaomao

docker build -t tiaotiaomao:latest .
docker volume create tiaotiaomao-data
docker run -d \
  --name tiaotiaomao \
  --restart unless-stopped \
  -p 3000:3000 \
  -e ADMIN_COOKIE_SECURE=false \
  -v tiaotiaomao-data:/data \
  tiaotiaomao:latest
```

首次启动会自动生成随机管理员密码。先查看启动日志：

```bash
docker logs tiaotiaomao
```

使用日志中的用户名和密码打开 <http://127.0.0.1:3000/admin/login> 登录，登录后建议在 **账号设置** 修改密码。

`ADMIN_COOKIE_SECURE=false` 用于直接通过 HTTP 访问。接入 HTTPS 反向代理后，删除这一行即可。反向代理需要保留原始 `Host` 请求头。

SQLite 数据保存在 Docker 卷 `tiaotiaomao-data` 中。查看日志可以运行：

```bash
docker logs -f tiaotiaomao
```

## 🚀 开始使用

1. 在后台的 **域名池** 添加并验证入口域名。
2. 在 **短链** 页面创建短链，填写目标网址并保存。
3. 从列表复制短链，或点击二维码图标查看二维码。

更换短链的目标网址后，原来的入口地址和二维码仍然有效。

## 📚 详细文档

- [功能规格](docs/spec.md)
- [系统架构](docs/architecture.md)
- [域名监测插件](docs/plugins/monitor.md)
- [Cloudflare 插件](docs/plugins/cloudflare.md)
- [开发约定](AGENTS.md)

### 目标网址访问前提醒

在目标线路上勾选 **需 VPN 打开** 后，符合条件的访客会先看到提醒页面，再点击 **继续访问** 打开目标网址。后台也可以配置可选的 VPN 购买链接。
