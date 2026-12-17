<div align="center">

<img src="assets/banner.png" alt="Daily Board Banner" width="100%" />

<br />
<br />

# Daily Board

**Local-First Daily Task Check-Off Board & Google Calendar Sync for Google Antigravity**

**面向 Google Antigravity 的本地优先每日任务核销看板 · 双向同步 Obsidian / Markdown 与 Google Calendar**

[![Release](https://img.shields.io/github/v/release/3192575523/daily-board?style=flat-square&color=3b82f6)](https://github.com/3192575523/daily-board/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/3192575523/daily-board/ci.yml?style=flat-square&label=CI)](https://github.com/3192575523/daily-board/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/Engine-Rust%202021-orange?style=flat-square&logo=rust)](rust/Cargo.toml)
[![MCP](https://img.shields.io/badge/MCP-2025--03--26-34d399?style=flat-square)](mcp_config.json)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue?style=flat-square)](LICENSE)

[核心特性](#-核心特性) · [架构设计](#-架构设计) · [快速安装](#-快速安装) · [Google-日历配置](#-google-calendar-直连配置) · [对话与-MCP-工具](#-对话与-mcp-工具) · [本地开发](#-本地开发与构建)

</div>

---

## 简介

**Daily Board** 是一款专为 **Google Antigravity** 打造的轻量、零订阅费、本地优先每日任务与日程插件。核心引擎完全采用 **Rust** 编写，将 **Antigravity 原生侧边栏看板**、**右侧 Overview 紧凑卡片**、**自然语言对话核销（MCP）**、**Obsidian / 纯文本 Markdown 日记** 与 **Google Calendar API v3 直连** 统一到同一份纯文本数据源上。

- 不依赖第三方云端 SaaS，所有任务永久掌握在你自己的 `YYYY-MM-DD.md` 文件中；
- 在聊天框一句话就能添加、核销、结转任务或写入谷歌日程，同时右侧卡片与完整看板 **1 秒内实时同步**；
- 内置可视化设置面板，一键切换自定义 Obsidian / Markdown 文件夹、导入你自己的 Google Desktop OAuth 凭证、自由开关右侧 Overview 卡片嵌入。

---

## ✨ 核心特性

| 维度 | 能力说明 |
| :--- | :--- |
| **三端实时同步** | 右侧 Overview 紧凑卡片 + `Plugins > Daily Board` 完整侧边栏看板 + 聊天对话 MCP 工具，共享同一个 Rust 引擎与 Markdown 数据源，`fs.watch` 毫秒级监听外部编辑。 |
| **本地优先 Markdown** | 标准 `YYYY-MM-DD.md` 格式（带 YAML Frontmatter、日程区、P0/P1 任务勾选框、核销时间戳与完成率统计），天然兼容 **Obsidian**、Logseq 与任意文本编辑器。 |
| **右侧 Overview 嵌入** | 可选挂载于 Antigravity 右侧 Overview 面板底部（若同时安装了 `agy-colab-panel`，会自动整齐排布在 `Colab 算力` 卡片正下方），随时支持一键开关与折叠。 |
| **Google Calendar 直连** | 内置标准 OAuth 2.0 **PKCE** 回环授权与令牌自动续期；支持拉取当日外部日程、创建定时/全天日程，并支持将每日任务自动同步为手机 Google Calendar 全天日程（P0 红 / P1 蓝 / 核销后自动加 `✓` 变绿 / 删除同步移除），支持自动探测本机代理或自定义 HTTP/SOCKS5 代理。 |
| **Rust 零依赖引擎** | 单二进制文件、低内存占用、原子写盘防损坏、跨平台支持 **Windows x64 / macOS (Apple Silicon & Intel) / Linux x64**。 |
| **零密钥安全设计** | 仓库与配置中不包含任何硬编码路径、账号或凭证；OAuth `client_secret.json` 与 `calendar_token.json` 仅保存在用户本机 `plugin_data` 目录（Unix 自动 `0600` 权限）。 |

---

## 🏗 架构设计

```text
+-------------------------------------------------------------------------+
|                         Google Antigravity App                          |
|                                                                         |
|  +---------------------------+      +--------------------------------+  |
|  |  Chat Agent (对话交互)     |      |  Sidecar Web UI & Overview     |  |
|  |  "今天还剩多少任务？"      |      |  - Plugins > Daily Board 面板  |  |
|  |  "把测试任务核销掉"        |      |  - 右侧 Overview 紧凑卡片(可选)|  |
|  +-------------+-------------+      +---------------+----------------+  |
|                | MCP (stdio JSON-RPC 2.0)           | SidecarApp + IPC  |
|                v                                    v                   |
|        bin/launch-mcp.mjs                  sidecars/daily-board/        |
|                |                                    |                   |
+----------------+------------------------------------+-------------------+
                 |                                    |
                 +-----------------+------------------+
                                   v
                 +------------------------------------+
                 |   Rust Core Engine (daily-board)   |
                 |  - Markdown 双向解析与原子落盘      |
                 |  - Settings 持久化 (settings.json) |
                 |  - Google Calendar API v3 + PKCE   |
                 +--------+------------------+--------+
                          |                  |
              fs.watch 实时监听       HTTPS (rustls + 代理探测)
                          v                  v
          +-----------------------+  +-------------------------+
          |  Obsidian / Markdown  |  |   Google Calendar API   |
          |  YYYY-MM-DD.md        |  |   Primary Calendar v3   |
          +-----------------------+  +-------------------------+
```

---

## 🚀 快速安装

### 方式一：下载 GitHub Release 预编译包（推荐，零编译开箱即用）

1. 前往 [Releases 页面](https://github.com/3192575523/daily-board/releases) 下载对应系统的压缩包：
   - Windows x64: `daily-board-vX.Y.Z-win32-x64.zip`
   - macOS Apple Silicon: `daily-board-vX.Y.Z-darwin-arm64.tar.gz`
   - macOS Intel: `daily-board-vX.Y.Z-darwin-x64.tar.gz`
   - Linux x64: `daily-board-vX.Y.Z-linux-x64.tar.gz`
2. 解压到 Antigravity 全局插件目录：
   - **Windows**: `%USERPROFILE%\.gemini\config\plugins\daily-board\`
   - **macOS / Linux**: `~/.gemini/config/plugins/daily-board/`
3. 在 Antigravity 左侧 **Customizations > Installed** 中启用 **Daily Board**（如菜单未刷新，重启一次 Antigravity 即可）。

### 方式二：通过 Antigravity CLI 从 GitHub 安装并本地编译

> 前置依赖：Node.js 20+、Rust 工具链（`cargo`）。

```bash
# 1. 使用 Antigravity 官方 CLI 拉取插件仓库
agy plugin install https://github.com/3192575523/daily-board

# 2. 编译 Rust 核心引擎（macOS / Linux）
cd ~/.gemini/config/plugins/daily-board/rust
cargo build --release

# Windows PowerShell:
# cd "$env:USERPROFILE\.gemini\config\plugins\daily-board\rust"
# cargo build --release
```

`bin/launch-mcp.mjs` 与 Sidecar 会自动识别 `rust/target/release/daily-board(.exe)`，无需额外配置路径。

---

## ⚙️ 配置 Obsidian 目录与右侧 Overview 卡片

安装并重启 Antigravity 后：

1. 点击右侧 **Plugins > Daily Board** 打开完整看板窗口；
2. 点击右上角 **「设置」** 按钮：
   - **Markdown / Obsidian 任务目录**：填写你的 Obsidian 每日笔记目录（例如 `D:\Notes\01-Daily` 或 `~/Obsidian/01-Daily`），留空则默认存放在插件本地数据目录 `daily/` 下；
   - **网络代理（可选）**：留空会自动探测环境变量及本地 `127.0.0.1:7890`，填写 `direct` 可强制直连；
3. 顶部 **「右侧概览嵌入」** 开关可随时开启或关闭右侧 Overview 卡片。

> **关于右侧 Overview 嵌入**：该功能采用与 `agy-colab-panel` / `agy-powertools` 相同的非侵入式 `DevToolsActivePort` 调试端口挂载机制，**不会修改任何 Antigravity 客户端文件或 `app.asar`**。如果未开启远程调试端口，完整侧边栏看板与全部 MCP 对话工具仍可 100% 独立使用。

---

## 📅 Google Calendar 直连配置

Daily Board 使用你自己的 Google Cloud Desktop OAuth 凭证直连 Google Calendar API v3（数据不经过任何第三方中转服务器）：

1. 打开 [Google Cloud Console](https://console.cloud.google.com/)，新建或选择一个项目；
2. 进入 **API 和服务 > 库**，搜索并启用 **Google Calendar API**；
3. 进入 **Google Auth Platform > 目标对象（Audience）**：
   - 应用类型选择 **外部（External）**；
   - 在 **测试用户（Test users）** 中添加你自己的 Gmail 邮箱；
4. 进入 **数据访问权限（Data Access）**，添加范围 `https://www.googleapis.com/auth/calendar.events`；
5. 进入 **客户端（Clients） > 创建客户端**，类型选择 **桌面应用（Desktop app）**，下载生成的 `client_secret_*.json`；
6. 打开 Antigravity 中的 **Plugins > Daily Board > 设置**，点击 **「选择 .json 文件」**（或直接粘贴 JSON 内容）并点击 **「保存设置」**；
7. 点击看板或右侧卡片里的 **「授权连接 Google 日历」**，在默认浏览器中完成一次性授权即可自动同步今日日程。

---

## 💬 对话与 MCP 工具

启用插件后，你可以直接用自然语言和 Antigravity 对话管理当日任务：

- *"今天还剩多少任务没干？顺便同步一下谷歌日历"*
- *"记两个 P0 任务：完成架构评审、修复回归测试"*
- *"把架构评审那条任务核销掉"*
- *"把昨天没做完的任务全部结转到今天"*
- *"帮我在谷歌日历里加一个今天 15:00-16:00 的项目复盘"*

### 内置 11 个 MCP 工具

| 工具名称 | 功能说明 |
| :--- | :--- |
| `open_daily_board` | 打开/刷新 Daily Board 并返回当日完整结构化状态 |
| `daily_get_day` | 读取指定日期（默认今天）的任务、进度百分比与已同步日程 |
| `daily_add_task` | 添加单个或批量（`titles`）任务，支持 `P0` / `P1` 优先级 |
| `daily_toggle_task` | 按任务 ID（如 `t1`）或标题关键词一键核销 / 撤销核销 |
| `daily_delete_task` | 按任务 ID 或关键词删除指定任务 |
| `daily_carry_over` | 将昨日（或指定 `from_date`）未完成任务自动去重结转到今日 |
| `daily_sync_calendar` | 直连 Google Calendar API v3 拉取最新日程并写入当日 Markdown |
| `daily_add_calendar_event` | 向 Google Calendar 主日历创建定时（`HH:MM`）或全天日程 |
| `daily_calendar_auth` | 查询授权状态（`status`）、发起 PKCE 授权（`start`）或断开授权（`disconnect`） |
| `daily_get_settings` | 读取当前任务目录、代理设置与凭证就绪状态（脱敏，不含任何密钥） |
| `daily_update_settings` | 动态更新 Markdown 目录、日历标签、代理地址或断开日历授权 |

---

## 📄 生成的 Markdown 格式示例

```markdown
---
date: 2026-12-17
type: daily-tasks
calendar_account: primary
---

# 2026-12-17 今日任务清单

## 今日日程（Google Calendar 同步）
> 最近同步时间：2026-12-17 09:30（日历 `primary`）
- [14:00-15:00] 团队架构评审

## 核心必做（P0）
- [x] 完成性能基准测试 (11:20)
- [ ] 发布 Daily Board v0.3.0

## 普通待办（P1）
- [ ] 整理本周技术笔记

## 今日进度
- 已完成：1 / 3（还剩 2 项，完成率 33%）
```

---

## 🔒 隐私与安全

- **零遥测、零云端中转**：除直连 Google 官方 `accounts.google.com`、`oauth2.googleapis.com` 与 `www.googleapis.com`（仅在用户主动配置 Google 日历时触发）外，不发起任何外部网络请求。
- **凭证本地隔离**：用户导入的 `client_secret.json` 与 `calendar_token.json` 仅存储在 `~/.gemini/antigravity/plugin_data/daily-board/`，不在 UI 或 MCP 响应中回显明文密钥。
- **原子文件写入**：Markdown 清单、设置与令牌均通过临时文件 + 原子重命名落盘，避免异常中断损坏笔记。

---

## 🛠 本地开发与构建

```bash
# 运行 Rust 单元测试
cd rust
cargo test

# 编译 Release 二进制
cargo build --release

# 校验 Node Sidecar 与启动脚本语法
cd ..
node --check bin/launch-mcp.mjs
node --check sidecars/daily-board/main.mjs
node --check sidecars/daily-board/native-overview.mjs
```

### 目录结构

```text
daily-board/
├── plugin.json                    # Antigravity 插件清单
├── mcp_config.json                # 跨平台 MCP 启动配置
├── assets/                        # 插件图标 (logo.png) 与 README Banner
├── bin/launch-mcp.mjs             # 跨平台 Rust 二进制定位与启动器
├── skills/daily-tasks/SKILL.md    # 配套 Agent 对话工作流技能
├── sidecars/daily-board/          # Antigravity Sidecar 面板与右侧概览卡片
│   ├── sidecar.json
│   ├── main.mjs
│   ├── index.html
│   └── native-overview.mjs
└── rust/                          # Rust 核心引擎源码 (MCP + Markdown + Calendar)
    ├── Cargo.toml
    └── src/
        ├── main.rs
        ├── settings.rs
        ├── markdown.rs
        └── calendar.rs
```

---

## License

Released under the [MIT License](LICENSE).
