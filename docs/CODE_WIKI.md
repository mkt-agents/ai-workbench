# AI Workbench — Code Wiki

> 完整的项目代码知识百科，覆盖架构、模块、关键类函数、依赖关系与运行方式。

2026-12-09 导航更新：`src/lib/navStructure.tsx` 中的 `ai` 依次包含 Harness 与 `ai-models`（模型广场），随后 `collaboration` 分组依次包含 `desktop-apps`（快捷应用，原协同办公窗口接入页）、`drafts`、`snippets`。`App.tsx` 按 `defaultOpen` 初始化分组展开；`navCustomize.ts` 在旧用户组序中按相邻默认组插入新组。旧 `app-launcher` 启动器仍已删除。

---

## 目录

- [1. 项目概述](#1-项目概述)
- [2. 技术栈](#2-技术栈)
- [3. 目录结构](#3-目录结构)
- [4. 整体架构](#4-整体架构)
- [5. 启动流程](#5-启动流程)
- [6. 前端核心模块](#6-前端核心模块)
- [7. 前端组件层](#7-前端组件层)
- [8. Rust 后端核心模块](#8-rust-后端核心模块)
- [9. 数据库设计](#9-数据库设计)
- [10. Tauri IPC 命令完整清单](#10-tauri-ipc-命令完整清单)
- [11. 依赖关系图](#11-依赖关系图)
- [12. 运行与调试](#12-运行与调试)
- [13. 打包与发布](#13-打包与发布)
- [14. 扩展指南](#14-扩展指南)

---

## 1. 项目概述

**AI Workbench** 是一个基于 **Tauri v2** 的 Windows 桌面应用，定位为 **AI 驱动的开发工具箱**。它将以下能力整合到一个统一界面中：

| 能力域 | 功能 |
|--------|------|
| **AI 工作台** | DeepSeek Harness 本地服务托管、模型广场（多厂商）、天玑（含流式 + 多轮）、代码片段与工作暂存、快捷应用（本机应用扫描 / 启动 / 运行态，2026-10-21 从系统工具移进这一组）、协同办公（接管本机应用窗口并嵌入，原名「桌面应用」；2026-11-07 起支持可取消启动等待、白话错误卡 + 手动选窗、应用库统一搜索流与扫描失败重试、多槽位单屏/并排布局，内置应用仅 DeepSeek Harness）；提示词优化已整体删除 |
| **账号资产** | Grok Build（原 Cursor）多身份一键切换（独立 profile 目录）、账号配额看板（多服务商授权额度；WorkBuddy 独立页已下线，扫码/签到入口在额度页，代码保留） |
| **工程管理** | Git 仓库批量管理 / 扫描 / 提交 / 静态+按需 AI 报告、Node.js / JDK / Maven / Python 运行时切换（改注册表 PATH，页面名「环境变量」） |
| **网络管理** | 常用站点（书签 + 用户脚本 + 独立弹窗浏览器）、公网隧道 Cloudflare Tunnel（临时 / 命名）；Hosts 已迁到系统工具 |
| **系统工具** | 工具箱页 10 个本地开发工具（顶部工具条，分转换/生成/解析/计算/系统五组；含「端口查杀」，HTTP 客户端已移除）；侧栏这一组 2026-10-21 起只剩它 |

产品标识：
- **identifier**: `com.ai-workbench.app`
- **当前版本**: `0.2.39`（以 `package.json` 为准，三处同步见 §13.1）
- **默认 DeepSeek 端口**: `3080`

---

## 2. 技术栈

### 前端（React + TypeScript）

| 技术 | 版本 | 用途 |
|------|------|------|
| React | 18.3 | UI 框架 |
| TypeScript | 5.5 | 类型安全 |
| Vite | 5.4 | 构建工具 + 开发服务器 |
| Zustand | 5.0 | 状态管理（`persist` + JSONStorage） |
| i18next | 26.4 | 国际化（zh-CN / en-US） |
| lucide-react | 1.33 | 图标库 |
| @tauri-apps/api | 2.0 | Tauri 前端绑定 |
| @tauri-apps/plugin-store | 2.0 | 前端 kv 存储（仅 settings） |
| @tauri-apps/plugin-global-shortcut | 2.3 | 全局快捷键（天玑 `Ctrl+Alt+K`） |

### 后端（Rust + Tauri）

| crate | 版本 | 用途 |
|-------|------|------|
| tauri | 2.x | 桌面框架（启用 `tray-icon`、`image-png`） |
| tauri-plugin-shell | 2 | Shell 命令执行 |
| tauri-plugin-store | 2 | Store 插件 |
| rusqlite | 0.33 (bundled) | SQLite 数据库 |
| serde / serde_json | 1 | 序列化 |
| serde_yaml | 0.9 | YAML 读写（DSH settings / Cloudflared config） |
| reqwest | 0.12 | HTTP 客户端（AI 模型请求、npm 查询） |
| tokio | 1 (full) | 异步运行时 |
| chrono | 0.4 | 时间戳格式化 |
| base64 / url / arboard / rand / encoding_rs | — | 基础工具 |
| windows | 0.61 | Windows API（`ReplaceFileW`、`CreateFileW` 等） |

---

## 3. 目录结构

```
ai-workbench/
│
├── src/                          # React 前端
│   ├── App.tsx                   # 主容器 + 侧边栏导航 + 标题栏
│   ├── main.tsx                  # 入口（hash 路由分发：主窗口 / 天玑 / 天玑气泡）
│   ├── styles/                   # 全局样式（data-theme 驱动的皮肤系统），按域分片
│   │   ├── index.css             # 按级联顺序 @import 全部分片（顺序即优先级）
│   │   ├── tokens.css            # 各主题 token（含 `--page-max-width`、overlay / ink / radius 刻度）
│   │   ├── theme-glass.css       # glass / ice / silver 共享磨砂覆盖层
│   │   ├── base.css / layout.css # 基础元素、body.resizing 清单 / 标题栏、侧栏、滚动条
│   │   ├── components.css / controls.css / modal.css / dropdown.css …  # 通用件
│   │   ├── <页面>.css            # git-pages / ai-hub / models / snippets / hosts / account-manager …
│   │   └── devtools.css          # 工具箱页（`.dt-*` / `.ports-*`）
│   ├── tauri.d.ts / vite-env.d.ts
│   │
│   ├── core/                     # 核心业务层
│   │   ├── index.ts              # 统一导出
│   │   ├── boot.ts               # 启动引导（bootApp）
│   │   ├── store.ts              # Zustand 全局状态（~1400 行，前端最大文件）
│   │   ├── store/helpers.ts      # optimisticUpdate / withTable / tauriInvoke
│   │   ├── store/invocations.ts  # 纯透传的 Tauri invoke 包装集合
│   │   ├── types.ts              # 所有实体 TypeScript 接口定义
│   │   ├── sqlite.ts             # DB 初始化占位（Rust 端完成真实初始化）
│   │   ├── storage.ts            # SQLite 适配层（db_load / db_save）
│   │   ├── constants.ts          # 前端魔法值集中地
│   │   ├── pathUtils.ts          # 路径规范化 / 比较 / 查找 workspace
│   │   └── cursorMatch.ts        # Cursor 账号匹配（email+name 对比）
│   │
│   ├── components/               # UI 组件层（全部无类型拆分，单文件单组件）
│   │   ├── AIAssistant.tsx       # 模型广场（CRUD + 连接测试 + 批量操作 + 分组；图标见 src/assets/ai-providers/）
│   │   ├── DeepSeekHarness.tsx   # DSH iframe 托管 + 启动/停止/端口配置
│   │   ├── SnippetsManager.tsx   # AI 工作台 → 提示词库，独立 snippets 路由 + CRUD / 参数替换 / JSON 导入导出
│   │   ├── AccountQuotaPanel.tsx # 账号额度看板（多服务商；样式见同名 .css）
│   │   ├── AiHubApp.tsx       # 天玑主窗口（hash 路由 #/ai-hub）
│   │   ├── AiHubBubble.tsx    # 天玑桌面悬浮气泡（#/ai-hub-bubble）
│   │   ├── GitManager.tsx        # Git 管理主页面（仓库总览）
│   │   ├── GitCommitPanel.tsx    # Git 提交面板（多仓 diff + AI 生成说明）
│   │   ├── GitReposPage.tsx      # Git 仓库列表页（批量绑定 / 建分支 / 切分支 / 拉取 / 推送，结果走 git/BatchReport）
│   │   ├── git/                  # 仓库页子组件：DiffModal / DiffViewer / MergeResolver / useDiffView / BatchReport（批量结果清单）
│   │   ├── CommitChangelist.tsx  # 文件变更列表组件
│   │   ├── CursorManager.tsx     # Cursor 多账号管理（切换 / 初始化 / 诊断）
│   │   ├── VersionSwitcher.tsx   # Node.js / JDK / Maven / Python 版本切换
│   │   ├── CloudflaredManager.tsx# 公网隧道（临时 / 命名隧道 + 日志流）
│   │   ├── HostsManager.tsx      # 系统 Hosts 读写 + 备份恢复
│   │   ├── PluginBrowser.tsx     # 常用站点（书签 + 用户脚本；脚本页含内置/自定义模板管理与分享，头部操作按容器宽度渐进收纳）
│   │   ├── WorkBuddyManager.tsx  # WorkBuddy 账号池 + 签到（侧栏已下线，恢复见 AGENTS.md）
│   │   ├── workbuddy/            # WorkBuddy 子组件（扫码/签到等；额度页仍复用部分）
│   │   ├── ModalTitleRow.tsx     # 弹窗标题行（Esc / 关闭）
│   │   ├── MarkdownView.tsx      # Markdown 渲染
│   │   ├── DevTools.tsx          # 工具箱页（顶部工具条 + 10 个工具，转换/生成/解析/计算/系统五组）
│   │   ├── devtools/             # 工具实现：JsonTool / EncoderTool / TimestampTool / CronTool /
│   │   │                         #   UuidTool / HashTool / JwtTool / RegexTool / CalculatorTool /
│   │   │                         #   PortKillerTool（端口查杀，本页唯一带后端命令的工具）
│   │   ├── aiHub/             # 天玑窗子组件：AskPanel（布局）→ AskThread / AskComposer / AskEmpty / AskErrorCard；
│   │   │                      #   AiHubHeader、PermissionPicker（四档权限）、AgentActivity（步骤详情 / diff 审批）；
│   │   │                      #   hooks：useAskStream / useRepoFocus / useAnswerActions / useAiHubWindow 等
│   │   ├── GitReportsPage.tsx    # Git 报告页（五视图 + 筛选 + 导出）
│   │   ├── TestReportPanel.tsx   # 报告面板（概览 / 改动 / 提交 / API / AI）
│   │   ├── reportTypes 见 testReportTypes.ts；useFilteredFiles.ts 为报告筛选 hook
│   │   ├── UpdateBanner.tsx      # 新版本提示条（点「查看更新」开升级弹窗）
│   │   ├── UpdateModal.tsx       # 升级弹窗：更新日志预览 + 应用内下载/安装（进度可取消）
│   │   ├── DropdownMenu.tsx / MultiSelectDropdown.tsx  # 通用下拉
│   │   ├── Settings.tsx          # 设置页（常规 / 菜单 / 天玑 / 用量 / 关于）
│   │   ├── TianjiAssistantPage.tsx # 天玑设置面板（交互权限 / 助手能力 / 预算兼容 / 联网扩展）
│   │   ├── ErrorBoundary.tsx     # React 错误边界
│   │   ├── ConfirmModal.tsx      # 确认对话框 + Provider（Context）
│   │   ├── AccountManagerModal.tsx     # Git 账号弹窗
│   │   ├── BatchIdentityModal.tsx      # 批量身份弹窗
│   │   ├── BatchBranchModal.tsx        # 批量建分支 / 切换分支弹窗（建分支可选基点 + 「只在 origin 上建」）
│   │   ├── RepoBindingModal.tsx        # 仓库绑定弹窗
│   │   ├── ScanReposModal.tsx          # 扫描 Git 仓库弹窗
│   │   ├── RuntimeInstallModal.tsx      # 运行时安装弹窗
│   │   └── AppLogoMark.tsx             # Logo 组件
│   │
│   ├── hooks/                     # 自定义 React Hooks
│   │   ├── useTauriEvent.ts      # Tauri 事件订阅封装
│   │   └── useInvokeError.ts     # invoke 错误处理
│   │
│   ├── lib/                       # 业务工具库
│   │   ├── aiProviders.ts       # AI 厂商 provider 列表 + 显示元数据
│   │   ├── aiProviderLogos.ts   # 模型广场提供商品牌图（Vite import：src/assets/ai-providers/）
│   │   ├── providerLogos.ts     # 账号额度侧栏/卡片品牌图（src/assets/providers/ + 本机图标）
│   │   ├── quotaProviders.ts    # 额度侧栏服务商目录（数组序 = 侧栏序）+ 看板卡片偏好 + 安装检测（注册表 + 商店包）
│   │   ├── aiText.ts             # AI 纯文本的围栏剥离 / `##` 章节切分
│   │   ├── browser.ts            # 打开浏览器窗口（webview）+ 用户脚本注入筛选
│   │   ├── webTools.ts           # URL 规范化 / `@match` 通配判定 / newId（唯一主键）
│   │   ├── pluginHotkeys.ts      # 书签全局快捷键注册（应用层，切页不失效）
│   │   ├── floatingMenu.ts       # 悬浮菜单定位计算
│   │   ├── reportAi.ts           # AI 用例行解析 `parseAiLine()`（与后端 `output_rules()` 成对）
│   │   ├── reportRisk.ts         # 报告风险展示分类（纯前端侧）
│   │   ├── workbuddy.ts          # WorkBuddy 前端适配辅助
│   │   ├── aiHubShortcut.ts   # 全局快捷键注册
│   │   ├── snippets.ts           # 片段 {{param}} 替换引擎
│   │   ├── theme.ts              # 主题应用（documentTheme + CSS 类切换）
│   │   └── version.ts            # 版本号语义比较
│   │
│   ├── i18n/                      # i18next 配置
│   │   ├── config.ts
│   │   └── locales/index.ts
│   │
│   └── locales/                   # 翻译文件
│       ├── zh-CN/*.json          # 中文
│       └── en-US/*.json          # 英文
│
├── src-tauri/                      # Rust 后端
│   ├── Cargo.toml
│   ├── tauri.conf.json
│   ├── build.rs
│   ├── icons/                     # 多平台图标
│   ├── capabilities/default.json
│   ├── src/
│   │   ├── main.rs                # 二进制入口（thin，调用 lib::run）
│   │   ├── lib.rs                 # Tauri Builder + invoke_handler + setup
│   │   │
│   │   ├── db_commands.rs         # SQLite db_load / db_save
│   │   ├── git_commands.rs        # 全部 Git 相关命令（status/commit/push/pull/diff/scan…）
│   │   ├── ai_commands.rs         # AI 模型连接测试 / 列表 / generate_text / generate_text_stream
│   │   ├── agent.rs               # 天玑代理主循环 agent_run / agent_decide（流式回合、审批、截图回传）
│   │   ├── agent_policy.rs        # 四档权限：tool_gate / action_kind / offered_tools / policy_text（纯函数）
│   │   ├── agent_stream.rs        # 代理回合 SSE 切行、流式 <think> 过滤（纯函数）
│   │   ├── agent_fs.rs            # 路径范围与受保护目录、文件工具、审批 diff
│   │   ├── agent_proc.rs          # cmd / PowerShell 命令、后台进程表
│   │   ├── agent_sys.rs           # 打开 / 剪贴板 / 进程 / 端口、hosts / 隧道 / 运行时
│   │   ├── agent_computer.rs      # 截屏、鼠标、键盘（完全权限 + 看图模型）
│   │   ├── dsh_commands.rs        # DeepSeek Harness 生命周期（start/stop/install/update + auth patch）
│   │   ├── cloudflared_commands.rs# Cloudflare Tunnel（快速 / 命名 + 日志 + config.yml）
│   │   ├── hosts_commands.rs      # 系统 Hosts（读 / 写 / 备份 / 还原 / 原子替换）
│   │   ├── runtime_commands.rs    # Node.js / JDK / Maven / Python 版本切换（修改注册表 PATH）
│   │   ├── plugin_commands.rs     # 常用站点（建带浮动工具栏的弹窗 + 注入脚本 + 脚本抓取）
│   │   ├── app_launcher_commands.rs # 共用应用能力：扫描、.lnk 解析、启动、进程检测与图标提取
│   │   ├── port_commands.rs      # netstat/taskkill 共享原语 + 端口查杀命令（DSH 也 use 这里）
│   │   ├── update_commands.rs    # 应用内升级：GitHub release 详情 + 流式下载 + 看门狗装新版
│   │   ├── tool_commands.rs       # 工具类：auto-start / 剪贴板 / 数据导入导出 / 文件对话框
│   │   ├── cancellation.rs        # AI 流式请求取消（CancelGuard）
│   │   ├── cancellation_commands.rs# cancel_request Tauri 命令
│   │   ├── report_commands.rs     # Git 报告命令层（采集缓存 + AI 分块 + 提示词构造）
│   │   ├── change_report.rs       # Git 报告纯函数层（模块/风险/缺测/API 判定，可单测）
│   │   ├── report_history.rs      # AI 结论历史（report_ai_history，50 条 FIFO）
│   │   │
│   │   ├── cursor/                # Cursor 多身份模块
│   │   │   ├── mod.rs             # 所有 cursor_* Tauri 命令 + 核心备份/切换逻辑
│   │   │
│   │   ├── codebuddy/             # WorkBuddy 上游协议适配（adapter.rs / credential.rs）
│   │   ├── wb_commands.rs         # WorkBuddy 账号池
│   │   ├── wb_checkin.rs          # WorkBuddy 签到 + 调度 loop
│   │   ├── wb_capture.rs          # WorkBuddy 扫码登录窗 + 凭证回传
│   │   │
│   │   ├── tray/                  # 系统托盘
│   │   │   ├── mod.rs             # 托盘图标菜单注册 + 天玑窗口 + 气泡
│   │   │   └── bubble.rs          # 气泡 ready 事件
│   │   │
│   │   ├── config.rs              # Rust 侧常量 + ErrorCode 枚举 + WorkbenchError
│   │   └── bin/
│   │       └── cursor_switch_test.rs  # Cursor 切换集成测试
│   │
│   └── rules/                     # 代码检查规则
│       ├── default.golangci.yml
│       ├── default.luacheckrc
│       ├── default_checkstyle.xml
│
├── docs/                           # 项目文档
│   ├── brand/                     # Logo 母版
│   ├── cloudflared.md             # 公网隧道专题文档
│   ├── git-multi-repo-scan-plan.md
│   ├── modal-unify-plan.md
│   ├── workbench-upgrade-plan.md
│   └── CODE_WIKI.md               # 本文件
│
├── public/                         # 静态资源（含 ai-providers/ 模型配置提供商品牌 SVG/PNG）
├── scripts/                        # 工具脚本（check-css-tokens.mjs → npm run check:css；
│   │                               #   skywalking-log-query.user.js = 脚本页 SkyWalking 预设模板唯一来源，?raw 注入）
├── docs/screenshot.png
├── README.md
├── LICENSE
└── package.json
```

---

## 4. 整体架构

### 4.1 分层模型

```
┌─────────────────────────────────────────────────────┐
│              用户操作层（Windows Desktop）            │
├─────────────────────────────────────────────────────┤
│                    ┌──────────┐                      │
│                    │   标题栏  │                      │
│                    │ (自定义)  │                      │
│          ┌─────────┴─────────┴──────────┐           │
│          │                               │           │
│    ┌─────┴──────┐              ┌─────────┴─────┐     │
│    │  侧边栏导航  │              │   主内容区      │     │
│    │ (折叠/分组)  │              │  (Tab 渲染)     │     │
│    └────────────┘              └───────────────┘     │
├─────────────────────────────────────────────────────┤
│                  React + Vite 前端                   │
│  ┌──────────┐  ┌──────────┐  ┌──────────────────┐  │
│  │ Zustand   │→│  Store    │→│   storage.ts      │  │
│  │ 全局状态  │  │ (CRUD)    │  │ (db_load / save) │  │
│  └──────────┘  └──────────┘  └────────┬─────────┘  │
│                                        │              │
│                   Tauri `invoke` IPC ←─┘              │
├─────────────────────────────────────────────────────┤
│                 Tauri v2 Runtime                     │
│  ┌──────────┐  ┌──────────┐  ┌──────────────────┐  │
│  │ 托盘图标  │  │ 全局快捷键│  │ 多窗口管理        │  │
│  └──────────┘  └──────────┘  └────────┬─────────┘  │
├─────────────────────────────────────────────────────┤
│                   Rust 后端                           │
│  ┌─────────────────────────────────────────────────┐ │
│  │  commands/*.rs  ──  Git │ AI │ DSH │ Cloudflared│ │
│  │                  Hosts │ Runtime │ Cursor │ Tray │ │
│  └───────────────────┬─────────────────────────────┘ │
│                      │                                │
│  ┌───────────────────┴─────────────────────────────┐ │
│  │ SQLite (rusqlite)   │  外部进程 (git / node /    │ │
│  │ %APPDATA%/.../     │          cloudflared /      │ │
│  │   ai-workbench.db  │          cursor.exe)        │ │
│  └───────────────────┴─────────────────────────────┘ │
├─────────────────────────────────────────────────────┤
│                 Windows 系统层                         │
│  Registry PATH │ System32/drivers/etc/hosts │ 进程管理 │
└─────────────────────────────────────────────────────┘
```

### 4.2 数据流（以 Cursor 切换为例）

```
用户点击「切换账号」
    │
    ▼
React: CursorManager.onSwitchAccount(id)
    │
    ▼
Store: switchCursorAccount(id) → invokeSwitchCursorAccount(...)
    │                                    │
    ▼                                    ▼
  optimisticUpdate              tauri.invoke('switch_cursor_account', {...})
    │                                    │
    │                          ┌─────────┴─────────┐
    │                          │  Rust  spawn_blocking│
    │                          │  1. 备份当前 Cookie  │
    │                          │  2. 恢复目标 Cookie   │
    │                          │  3. 重启 Cursor       │
    │                          └─────────┬─────────┘
    │                                    │
    ▼                                    ▼
 UI 立即更新                       持久化成功，乐观确认
```

---

## 5. 启动流程

```
App 启动
  │
  ├─1. Rust setup() hook (lib.rs)
  │     ├─ 创建 data_dir: %APPDATA%\com.ai-workbench.app\
  │     ├─ 打开 SQLite: ai-workbench.db
  │     ├─ DDL CREATE TABLE IF NOT EXISTS ...
  │     ├─ ALTER TABLE 字段迁移（增量）
  │     ├─ 后台 tokio::spawn: cursor shared-workspace migration
  │     ├─ global_shortcut 插件注册
  │     ├─ tray::init_tray()（托盘 + 天玑窗口）
  │     └─ tray::ensure_ai_hub_bubble()
  │
  ├─2. Vite dev server / 静态资源 → Tauri 窗口加载 index.html
  │
  ├─3. React main.tsx 渲染
  │     ├─ ErrorBoundary 包裹
  │     ├─ hash 路由检测：
  │     │   #/ai-hub-bubble → AiHubBubble
  │     │   #/ai-hub       → AiHubApp
  │     │   默认               → App（主窗口）
  │     └─ bootApp() ← boot.ts
  │
  ├─4. bootApp() （StrictMode-safe，全局 memoize）
  │     ├─ initializeDatabase()  ← 目前是 no-op（Rust 端已完成）
  │     └─ useGlobalStore.getState().initialize()
  │           └─ Promise.all([loadAccounts, loadRepoConfigs, ...]) 共 10 项并行加载
  │
  ├─5. App.tsx useEffect 完成
  │     ├─ setIsReady(true)（显示主界面）
  │     ├─ registerAiHubShortcut(settings.aiHubShortcut)
  │     ├─ applyDocumentTheme(settings.theme)
  │     ├─ i18n.changeLanguage(settings.language)
  │     └─ sync 天玑气泡可见状态到 Rust
  │
  └─ 渲染侧边栏 + 主内容区
```

---

## 6. 前端核心模块

### 6.1 `core/types.ts` — 实体定义

所有核心实体接口集中在这一个文件中：

| 接口 | 用途 | 关键字段 |
|------|------|----------|
| `AppSettings` | 用户偏好 | theme, language, aiHubShortcut, aiHubChips, sidebarCollapsed, aiHubProfiles / aiHubProfileId（天玑 Profile）, aiHubSuggest（下一步提示词预测开关） |
| `GitAccount` | Git 身份 | name, email, color, note |
| `GitRepoConfig` | 仓库身份绑定 | path, userName, email, accountId |
| `GitWorkspace` | Workspace 分组 | path, name |
| `GitRepoSummary` | 仓库概览 | branch, dirtyCount, ahead, behind, hasUpstream |
| `GitStatusEntry` | 单文件状态 | path, indexStatus, workTreeStatus, group |
| `CursorAccount` | Cursor 账号 | email, backupPath, profileDir, profileInitialized, gitUserName |
| `AIModelConfig` | AI 模型配置 | provider, apiKey, baseUrl, model, temperature, maxTokens, isDefault |
| `CloudflaredNamedProfile` | 命名隧道 | hostname, localUrl, authMode, token/configPath |
| `Snippet` | 代码片段 | name, content, params, tags, useCount |
| `HostProfile` | Hosts 配置 | name, content |
| `WebPlugin` | 常用站点 | name, url, group, order, hotkey, isPreset |

**Provider 类型枚举**（`AIModelConfig.provider`）:
```typescript
'openai' | 'anthropic' | 'deepseek' | 'ollama' | 'longcat' | 'agnes'
| 'openrouter' | 'google' | 'groq' | 'mistral' | 'xai' | 'moonshot'
| 'mimo' | 'zhipu' | 'qwen' | 'siliconflow' | 'together' | 'custom'
```

### 6.2 `core/store.ts` — 全局状态中心

**文件长度**: ~1400 行，整个前端状态的单一真实来源。

**架构**:
```
zustand.create()
  ├─ persist 中间件 → localStorage 存 settings（key: "workbench-settings"）
  └─ 全部业务数据 → 通过 storage.ts → SQLite（Rust）
```

**State 结构**:
```typescript
GlobalState = {
  settings: AppSettings,
  git: { accounts: GitAccount[], repoConfigs: GitRepoConfig[] },
  recentProjects: RecentProject[],
  gitWorkspaces: GitWorkspace[],
  webPlugins: WebPlugin[],
  hostProfiles: HostProfile[],
  cursorAccounts: CursorAccount[],
  aiModels: AIModelConfig[],
  cloudflaredProfiles: CloudflaredNamedProfile[],
  snippets: Snippet[],
}
```

**关键方法分组**:

| 分组 | 方法 | 特点 |
|------|------|------|
| Settings | `setSettings` | merge 模式 |
| Git 身份 | `loadAccounts`, `addAccount`, `updateAccount`, `deleteAccount` | optimisticUpdate |
| Git 仓库 | `loadRepoConfigs`, `addRepoConfig`, `upsertRepoConfigs`, `updateRepoConfig`, `deleteRepoConfig` | pathKey 去重 |
| Cursor | `loadCursorAccounts`, `addCursorAccount`, `switchCursorAccount`, `deleteCursorAccount` | 调 Rust cursor 命令 |
| AI 模型 | `loadAIModels`, `addAIModel`, `updateAIModel`, `deleteAIModel`, `setDefaultAIModel` | 首项自动 default |
| Cloudflared | `loadCloudflaredProfiles`, `addCloudflaredProfile`, ... | — |
| Snippets | `loadSnippets`, `addSnippet`, `deleteSnippet`, `bumpSnippetUse` | 空表时放一条示例「报错诊断」（只放一次，localStorage `snippets-example-seeded`）；加载时删掉旧版其余 4 条未改过的 `seed-*` 片段 |
| 持久化 | `initialize()` | Promise.all 并行加载 10 类数据 |
| DSH 状态 | `loadDshStatus`, `refreshDshStatus` | 缓存 nodejs_installed / dshVersion / hasUpdate |
| Cursor invoke | `invoke*` 系列 | 纯透传到 `store/invocations.ts` |

**辅助函数**:
- `withTable(table, fn)` — 锁表日志
- `optimisticUpdate(old, next, set, persist)` — 乐观更新模式
- `tauriInvoke<T>(cmd, args)` — 封装 tauri invoke + 错误处理
- `buildExampleSnippet(now)` — 唯一的示例模板「报错诊断」（id `seed-debug`，演示 `{{error}}` 参数）
- `isUntouchedLegacySeed(s)` — 判断片段是否为旧版注入的其余默认模板且名称/内容未改过（`loadSnippets` 据此清理）

### 6.3 `core/storage.ts` — SQLite 适配层

```
storage.<domain>.load()  →  invoke('db_load', { table })  →  返回 Typed[]
storage.<domain>.save()  →  invoke('db_save', { table, rows })  →  void
```

**Table 类型**:
```typescript
type DbTable = 'git_accounts' | 'git_repo_configs' | 'git_host_configs'
  | 'host_profiles' | 'web_plugins' | 'user_scripts' | 'script_templates' | 'plugin_states'
  | 'recent_projects' | 'git_workspaces' | 'cursor_accounts' | 'ai_models'
  | 'cloudflared_profiles' | 'snippets' | 'ai_hub_sessions'
  | 'json_tool_history'
```


**命名约定**: TypeScript 用 camelCase (`createdAt`)，SQLite 用 snake_case (`created_at`)。该层完成双向映射。

### 6.4 `core/boot.ts` — 启动引导

```typescript
bootApp(): Promise<void>
```

**设计要点**:
- **StrictMode-safe**: React 双次 mount 不会重复初始化
- **多窗口安全**: 主窗口和天玑窗口共享同一个 bootPromise
- **实际工作**: `initializeDatabase()` 目前是空函数（Rust setup 已完成建表），真正工作在 `store.initialize()`

### 6.5 `core/constants.ts` — 魔法值集中地

| 常量 | 值 | 用途 |
|------|-----|------|
| `DSH_DEFAULT_PORT` | 3080 | DeepSeek 默认端口 |
| `AIHUB_CONTEXT_LIMIT` | 2000 | 天玑上下文截断上限 |
| `AIHUB_DIRTY_REPO_LIMIT` | 5 | 扫描脏仓库数 |
| `AIHUB_CLIPBOARD_LIMIT` | 800 | 剪贴板截断 |
| `AI_DEFAULT_MAX_TOKENS` | 4096 | AI 默认 token |
| `RECENT_PROJECTS_LIMIT` | 200 | 最近项目上限 |

### 6.6 `core/pathUtils.ts` — 路径工具

| 函数 | 用途 |
|------|------|
| `normalizePath(path)` | 统一分隔符为 `/`，去尾部斜杠 |
| `pathKey(path)` | 用于比较的 key（normalize + lowercase） |
| `isPathUnder(child, parent)` | 严格的路径包含判断 |
| `findWorkspaceForRepo(repoPath, workspaces)` | 找最长匹配的 workspace |
| `projectNameFromPath(path)` | 从路径取最后一段 |

### 6.7 `lib/` — 业务工具库

| 模块 | 导出 | 功能 |
|------|------|------|
| `theme.ts` | `applyDocumentTheme(theme)` | 根据 AppTheme 设置 `data-theme`（支持 glass/ice/silver/light/dark/system） |
| `aiHubShortcut.ts` | `registerAiHubShortcut(shortcut)` | 调用 `registerShortcut` + navigate |
| `aiProviders.ts` | `AI_PROVIDERS: ProviderMeta[]` | provider 显示名 + 默认 baseUrl |
| `aiProviderLogos.ts` | `aiProviderLogoSrc(id)` | 模型广场品牌图（Vite 打包 `src/assets/ai-providers/`） |
| `providerLogos.ts` | 额度侧栏/卡片 glyph | `src/assets/providers/` + 本机安装图标优先 |
| `snippets.ts` | `renderSnippet(template, params)` | `{{param}}` 替换引擎 |
| `version.ts` | `compareVersions(a, b)` | 语义版本比较（含 prerelease） |
| `browser.ts` | — | 打开 webview 窗口 |

### 6.8 `hooks/useTauriEvent.ts`

```typescript
useTauriEvent<T>(eventName, handler, deps)
```

封装 `listen<T>()` + 自动卸载。

### 6.9 `hooks/useInvokeError.ts`

invoke 错误的统一处理（提取 `ErrorCode` + 显示用户友好消息）。

### 6.10 样式与窗口 resize 性能约定

主窗口是无边框（`decorations: false`）+ 自定义标题栏，最大化 / 拖动改尺寸时整篇文档要重新算样式并重新栅格化，所以有这几条硬约定：

- **不要用 `transition: all`**，也不要把布局属性（`width/height/padding/margin/font-size/gap/inset…`）写进 transition —— 那样每次改窗口尺寸都会把 reflow 当动画播（"UI 在慢慢追"的由来）。统一用两个 token：`--transition-colors-fast`（0.12s）/ `--transition-colors`（0.18s），值只含 `background-color, color, border-color, box-shadow, opacity, transform`。
- 确实需要过渡布局属性的只有三处：`.sidebar`（折叠宽度）、`.dsh-progress-fill` 与 `.tm-cov-bar-fill`（进度条宽度）。`App.tsx` 在 resize 期间给 `body` 加 `.resizing`，`src/styles/base.css` 里对应规则把它们临时关掉。
- **新增带 `backdrop-filter` 的界面，必须同时加进 `src/styles/base.css` 的 `body.resizing :is(...)` 清单**，否则拖窗口时它会按新面积重采样背景。`.card` 是例外：只有 `glass` 主题保留卡片磨砂，所以它的 kill 规则按主题限定为 `html[data-theme="glass"] body.resizing .card`（一屏可能上百个卡片，白匹配很贵）。
- 不要用 `will-change` 常驻提升合成层；`-webkit-app-region` 是 Electron 属性，Tauri 只认 `data-tauri-drag-region`。
- `resize` 监听要用 `requestAnimationFrame` 合并（每帧最多一次宽度判定），但 `classList.add("resizing")` 必须留在事件回调里同步执行，否则模糊面在这一帧仍参与栅格化。
- 复测脚本在仓库外（`.qoder-cn/tmp/…/ab-old.html` / `ab-new.html` / `resize-cost-harness.html`，引 dist 里的当前 CSS）。**不要在页面里运行时改 `CSSRule`**：那会让整篇样式失效，读数不可信。

### 6.11 页面内容宽度与自适应（2026-09-30 统一）

- **宽度单一来源**：`src/styles/tokens.css` `:root { --page-max-width: 1440px }`。引用方：`.page-scrollable`（`@media (min-width:1400px)`）、`.snippets-page` / `.runtime-page` / `.models-container` / `.git-manager-column`、工具页 `.devtools-tool`。**新增页面不要再写 `max-width` 常量**。注意 `.git-manager-column` 的声明实际被 `GitManager.tsx` 硬编码的 `.git-manager-column.is-wide{max-width:none}` 覆盖，Git 页一直是全宽。`.settings-page` 720px 是有意窄表单列；`.userscript-list`（≥1100 强制两列）尚未并入。
- **卡片网格一律 `repeat(auto-fill, minmax(min(100%, Npx), 1fr))`**：提示词 `.snippets-list` 320、模型广场与环境变量（`.models-*` / `.runtime-list`）340。
- **工具箱页（`DevTools.tsx` + `src/styles/devtools.css`）**：`.dt-layout` 为上下两层——`.dt-toolbar`（工具 chip 一行 + 当前工具说明 + 搜索框，窄窗口 chip 行横向滚动并 `scrollIntoView` 当前项）+ `.dt-main`（`.dt-content`）。**原先的左侧 184px 工具栏和"当前工具"独立横条都已删除**，信息改由 chip 高亮 / chip 的 title / chip 上的数字徽标承担。
- **纵向填满**：`.dt-content` 是 flex 列，`.devtools-tool{flex:1 0 auto}`（长高但不低于自然高，内容多时页面照常滚动），各工具主区 `flex:1 1 auto; min-height:<原 px>`；原 `max-height: 280/340/360/420px`、`60vh` 等死上限改成地板值。有意保持自然高的只有时间戳（只有单行 input）。工具内 textarea 统一 `resize: none`。

---

## 7. 前端组件层

### 7.1 App.tsx — 主容器

**核心职责**:
- 侧边栏导航渲染（分组折叠 + 折叠模式自动合并）
- Tab 切换（Git / DeepSeek / 模型广场 / 片段 / Cursor / 账号额度 / 版本 / Hosts / Cloudflared / 插件 / 设置）
- 窗口标题栏（最小化 / 最大化 / 关闭隐藏到托盘）
- 响应式自动折叠（< 720px 自动折叠，> 900px 自动展开）
- 两个懒加载面板（Git / DSH 首次进入后常驻 DOM）

**关键状态**:
```typescript
activeRoute: MainRoute        // 当前路由，含设置子路由
gitMounted: boolean           // Git 面板是否挂载
dshMounted: boolean           // DSH iframe 是否挂载
collapsed: boolean            // 侧边栏折叠
openGroups: Set<string>       // 分组展开状态
```

**特殊设计**:
- **关闭不退出**: `handleClose()` → `window.hide()` + emit tray-minimized
- 主窗口通过 `navigate-tab` 和 `hashchange` 同步导航。天玑标题栏的齿轮调用 `open_main_tab` 并传入 `settings/tianji`，主窗口切到「设置 → 天玑设置」后，天玑收起对话窗。旧 `#tianji-assistant` 地址会被替换为 `#settings/tianji`。
- `Settings` 首次打开天玑分类时挂载 `TianjiAssistantPage`。设置内部切换分类或页签时，通过 `hidden` 保留表单草稿。离开整个设置页后组件卸载。`TianjiApiSettingsCard` 只在天玑 API 页签可见时轮询状态。

### 7.2 核心业务组件

| 组件 | 功能 | 关键交互 |
|------|------|----------|
| `DeepSeekHarness` | iframe 托管 DSH | 启动/停止/端口/认证补丁状态 |
| `AIAssistant` | 模型广场 | CRUD + 连接测试 + 同步 DSH + 批量操作 + 分组；`--page-max-width` + 340 网格；品牌图 `src/assets/ai-providers/` + 最长输出自动预填 |
| `SnippetsManager` | 提示词库（AI 工作台独立页） | `#snippets` 直接打开，旧 `#ai-prompt` 兼容；`promptLibrary/` 下列表 / 全文详情 / 大编辑器 / 参数 / 导入预览单组件；中文变量共用 `snippets.ts`，缺参不执行；JSON 导入单次落库；统一标签分类，收藏 / 标签 / 最近使用筛选，批量追加标签；类型统一为 prompt |

提示词库使用单外壳双栏，页内标题与检索栏由 `SnippetsManager` 提供；`PromptMatch` 高亮搜索匹配，`PromptDetail` 默认使用 `MarkdownView` 阅读正文并保留纯文本切换与展开阅读操作。修改时间/使用次数在固定详情头部，底部固定复制/插入动作；浮动反馈不参与布局。Markdown 只用于展示，复制/插入仍基于纯文本模板。

提示词分类仅使用标签。`promptLibrary.ts` 的 `mergePromptTags` 将旧的非通用 `scenario` 合并为标签，保存后将兼容列置 `general`，旧数据/草稿/JSON 导入共用去重转换。迁移不更改 `updated_at`，移除标签后不会在下次加载时重新出现；场景不参与模型调用或工具行为。编辑与批量操作都只修改标签。
| `AccountQuotaPanel` | 账号额度看板 | 多服务商授权额度；工具条固定、卡片区 `.aq-board` 独立滚动；品牌图 `providerLogos.ts`；网络失败文案走 `friendly_http_error` |
| `QuotaProviderRail` | 额度页右侧栏 | 单一「服务商与账号」列表：服务商行（未安装 / 折叠时账号数胶囊、悬停换眼睛 / `+` 添加）下挂已连接账号，有账号的服务商点行可折叠（localStorage `aq-rail-folded`）；顺序 = `QUOTA_PROVIDERS` 数组序、有账号提前，收起态同序；安装检测 = 注册表显示名 + 商店包名（`scan_store_packages`） |
| `AiHubApp` | 天玑主窗口（`#/ai-hub`） | 空态任务与输入成组、对话输入固定底部；工作区/会话左栏（宽窗常驻、窄窗抽屉；新对话全宽、设置/收起在左栏标题，工作区添加/管理在分区标题旁，标题展开、+ 新建；工作区选择统一左栏，主区 ContextSettings 仅配置摘要）+ 多轮流式 + Code/Work + 附件；会话范围存 `ai_hub_session_scope`，打开恢复范围；Windows canonical 路径与普通路径统一身份，工作区按路径去重；AI 助手折叠后保留左侧窄操作栏（展开/新建/设置），工具箱独立 Tab 使用完整宽度且不显示助手侧栏，切换保留草稿/侧栏/工具输入，助手快捷键不作用于工具箱；标题栏不显示会话操作；会话上限 `MAX_AI_HUB_SESSIONS = 50`（活动任务保护）、拖拽附件、Esc 分层 |
| `AiHubBubble` | 桌面气泡（`#/ai-hub-bubble`） | 快捷唤起，全局置顶 |
| `CursorManager` | Cursor 多账号 | 初始化 profile + 切换 + 诊断导出 |
| `WorkBuddyManager` | WorkBuddy（侧栏已下线） | 账号池 + 签到；额度页复用扫码/签到；恢复见 AGENTS.md |
| `GitManager` | Git 管理 | 仓库总览 / 扫描 / 身份 |
| `GitCommitPanel` | Git 提交 | 多仓 diff + AI 生成 commit message |
| `CloudflaredManager` | 公网隧道 | 临时隧道 / 命名隧道 / 日志流 / config.yml 编辑 |
| `HostsManager` | Hosts 管理 | 读写 + 原子替换 + 备份恢复 |
| `VersionSwitcher` | 运行时切换 | Node.js / JDK / Maven / Python PATH 写入注册表 |
| `PluginBrowser` | 常用站点 | 书签 + 用户脚本两个页签；弹窗浏览器打开 http(s)（脚本按 `@match` 注入）；脚本页含内置/自定义模板（增改删 + 存为模板 + JSON 分享导入导出），头部操作按容器宽度渐进收纳（`···` 兜底，预设模板常驻） |
| `Settings` | 设置 | 主题 / 语言 / 自启 / 快捷键 / 数据导出导入 |

2026-12-10 天玑重试：有可用备用时主线路最多重试 1 次，无备用最多 3 次；永久 HTTP 错误直接报出。`agent-step.retry` 保存错误类别/模型/状态/等待与切换信息，前端 `RetryStepSummary` 双语展示，旧 steps 保留原 summary；`source.modelName` 随备用切换更新。

### 7.3 弹窗组件

| 组件 | 用途 |
|------|------|
| `ConfirmModal` | Context Provider + useConfirm hook |
| `AccountManagerModal` | Git 账号弹窗（增删改） |
| `BatchIdentityModal` | 批量设置仓库身份 |
| `BatchBranchModal` | 批量建分支（选基点 / 只在 origin 上建）与批量切换分支 |
| `RepoBindingModal` | 仓库绑定 Git 账号 |
| `ScanReposModal` | 扫描目录找 Git 仓库 |
| `RuntimeInstallModal` | 安装新版本 Node/JDK/Maven/Python |
| `AccountManagerModal` | Cursor 账号编辑弹窗 |

---

## 8. Rust 后端核心模块

### 8.1 `lib.rs` — 应用入口

**职责**: Tauri Builder 组装 + setup hook + invoke_handler 注册。

**State 管理**:
```rust
DbState { conn: Mutex<Connection> }        // SQLite 连接
DshState { instances: Mutex<Vec<DshInstance>> }  // DSH 实例追踪
CloudflaredState { sessions: Mutex<HashMap<String, TunnelSession>> }  // 隧道会话
TrayTunnelUrls { ... }                     // 托盘隧道 URL
```

**setup 流程**:
1. `app.path().app_data_dir()` → `create_dir_all`
2. `Connection::open(&db_path)` → 内联 `CREATE TABLE`（10 张表）
3. 逐行 `ALTER TABLE` 迁移（增量 schema）
4. `Mutex::new(conn)` → state 注入
5. 后台 `cursor::ensure_shared_workspace_migration()`
6. 注册 `global_shortcut` 插件
7. `tray::init_tray()` → 托盘图标菜单
8. `tray::ensure_ai_hub_window()`
9. `tray::set_ai_hub_bubble_visible_inner()`

**invoke_handler**: **164 条命令**（`lib.rs` 的 `generate_handler!` 实际计数：统计列表内 `模块::命令,` 行，2026-10-10 核对为 164 条，当日新增额度域 14 条：`wb_quota_status`、`cursor_quota_fetch`、`grok_bot_quota_fetch`、Codex 5 条、`quota_accounts.rs` 5 条与 `deepseek_balance_fetch`；此前文档写的 150 是把 `.invoke_handler(tauri::generate_handler![` 与 `.run(tauri::generate_context!())` 两行也算进去了），完整清单见第 10 节。

### 8.2 `config.rs` — 常量与错误码

**核心常量**:
```rust
DSH_DEFAULT_PORT: u16 = 3080
TRAY_POLL_INTERVAL_SECS: u64 = 5
MODEL_TEST_TIMEOUT_SECS: u64 = 15
GENERATE_TEXT_TIMEOUT_SECS: u64 = 300   // 单次生成与 Anthropic 代理回合（非流式）的总时长上限
GENERATE_STREAM_IDLE_SECS: u64 = 120    // 流式问答与 OpenAI 兼容代理回合：两次读取之间的最长静默，不是总时长
GENERATE_CONNECT_TIMEOUT_SECS: u64 = 15
FILE_COPY_MAX_RETRIES: u32 = 8
CURSOR_SOFT_QUIT_TIMEOUT_MS: u64 = 8_000
```

**ErrorCode 枚举**（14 种）:
```rust
InvalidAccountId, CursorNotFound, CursorDbTooLarge, BackupIncomplete, AuthMissing,
AiModelNotConfigured, AiEmptyPrompt, AiEmptyResponse, AiRequestCancelled,
DshNotInstalled, DshStartFailed, DshInstallFailed, InvalidInput, InternalError
```

**WorkbenchError**: 结构化错误，`code: &'static str` + `detail: String`。

### 8.3 `db_commands.rs` — 通用 SQLite 层

**接口**:
```rust
db_load(state: DbState, table: DbTable) -> Result<Vec<SqlRow>, String>
db_save(state: DbState, table: DbTable, rows: Vec<serde_json::Value>) -> Result<(), String>
```

**设计**:
- **整表全量写**: `DELETE FROM table` → 逐行 INSERT（由前端决定写入顺序）
- **事务安全**: 使用 `unchecked_transaction`，中途失败自动 rollback
- **SQL 模板**: `load_sql(table)` 返回静态 `SELECT ... ORDER BY`
- **类型转换**: `row_to_map` 处理 Integer/Real/Text/Blob/Null → serde_json::Value

### 8.4 `git_commands.rs` — Git 操作

**全部基于 `Command::new("git")` + `creation_flags(CREATE_NO_WINDOW)`**。

**关键实现**:

| 函数 | 说明 |
|------|------|
| `git_repo_summary` | `rev-parse HEAD` + `status --porcelain` + `rev-list @{upstream}` 聚合 |
| `git_status` | porcelain 解析，拆 staged / unstaged / untracked 三组 |
| `git_diff` | staged → `diff --cached`; untracked → `diff --no-index /dev/null`; `ignoreWhitespace` 加 `-w`（补丁打不回去，前端只读）；`context_lines` 加 `-U`（上限 100000 = 完整文件视图，按块操作照常可用）；截断 200KB 时尾部加 `[diff 过长，已截断]`，前端 `diffTruncated()` 据此关掉按块 / 整块暂存并挂顶部提示，标记字符串由单测 `truncation_marker_matches_the_frontend_guard` 与 `lib/diffRows.ts` 钉住 |
| `git_commit` | 先 `has_staged_changes` 检查，友好化错误文案；有冲突 / 变基中拒绝，合并中冲突全解决后允许（完成合并） |
| `git_push/pull` | 检测 upstream，自动 `-u origin HEAD` 首次推送；网络命令统一 `LC_ALL=C`；合并拉取 `--no-rebase --no-edit`（无 autostash），冲突时保留合并状态返回 `[GIT_CONFLICT]`；推送被拒 `[GIT_PUSH_REJECTED]`、无法快进 `[GIT_DIVERGED]`；合并 / 变基进行中或有冲突时拒绝 `[GIT_OPERATION_IN_PROGRESS]` |
| `git_scan_repos` | 递归扫描 + 跳过 node_modules/target/.hidden + max_depth 限制 |
| `git_pending_commits` | 只读：这次推送会带走哪些提交。对比范围三档由纯函数 `pending_commit_scope` 判定——有上游 `@{upstream}..HEAD` → 无上游但有同名远端跟踪引用（`origin` 优先）`<ref>..HEAD` → 否则 `HEAD --not --remotes`；`--no-merges` 与 `rev-list --count` 同口径，列表上限 50 条并回 `total` / `truncated`；`-c core.quotePath=false` 让中文路径可读；unborn HEAD 返回空表（`scope: "noCommits"`）而不是报错。前端 `PushPreviewModal` 用它，措辞单一来源是 `core/gitPushScope.ts` 的 `pushTargetNote()` |
| `set_git_config` | 全局/仓库级 user.name / user.email |

**Porcelain 解析** `parse_porcelain_line` / `parse_status_v2_z`:
- 处理引号路径 + octal escape（Git 对 unicode 文件名的处理）
- 区分 staged-only / unstaged-only / both（如 `MM` 生成两条）
- 未合并（`UU/AA/DD/AU/UA/DU/UD`）单独归 `conflicted` 组、只出一行；v2 的 `u` 记录是 11 个字段、无额外路径 token

### 8.4.1 `git_merge.rs` — 冲突与进行中的操作

纯函数：`resolve_git_dir` / `repo_operation`（读 `MERGE_HEAD`、`rebase-merge|apply`、`CHERRY_PICK_HEAD`、`REVERT_HEAD`）、`parse_unmerged_paths`（`ls-files -u -z`，不依赖 git 语言）、`blocked_reason`、`strip_merge_msg`、`has_conflict_markers`、`parse_merge_segments`（`git merge-file -p --diff3` 输出 → same / conflict 段）。`conflict_state` / `ensure_repo_clear` 供 git 命令与天玑冲突闸门共用。命令：`git_merge_state`、`git_conflict_file`、`git_resolve_conflict`（拒绝仍含 `<<<<<<<` / `>>>>>>>` 的内容，按工作区文件补回 CRLF）、`git_merge_abort`。任何写入都是用户在三栏合并里的明确选择，不自动选边。前端整文件三栏不用 `segments`：`src/lib/merge3.ts` 用 Myers 分别比较 base↔ours、base↔theirs，按 git 的规则把重叠或相邻的改动并成一块（equal / ours / theirs / same / conflict），`src/lib/mergeChunks.ts` 管每块左右两侧的采纳 / 忽略 / 追加 / 手改；任一侧超过 2 万行或改动超过 3000 处时回退为用 `segments` 生成带冲突标记的文本手改。

### 8.5 `ai_commands.rs` — AI 模型调用

**支持两种协议**: OpenAI Chat Completions + Anthropic Messages。

| 命令 | 特点 |
|------|------|
| `test_model_connection` | 发 `Hello` 测通，返回 HTTP 状态 |
| `list_provider_models` | `GET {base}/models` 解析 data 数组 |
| `generate_text` | 单次请求，60s 超时 |
| `generate_text_stream` | SSE 流式，emit chunk/done/error 事件；支持 CancelGuard |

**流式事件**:
```rust
app.emit("generate-text-chunk", { id, text })
app.emit("generate-text-done",   { id })
app.emit("generate-text-error",  { id, error })
```

**认证**:
- OpenAI-compatible: `Authorization: Bearer {api_key}`
- Anthropic: `x-api-key` + `anthropic-version`
- Mimo: `api-key` header

### 8.6 `dsh_commands.rs` — DeepSeek Harness

这是**最复杂**的模块之一。

**关键数据结构**:
```rust
DshInstance { pid, port, auth_url?, waiting_for_login, auth_patch_warning? }
DshState { instances: Mutex<Vec<DshInstance>> }
```

**启动流程** `start_dsh(port)`:
1. `prune_dead_instances` — 清理已死实例
2. 端口占用：旧版已在提供页面则接管；0.2 的 401 登录墙则停掉再拉起，以便读到新的启动令牌
3. 定位 DSH 安装（`npm root -g` / `node_modules` / 直接 node 启动入口）
4. `spawn_dsh_server` — `--no-open --trusted-host 127.0.0.1`，从本次子进程的 stdout / stderr 读取 `dsh web:` 登录链接，验证回环地址和启动端口，日志保留脱敏文本。
5. `wait_for_port` — 30s 超时轮询
   端口监听后先等登录链接最多 8 秒，再检查匿名 `GET /`。若需登录或服务尚未就绪，接收端随本次实例保留；后续 `list_dsh` 非阻塞接收晚到的链接。内嵌页遇到 401 时显示独立的登录等待状态，收到链接自动切换到子 webview。
6. 有令牌则 `dsh_set_embed` 用子 webview 打开（SameSite=Strict，iframe 带不走 cookie）。不再改写安装文件。登录的 `about:blank` 弹窗留在 WebView2 里。账号页的 `target=_blank` 外链交给系统已登记的默认浏览器（读 https UserChoice，不用 `url.dll`，否则 Windows 会打开 Edge）

**认证补丁**：启动不再写入。若磁盘上仍有本工具留下的补丁标记或备份，`start_dsh` 会先还原再拉起进程。

**停止** `stop_dsh(port)`:
- 先从追踪列表移除
- `netstat -ano | find port` 找 PID → `taskkill /T /F /PID`
- `wait_for_port_release` 确保端口释放

### 8.7 `cloudflared_commands.rs` — 公网隧道

**State**:
```rust
CloudflaredState { sessions: Mutex<HashMap<String, TunnelSession>> }
TunnelSession { id, pid, mode, local_url, public_url?, profile_id?, child }
```

**隧道模式**:
- **Quick** (`cloudflared tunnel --url local_url`) — 临时，自动分配 `.trycloudflare.com`
- **Named** (`cloudflared tunnel --config run`) — 命名，需要 `--url` 或 config.yml ingress

**关键安全设计**:
- **Token 不进命令行**: 写入临时 YAML config → `--config` 传路径（避免 Windows 任务管理器泄露）
- **日志 reader**: `stdout`/`stderr` 独立线程读取 → emit `cloudflared-log` 事件 + 解析 `.trycloudflare.com` URL
- **进程存活**: `try_wait()` 定期 reap

**config.yml 编辑**: `patch_ingress_text` 纯文本 patch，保留注释格式，Insert catch-all 之前。

### 8.8 `cursor/mod.rs` — Grok Build（原 Cursor）多身份

2026-12-09 起侧栏、账号管理页与配额看板的中英文显示名称统一为 Grok Build；`cursor-accounts` 路由、`cursor` 服务商 / 卡片 id、命令、数据路径与 `CURSOR_PATH` / `Cursor.exe` 保留，继续兼容已有账号数据。配额栏仅保留一个 Grok Build 条目，安装检测同时匹配新旧名称。

**核心机制**:
- 每个账号独立 `--user-data-dir`（profile 目录）
- 切换时: 备份当前 profile → 恢复目标 profile → 重启 Cursor
- workspace / history / extensions / agent data 共享（复制一次）

**备份策略**: SQLite vscdb + auth.json + cookies → 打包目录

**命令**: 约 **20 条** Cursor 相关命令（见第 10 节）。

### 8.9 `hosts_commands.rs` — 系统 Hosts

**文件路径**: `%WINDIR%\System32\drivers\etc\hosts`

**安全设计**:
- `is_admin()` 实际测写权限（不只是 admin 组成员）
- 每次写前自动备份 → `%APPDATA%\...\hosts-backups\hosts-{timestamp}.bak`
- **原子替换**: 写 `.tmp` → `ReplaceFileW` Windows API（失败不丢原文件）
- `ipconfig /flushdns` 刷新 DNS
- **编码处理**: UTF-8 / UTF-16LE / UTF-16BE / GBK 自动识别
- 备份目录路径白名单校验
- `relaunch_as_admin`：PowerShell `Start-Process -Verb RunAs` 提权一个隐藏 PowerShell，它先等 1.5s 再启动本 exe（等当前实例退出，否则 single-instance 插件会把提权实例交回给旧进程）；UAC 被拒返回 Err，成功后当前实例 `app.exit(0)`
- 前端 `HostsManager.tsx`（2026-12-10）：左配置库 + 右统一编辑区，系统文件 / 保存配置直接切换；名称或域名搜索、重命名、另存、未保存切换保护。保存配置与应用系统分离，未保存可「保存并应用」；`HostsEditor.tsx` 提供行号 / 光标 / `Ctrl+S` 保存 / `Ctrl+/` 注释，`HostsBackupsModal.tsx` 按需备份管理。确认和异步动作串行防重，加载失败可重试，系统读取失败时禁写；沿用 `host_profiles` 和现有后端命令。

### 8.10 `runtime_commands.rs` — 版本切换

**核心**: 修改注册表 `HKLM/SOFTWARE/Microsoft/Windows/CurrentVersion/Path` + `HKCU/...` → 重启当前进程继承。

**加载快照**: 读注册表得到 Machine+User PATH，拼接得到完整 PATH。

### 8.11 `tool_commands.rs` — 工具类

| 命令 | 功能 |
|------|------|
| `set_auto_start` / `get_auto_start` | 开机自启（注册表 Run key） |
| `copy_to_clipboard` / `read_clipboard` | 剪贴板（arboard crate） |
| `export_data` / `import_data` | JSON 导出全部表 / 导入覆盖 |
| `save_text_file` / `pick_text_file` | 文件对话框（rfd） |

### 8.12 `tray/mod.rs` — 系统托盘

**初始化** `tray::init_tray()`:

主窗口生命周期统一通过 `tray::bubble::main_window()` 取得原生 `Window`，托盘点击、菜单、二次启动与关闭拦截共用此查找。Harness 添加子 WebView 后，主窗已不满足 Tauri `WebviewWindow` 的单视图条件，`get_webview_window("main")` 会返回空，不能用它判断主窗是否存在。Windows 可见性兜底同样接收 `Window`。

- 注册 TrayIcon（silver logo）
- 菜单:
  - 打开主窗口
  - 天玑
  - 显示/隐藏桌宠（只 `emit("ai-hub-pet-toggle")`，状态与位置由主窗 settings 处理）
  - 当前隧道状态（动态）
  - 退出

**天玑窗口**: 独立 WebView，加载同一 React 应用的 `#/ai-hub` 路由。

**气泡**: 独立窗口 `#/ai-hub-bubble`，物理屏幕坐标定位（通过 Rust `SetWindowPos`）。

### 8.13 `cancellation.rs` — 请求取消

```rust
CancelGuard::new(request_id)  // RAII，drop 时自动清理
is_cancelled(request_id)      // 每 chunk 检查
cancel_request(request_id)    // 前端调用取消
```

## 9. 数据库设计

### 9.1 物理位置

```
%APPDATA%\com.ai-workbench.app\ai-workbench.db
```

使用 `rusqlite` bundled 模式，无需外部 sqlite3.dll。

### 9.2 表结构

#### git_accounts
| 列 | 类型 | 约束 |
|----|------|------|
| id | TEXT | PRIMARY KEY (uuid) |
| name | TEXT | NOT NULL |
| email | TEXT | NOT NULL |
| color | TEXT | NOT NULL |
| note | TEXT | NULL |
| created_at | TEXT | NOT NULL |
| updated_at | TEXT | NOT NULL |

#### git_repo_configs
| 列 | 类型 | 约束 |
|----|------|------|
| path | TEXT | PRIMARY KEY |
| name | TEXT | NOT NULL |
| user_name | TEXT | NOT NULL |
| email | TEXT | NOT NULL |
| account_id | TEXT | NULL (→ git_accounts.id) |
| created_at | TEXT | NOT NULL |
| updated_at | TEXT | NOT NULL |

#### cursor_accounts
| 列 | 类型 | 约束 |
|----|------|------|
| id | TEXT | PRIMARY KEY (uuid) |
| name | TEXT | NOT NULL |
| email | TEXT | NOT NULL |
| color | TEXT | NOT NULL |
| backup_path | TEXT | NOT NULL |
| profile_dir | TEXT | NULL |
| profile_initialized | INTEGER | DEFAULT 0 |
| git_user_name | TEXT | NULL |
| git_email | TEXT | NULL |
| password | TEXT | NULL |
| notes | TEXT | NULL |
| is_logged_in | INTEGER | DEFAULT 0 |
| created_at | TEXT | NOT NULL |
| updated_at | TEXT | NOT NULL |

#### ai_models
| 列 | 类型 | 约束 |
|----|------|------|
| id | TEXT | PRIMARY KEY (uuid) |
| name | TEXT | NOT NULL |
| provider | TEXT | NOT NULL |
| api_key | TEXT | NOT NULL (明文) |
| auth_type | TEXT | DEFAULT 'api' |
| base_url | TEXT | NOT NULL |
| model | TEXT | NOT NULL |
| temperature | REAL | DEFAULT 0.7 |
| max_tokens | INTEGER | DEFAULT 4096 |
| is_default | INTEGER | DEFAULT 0 |
| vision | INTEGER | DEFAULT 0（运行时真值：模型是否看图） |
| vision_mode | TEXT | DEFAULT 'auto'（auto 规则库推断 / text / vision 手动锁定） |
| created_at | TEXT | NOT NULL |
| updated_at | TEXT | NOT NULL |

#### cloudflared_profiles
| 列 | 类型 | 约束 |
|----|------|------|
| id | TEXT | PRIMARY KEY (uuid) |
| name | TEXT | NOT NULL |
| hostname | TEXT | NOT NULL |
| local_url | TEXT | NOT NULL |
| token | TEXT | NULL (auth_mode=token) |
| auth_mode | TEXT | DEFAULT 'token' |
| config_path | TEXT | NULL (auth_mode=config) |
| created_at | TEXT | NOT NULL |
| updated_at | TEXT | NOT NULL |

#### snippets
| 列 | 类型 | 约束 |
|----|------|------|
| id | TEXT | PRIMARY KEY (snip-xxx) |
| name | TEXT | NOT NULL |
| content | TEXT | NOT NULL |
| tags | TEXT | DEFAULT '' |
| params | TEXT | DEFAULT '' |
| use_count | INTEGER | DEFAULT 0 |
| favorite | INTEGER | DEFAULT 0；`migrate_snippet_library_columns` 幂等补列 |
| last_used_at | TEXT | 可空；复制/插入成功才更新，不修改 updated_at |
| created_at | TEXT | NOT NULL |
| updated_at | TEXT | NOT NULL |

提示词库查询、选中项、列表滚动位置暂存在当前窗口的 sessionStorage `prompt-library-ui-v1`；编辑草稿独立存本机 localStorage `prompt-library-drafts-v1`，只显式保存才更新 SQLite 正文，存储失败会显示警告并在窗口内存中保留。旧 `snippets-sort` / `snippets-order` 继续可读；参数填写值仅保留在页面内存。`favorite` / `last_used_at` 经 `storage.ts` 映射，提示词导出沿用 v3 并添加元数据，全量备份按表列导出兼容。

#### web_plugins
| 列 | 类型 | 约束 |
|----|------|------|
| id | TEXT | PRIMARY KEY |
| name | TEXT | NOT NULL |
| url | TEXT | NOT NULL |
| group | TEXT | DEFAULT '' |
| tags | TEXT | DEFAULT '' |
| order | INTEGER | DEFAULT 0 |
| hotkey | TEXT | DEFAULT '' |
| is_preset | INTEGER | DEFAULT 0 |
| last_opened_at | TEXT | NULL |
| open_count | INTEGER | DEFAULT 0 |
| added_at | TEXT | NOT NULL |

#### 其他表

| 表 | 主键 | 用途 |
|----|------|------|
| recent_projects | INTEGER AUTO | 最近项目（限 200） |
| git_workspaces | INTEGER AUTO | Workspace 分组 |
| host_profiles | TEXT (uuid) | Hosts 配置快照 |
| web_plugin_history | INTEGER AUTO | 插件打开历史（限 100） |
| plugin_states | TEXT (plugin_id) | 插件启用/配置 |
| user_scripts | TEXT (id) | 用户脚本：`match_patterns`(JSON) + `match_pattern`(旧版兼容) + code + enabled |
| script_templates | TEXT (id) | 脚本自定义模板（常用站点-脚本「我的模板」）：name + description + `match_patterns`(JSON) + code；支持分享（导出 JSON / 导入合并，按名称+代码判重） |

### 9.3 Schema 迁移

在 `lib.rs` setup 中使用 `ALTER TABLE ADD COLUMN` 行内迁移（幂等，静默忽略失败）：
```rust
let _ = conn.execute_batch("ALTER TABLE cursor_accounts ADD COLUMN notes TEXT;");
let _ = conn.execute_batch("ALTER TABLE web_plugins ADD COLUMN \"group\" TEXT NOT NULL DEFAULT '';");
// ... 共 ~10 条增量迁移
```

---

## 10. Tauri IPC 命令完整清单

### 10.1 Git Commands（git_commands.rs 33 条 + git_merge.rs 4 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `git_summarize_repos` | paths: Vec\<String\> | Vec\<GitRepoSummary\>（批量摘要，省进程往返） |
| `git_repo_summary` | path: String | GitRepoSummary |
| `git_status` | path: String | Vec\<GitStatusEntry\> |
| `git_stage` | path, files: Vec\<String\> | String |
| `git_unstage` | path, files: Vec\<String\> | String |
| `git_commit` | path, message: String | String |
| `git_push` | path: String | String |
| `git_pull` | path: String | String |
| `git_diff` | path, file_path, staged: bool, ignore_whitespace?: bool, context_lines?: u32（`-U`，上限 100000） | String |
| `git_merge_state` | path | GitMergeState（operation / conflicted / message / 双方标签） |
| `git_conflict_file` | path, file | GitConflictFile（kind / textual / ours / base / theirs / segments） |
| `git_resolve_conflict` | path, file, content? \| take?: ours/theirs/delete | String |
| `git_merge_abort` | path | String |
| `git_apply_cached` | path, patch, reverse?: bool, worktree?: bool（true 时打到工作区文件：按块还原 / 撤销还原；冲突中的文件拒绝） | String |
| `git_log` | path, limit?: usize | Vec\<CommitRecord\> |
| `git_discard` | path, file_path, untracked, staged: bool | String |
| `git_undo_last_commit` | path: String | String |
| `git_commit_context` | path: String | GitCommitContext |
| `git_is_repo` | path: String | bool |
| `git_remote_url` | path, remote?: String | Option\<String\> |
| `git_scan_repos` | path, max_depth?: u32 | Vec\<GitScannedRepo\> |
| `set_git_config` | scope, name, email | String |
| `set_repo_git_config` | repo_path, name, email | String |
| `get_repo_git_config` | repo_path | (String, String) |
| `get_git_config` | scope?: String | (String, String) |
| `git_create_branch` | path, name, base?: String（基点先解析 `refs/remotes/origin/<base>`，再退到本地同名分支） | String（建好并切过去） |
| `git_switch_branch` | path, name | String |
| `git_list_branches` | path | GitBranchList（current + local + remote；远端名剥掉 remote 段，只读本地引用、不联网） |
| `git_fetch_branch` | path, name | String（只推进一个远端跟踪引用，不动工作区） |
| `git_publish_branch` | path, name, base?: String | String（在 origin 上建分支，HEAD 与工作树都不动） |
| `git_pending_commits` | path | GitPendingCommits（见 §8.4：范围三档、上限 50、`total` / `truncated`） |
| `git_log_files` | path, count: i64（1–50）, since?: String | Vec\<GitCommitFiles\>（提交 + 改动的路径，无补丁） |
| `git_stash_push` | path, message?: String | String |
| `git_stash_list` | path | Vec\<GitStashEntry\> |
| `git_stash_pop` | path, index: u32 | String |
| `git_stash_drop` | path, index: u32 | String |
| `pick_directory` | — | Option\<String\> |

### 10.2 AI Commands（4 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `test_model_connection` | AIModelConfig | ModelConnectionResult |
| `list_provider_models` | provider, api_key, base_url | ListModelsResult（每条带 `modality`：vision/text/unknown） |
| `infer_model_modality` | provider, model | String（离线名称规则推断模态，见 `model_capability.rs`） |
| `infer_model_max_output` | provider, model | `Option<u32>`（离线推断单次 completion 上限；`list_provider_models` 亦解析厂商字段） |
| `generate_text` | config, system, user | String |
| `generate_text_stream` | config, system, user, request_id, history? | — (emit 事件) |

### 10.3 DSH Commands（13 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `start_dsh` | port?: u16 | DshInstance |
| `stop_dsh` | port: u16 | String |
| `list_dsh` | — | Vec\<DshInstance\> |
| `check_dsh_port` | port: u16 | bool |
| `check_dsh_http` | port: u16 | bool |
| `check_nodejs_installed` | — | bool |
| `get_dsh_version` | — | String |
| `get_dsh_latest_version` | — | String |
| `get_dsh_versions` | — | Vec\<String\> |
| `install_dsh` | version?: String | String (emit 进度) |
| `update_dsh` | version?: String | String (emit 进度) |
| `sync_model_to_dsh` | name, provider, api_key, base_url, model, max_tokens | String |

### 10.4 Cloudflared Commands（14 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `cloudflared_status` | — | CloudflaredStatus |
| `cloudflared_install` | — | String |
| `cloudflared_open_download` | — | — |
| `cloudflared_pick_binary` | — | Option\<String\> |
| `cloudflared_set_binary_path` | path: String | String |
| `cloudflared_clear_binary_path` | — | String |
| `cloudflared_pick_config` | — | Option\<String\> |
| `cloudflared_start_quick_tunnel` | local_url: String | TunnelStatus |
| `cloudflared_start_named_tunnel` | profile_id, hostname, token?, config_path?, local_url? | TunnelStatus |
| `cloudflared_stop_tunnel` | id: String | String |
| `cloudflared_stop_all_tunnels` | — | String |
| `cloudflared_tunnel_status` | — | Vec\<TunnelStatus\> |
| `cloudflared_setup_new_domain` | config_path, hostname, local_url | String |
| `open_in_browser` | url: String | — |

### 10.5 Hosts Commands（6 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `read_system_hosts` | — | String |
| `is_admin` | — | bool |
| `relaunch_as_admin` | — | ()（UAC 被拒 → Err） |
| `delete_host_backup` | `path` | ()（与还原同一白名单：仅备份目录内 `.bak`，无需管理员） |
| `write_system_hosts` | content: String | String |
| `list_host_backups` | — | Vec\<HostBackup\> |
| `restore_host_backup` | path: String | String |
| `backup_hosts_now` | — | String |

### 10.6 Cursor Commands（20 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `inspect_cursor_backup` | account_id | BackupInspect |
| `get_cursor_login_status` | — | {email, name, isLoggedIn} |
| `is_cursor_running` | — | bool |
| `init_account_profile` | account_id | String |
| `finish_account_profile` | account_id, expected_email?, relaunch? | String |
| `launch_cursor` | account_id? | String |
| `quit_cursor` | — | String |
| `get_cursor_profile_dir` | account_id | String |
| `switch_cursor_account` | target, current?, relaunch? | String |
| `delete_cursor_backup` | account_id | — |
| `get_cursor_disk_usage` | — | DiskUsage |
| `cleanup_cursor_full_backups` | — | CleanupResult |
| `cleanup_cursor_sealed_backups` | — | CleanupResult |
| `slim_cursor_state_dbs` | account_id? | SlimResult |
| `read_cursor_diagnostics` | account_id? | String |
| `list_cursor_backups` | — | Vec\<BackupInfo\> |
| `get_cursor_orphan_profiles` | — | OrphanReport |
| `cleanup_cursor_orphan_profiles` | — | CleanupResult |
| `inspect_cursor_update_state` | — | UpdateStateInspect |
| `cleanup_cursor_update_state` | — | CleanupResult |

> `cursor_quota_fetch`（`cursor_quota.rs`）不在上表：它不属于多身份管理，命令落在额度页——只读打开默认 profile 的 `state.vscdb` 取 `cursorAuth/*` 登录态，POST `DashboardService/GetCurrentPeriodUsage`（Bearer）拉当前账期用量，DTO 不含凭证。见 10.15 之后的 wb 域「额度」行。

### 10.7 DB Commands（2 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `db_load` | table: DbTable | Vec\<SqlRow\> |
| `db_save` | table, rows: Vec\<JSON\> | — |

### 10.8 Runtime Commands（11 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `list_runtime_versions` | — | Vec\<RuntimeVersion\> |
| `get_active_runtime` | kind: String | RuntimeVersion |
| `add_custom_runtime` | kind, path, name? | RuntimeVersion |
| `remove_custom_runtime` | kind, path | — |
| `switch_runtime` | kind, path, user_confirm | RuntimeSwitchResult |
| `plan_runtime_switch` | kind, path | RuntimeSwitchPlan |
| `open_runtime_folder` | path | — |
| `open_runtime_terminal` | path | — |
| `list_installable_runtimes` | kind: String | Vec\<InstallableVersion\> |
| `install_runtime` | kind, version | String |
| `uninstall_runtime` | kind, path | String |

### 10.9 Tray / AiHub Commands（8 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `open_ai_hub_with_text` | text? | — |
| `tray_toggle_ai_hub` | — | — |
| `hide_ai_hub` | — | — |
| `open_main_deepseek` | — | — |
| `open_main_tab` | tab: String（天玑设置传 `settings/tianji`） | — |
| `set_ai_hub_bubble_visible` | visible, x?, y? | — |
| `set_ai_hub_bubble_position` | x, y | — |
| `set_ai_hub_bubble_box` | width, height, hit?: `[x,y,w,h]` | —（桌宠窗尺寸：设置档位 + 就地菜单临时撑高，底边中心锚定；`hit` 是窗内可交互矩形（逻辑 px，`w = 0` = 整窗），`tray/gaze.rs` 按它切点击穿透，`tray/bubble.rs`） |
| `pick_pet_images` | — | 路径数组（系统文件框多选自备桌宠素材，`pet_pack_commands.rs`；rfd 走 spawn_blocking） |
| `read_pet_images` | paths | `[{name, dataUrl}]`（扩展名白名单 + 单文件 8MB 上限，交给前端画布抠像归一化） |
| `save_pet_pack` | frames: `[{name, dataUrl}]` | 帧数（文件名必须过 `<情绪>[-序号].png\|webm` 白名单，先清旧帧再写进 `%APPDATA%\…\pets\custom\`） |
| `load_pet_pack` | — | `[{name, dataUrl}]`（桌宠窗与设置页都读它；目录空 = 空数组 → `petSkin("custom")` 回落到内置熊猫 `src/assets/pets/panda/`，其 `timeline.json` 是「姿势文件 + 连续格数」的节拍表） |
| `clear_pet_pack` | — | 删除的帧数（只清这个目录里的文件） |
| `ai_hub_bubble_ready` | — | —（在 `tray/bubble.rs`） |

### 10.10 Tool Commands（10 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `set_auto_start` | enabled: bool | — |
| `get_auto_start` | — | bool |
| `copy_to_clipboard` | text: String | — |
| `read_clipboard` | — | String |
| `export_data` | — | String (JSON) |
| `import_data` | json: String | String |
| `save_text_file` | default_name?, content | String |
| `read_text_file` | path | String |
| `read_document_file` | path, cap? | String（docx/pdf/xlsx/csv 文本层，复用 `agent_docs::read_document`；PDF 无 OCR） |
| `ocr_image_file` | path, langs? | String（图片 OCR，Tesseract 方案 B，见 `agent_ocr.rs`；引擎缺失时明确报错） |
| `system_double_click_ms` | — | u32（系统双击间隔，桌宠的"双击打开天玑"按它判） |
| `pick_text_file` | — | Option\<String\> |
| `pick_source_file` | — | Option\<String\> |

### 10.11 Cancellation Commands（1 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `cancel_request` | request_id: String | — |

### 10.12 Plugin Commands（3 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `navigate_browser_window` | url: String | bool（是否复用了旧窗口） |
| `open_browser_window_with_toolbar` | url, width?, height?, label?, userscripts? | String（窗口 label） |
| `fetch_userscript_source` | url: String | String（脚本正文；http/https 白名单 + 20s 超时 + 2MB 上限） |

### 10.13 Report Commands（7 条）

| 命令 | 参数 | 返回 |
|------|------|------|
| `collect_test_report` | repoPath, base?, lastCommits?, since?, until? | TestReportBundle（单仓采集；结果只写进程内缓存，不落库） |
| `collect_folder_report` | folderName, repoPaths[], base?, lastCommits?, since?, until? | FolderReportBundle（同夹多仓并发采集后合并；失败仓进 `repos[].error`） |
| `generate_test_report_ai` | reportId, config, system?, requirement? | AiResult{markdown, warnings}；分块 map-reduce，`requirement` 为需求 / 验收标准，填了才输出「需求覆盖对照」 |
| `cancel_test_report_ai` | reportId | — |
| `save_report_ai_history` | entry: HistoryInput | 新行 id；生成成功后由前端调用，超过 50 条 FIFO 淘汰 |
| `list_report_ai_history` | — | HistoryEntry[]（新→旧，含 markdown，供面板展开） |
| `delete_report_ai_history` | id | — |

> 报告**本体不落库**：它是当前工作树的投影，每次选中都重算，存下来只会过期。唯一持久化的是 AI 结论历史 —— `report_history.rs` 的 `report_ai_history` 表（该表的 schema 与 CRUD 都在这个文件里，`lib.rs` setup 只调一次 `ensure_schema`）。
>
> 自动化测试执行 / 覆盖率 / 漏洞扫描相关的命令与数据表已整体移除，启动时 `DROP TABLE`（见 `lib.rs` setup）。

### 10.14 DevTools Commands（已移除）

工具箱页曾一度**零后端命令**：HTTP 客户端工具已整体删除，`devtools_commands.rs` 文件、`lib.rs` 的 `mod` 与 `generate_handler!` 注册、`devtools_http_request` 命令、前端 `invokeHttpRequest` 封装与 `storage.http*` 适配器全部移除；`http_saved_requests` / `http_history` 两张表在 `lib.rs` setup 里被 `DROP TABLE`（幂等，与测试功能那批一起）。**2026-10-21 起这条不再成立**：端口查杀搬进了工具箱页，带 2 条 `port_commands.rs` 命令（见 §10.16b），其余 9 个工具仍是纯前端。

> 更早删除的是「端口 / 进程查看与结束」：`devtools_list_ports` / `devtools_resolve_processes` / `devtools_kill_process`（随 `a3595b8` 新增快捷应用一起去掉，当时是为了和"按进程名 kill"去重）。**2026-10-09 以「端口查杀」形态回归，当时落在快捷应用页；2026-10-21 搬进工具箱页**（`devtools/PortKillerTool.tsx`，挂在新的 `group.system` 分组下）：命令是 `port_commands.rs` 的 `find_port_listeners` / `kill_port_listeners`（见 §10.16b），netstat 相关逻辑也从 `dsh_commands.rs` 抽到了这个共享模块，DSH 改为 `use` 它。工具箱其余 **9 个仍是纯前端工具**（转换 / 生成 / 解析 / 计算四组），端口查杀是唯一带后端命令的那个。

### 10.15 WorkBuddy Commands（17 条）

账号池与设置走 `wb_commands.rs`，签到走 `wb_checkin.rs`，扫码登录抓凭证走 `wb_capture.rs`。这些表**不进 `db_load`/`db_save` 白名单**（整表覆盖写对凭证表等于误删通道）。

| 分组 | 命令 |
|------|------|
| 账号池 | `wb_list_accounts` · `wb_add_account_manual` · `wb_update_account` · `wb_delete_account` · `wb_refresh_account_credential` · `wb_probe_account` |
| 设置 | `wb_get_settings` · `wb_update_settings`（上游协议 JSON 整体存 `wb_settings.adapter_json`，端点不写死） |
| 签到 | `wb_checkin_status` · `wb_checkin_now` · `wb_checkin_log_list` · `wb_checkin_log_clear` |
| 额度 | `wb_quota_status`（只读查 creditSummary 端点，按积分包拆分容量；事件 `wb-quota-done` 逐账号推送，账号额度页用） · `cursor_oauth_start(provider)` / `cursor_oauth_cancel`（Cursor 浏览器登录 `loginDeepControl`（参数须对齐官方客户端，含 `supportsSelectedTeamLogin=true`，否则团队账号网页端报 "Unable to complete sign-in"）+ 轮询 `auth/poll`，Cursor 与 Grok Bot 共用，令牌存 `quota_accounts`） · `deepseek_add_key`（先验余额再存 API Key） · `quota_accounts_list` / `quota_account_delete` · `cursor_quota_fetch(id)`（→ `DashboardService/GetCurrentPeriodUsage`） · `grok_bot_quota_fetch(id)`（→ `DashboardService/GetSandUsageStatus`） · `deepseek_balance_fetch(id)`（→ `api.deepseek.com/user/balance`） · `codex_oauth_start` / `codex_oauth_cancel`（链接授权：auth.openai.com PKCE，本机 `127.0.0.1:1455` 收回调，令牌存 `codex_accounts` 表） · `codex_list_accounts` / `codex_delete_account` · `codex_quota_fetch(id)`（临期自动续期 → `chatgpt.com/backend-api/wham/usage`，5 小时 / 每周限额） |
| 扫码登录 | `wb_open_cb_login_window` · `wb_close_cb_login_window` · `wb_capture_cb_login_cookies` · `wb_read_cb_login_probe` · `wb_cb_login_selftest` |

### 10.16 共用应用 Commands（9 条，`app_launcher_commands.rs`）

2026-12-09 快捷应用独立页已移除。此模块继续供协同办公、天玑、账号配额与端口查杀使用。新库不再创建 `quick_app_launchers`，已有记录保留但不再读写；旧页面路由回落工具箱。

| 命令 | 用途 |
|------|------|
| `scan_installed_apps` | 注册表 + 安装目录 + 开始菜单/桌面 `.lnk` 扫描（直接解析二进制，含 per-user CLI 精选清单） |
| `scan_desktop_apps` | 开始菜单 / 桌面快捷方式扫描；天玑搜索与启动本机程序 |
| `scan_store_packages` | 当前用户的微软商店（MSIX）包名（`PackageManager`，免管理员）；账号额度侧栏用它检测 OpenAI Codex / ChatGPT 等商店应用 |
| `launch_app` / `kill_app` | 启动 / 关闭（先正常退出，超时再强杀） |
| `is_app_running` / `check_apps_running` | 单个 / 批量运行态（tasklist 一次查询 + 缓存） |
| `extract_app_icon` | 提取真实图标（PNG 落临时文件回传路径） |
| `browse_app_file` | 原生文件选择器选 exe |

### 10.16b 端口查杀 Commands（2 条，`port_commands.rs`）

挂在**工具箱页的 `group.system` 分组**（`src/components/devtools/PortKillerTool.tsx`；2026-10-21 从快捷应用页迁入，原快捷应用页现已下线）。该文件同时是 netstat/taskkill 的**共享原语层**：`dsh_commands.rs` 的 `find_pid_by_port` / `kill_pid` / `is_port_in_use` / `wait_for_port_release` 都搬到了这里并改 `pub(crate)`，改解析等于改 DSH 停止逻辑。

| 命令 | 用途 |
|------|------|
| `find_port_listeners(ports)` | 查这些端口谁在监听：PID / 进程名 / 完整 exe 路径（`QueryFullProcessImageNameW`，无需新增 windows feature）/ IPv4+IPv6 地址（双栈同 PID 合并）/ 保护标记 |
| `kill_port_listeners(port, pids)` | `taskkill /T /F` 连进程树结束。**杀前重读 netstat**，只杀此刻仍监听该端口的 PID（PID 会被回收）；PID ≤ 4 与 csrss / lsass / svchost 等一律拒绝；返回 `portReleased`（bind 探针 **且** netstat 复检都过） |

> 合计核对（2026-10-10）：`lib.rs` 的 `generate_handler!` 实际注册 **164 条**（**这条是当日快照，此后一直在长：2026-10-22 实测 230 条**，口径见 AGENTS.md「计数口径：列表里 `模块::命令,` 的行」；下面各节的分域计数同理，可能滞后于代码），与本章各节相加一致（含 `report_history` 3 条与 `tray/bubble` 的 `ai_hub_bubble_ready`；当日新增额度域 14 条：`wb_quota_status`、`cursor_quota_fetch`、`grok_bot_quota_fetch`，Codex 的 `codex_oauth_start`、`codex_oauth_cancel`、`codex_list_accounts`、`codex_delete_account`、`codex_quota_fetch`，`quota_accounts.rs` 的 `cursor_oauth_start`、`cursor_oauth_cancel`、`deepseek_add_key`、`quota_accounts_list`、`quota_account_delete`，以及 `deepseek_balance_fetch`）。此前修正的两处历史计数偏差仍然成立：HTTP 客户端下线使 devtools 域从 1 条变 0 条；`migrate_account_to_profile` 只是 `cursor/mod.rs` 的内部函数、从未注册为命令，Cursor 章节因此是 20 条而非 21 条（更早文档写的 150 还把 `generate_handler!` 前后的两行非命令文本也计入了）。

### 10.17 Update Commands（3 条，`update_commands.rs`）

| 命令 | 参数 | 返回 |
|------|------|------|
| `update_fetch_release_info` | version | `ReleaseInfo{version, notes, setupUrl, setupSize, msiUrl, htmlUrl}`（GitHub 正文 + 资产；依次试 `v{ver}` → `{ver}` → latest，全失败才报错） |
| `update_download` | requestId, url | `DownloadedInstaller{path, size}`（流式写 `%APPDATA%\com.ai-workbench.app\updates\*.part` → 改名；每 1MB 发进度；30s 无数据超时；`CancelGuard` 可取消；大小不符 → 删文件报 `UPDATE_SIZE_MISMATCH`） |
| `update_install` | path | —（排好**分离的** PowerShell 看门狗 → 停 cloudflared 会话 → `app.exit(0)`；看门狗等 PID 消失后 `/S` 静默装，非零退出码自动改弹交互安装界面） |

进度事件 `app:update_progress`，payload 仍是 `{stage, percent, message}`，`stage ∈ fetch|download|verify|launch`。

> **配额兜底（实测过）**：`update_fetch_release_info` 三个 API 端点全失败（共享出口 IP 很容易打满匿名 60 次/小时）时，会改用**不占配额**的资产直链 HEAD 探测（`fallback_setup_urls`：`AI.Workbench_{v}_x64-setup.exe` 与 `ai_workbench_{v}_x64-setup.exe` 两个命名候选），命中就返回 `degraded: true`——升级照常，只是没有更新说明，前端显示 `notesRateLimited` 文案。HEAD 回包经 302 后**常没有 `Content-Length`**，所以 `setupSize` 可能是 0（=未知），真正的完整性校验用 GET 的 `content_length`。
>
> **NSIS 同版本重装不会重写主程序**（实测：`ai_workbench.exe` 的 mtime 保持原值，只有 `uninstall.exe` 与注册表被更新）。因此别拿主 exe 时间戳判断"装没装"，权威口径是注册表 `DisplayVersion` + 卸载器时间戳。

审计测试（默认不跑，会联网/动本机安装）：
```bash
cargo test --lib -- --ignored update_commands                                  # 取详情 + 下载 8.4 MB
AIWB_AUDIT_VERSION=0.2.8 cargo test --lib -- --ignored audit_real_silent_install  # 真静默重装
AIWB_AUDIT_WAIT_PID=<已安装实例PID> ...                                          # 复刻"先退应用再装"的等 PID 时序
```

> **事件命名的既有分裂**：AGENTS.md 写「事件 kebab-case」，但**进度类通道历史上都是冒号风格**（`runtime:install_progress` / `dsh:install_progress` / `cursor:switch_progress`），新增的 `app:update_progress` 沿用冒号以便与它们配对；流式文本类（`generate-text-chunk`）才是 kebab。别再"顺手统一"，改一处要改全套监听方。
>
> **为什么必须有看门狗**：NSIS 覆盖不了正在运行的 exe，「先起安装器 → 再退本进程」一定失败。也不要试图在退出前直接 `ShellExecute`。
>
> **版本探测 / 日志 / 资产只围绕 GitHub**（无 Gitee）：版本号走 `update_latest_tag`（API 失败跟网页 302）+ jsDelivr tag 索引兜底；详情与安装包走 `update_fetch_release_info`，API 打满时资产直链探测。取不到详情就降级为「在浏览器中打开」，不假装成功。
>
> **不做摘要校验**：`Cargo.toml` 没有 sha2/md5，完整性口径是 `content_length` 对比落地大小 + 下次启动版本号自然复检。

---

## 11. 依赖关系图

### 11.1 前端内部依赖

```
App.tsx
  ├─ core/boot.ts  → core/sqlite.ts, core/store.ts
  ├─ core/store.ts → core/storage.ts, core/types.ts, core/cursorMatch.ts, core/pathUtils.ts
  ├─ core/storage.ts → (Tauri invoke db_load/db_save)
  ├─ core/store/invocations.ts → (Tauri invoke × 20+)
  ├─ hooks/useTauriEvent.ts → (Tauri listen)
  ├─ lib/theme.ts
  ├─ lib/aiHubShortcut.ts → (Tauri registerShortcut)
  └─ components/*
       ├─ AIAssistant → aiProviders.ts, aiProviderLogos.ts, (Tauri ai_commands)
       ├─ AccountQuotaPanel → providerLogos.ts, (Tauri quota / wb / cursor oauth…)
       ├─ SnippetsManager → snippets.ts
       ├─ AiHubApp → snippets.ts, (Tauri generate_text_stream)
       ├─ CursorManager → (Tauri cursor commands)
       ├─ DeepSeekHarness → (Tauri dsh_commands)
       ├─ CloudflaredManager → (Tauri cloudflared_commands)
       └─ Settings → (Tauri tool_commands, getVersion)
```

### 11.2 Rust 后端内部依赖

```
lib.rs (Builder)
  ├─ db_commands.rs → DbState
  ├─ git_commands.rs (Command::new("git"))
  ├─ ai_commands.rs → reqwest
  ├─ dsh_commands.rs → DshState, config.rs
  ├─ cloudflared_commands.rs → CloudflaredState, config.rs
  ├─ hosts_commands.rs → chrono, windows (ReplaceFileW)
  ├─ runtime_commands.rs → windows (Registry)
  ├─ cursor/mod.rs → DbState, config.rs
  ├─ tray/mod.rs → TEA (TrayEvent), cursor
  ├─ tool_commands.rs → arboard, rfd
  ├─ cancellation.rs (stateful static HashMap)
  └─ config.rs (全局常量 + ErrorCode)
```

### 11.3 外部进程依赖

| 进程 | 用途 | 调用方式 |
|------|------|----------|
| `git` | Git 操作 | `Command::new("git").args(...)` |
| `cmd /c npm` | DSH 安装/查询版本 | `Command::new("cmd").args(["/c", "npm", ...])` |
| `node.exe` | DSH 服务 | 找到全局 node → `Command::new(node_path).arg(entry)` |
| `cloudflared.exe` | 公网隧道 | `resolve_cloudflared()` 找到路径 → spawn |
| `cursor.exe` | Cursor IDE | `launch_cursor` / `quit_cursor` |
| `winget` | cloudflared 安装 | `cmd /c winget install Cloudflare.cloudflared` |
| `ipconfig /flushdns` | DNS 刷新 | hosts 写入后执行 |
| `netstat -ano` | 端口 → PID | 查 DSH / cloudflared 占用的进程 |
| `taskkill /T /F /PID` | 杀进程 | DSH / cloudflared 停止 |
| `ReplaceFileW` (Win32) | 原子替换 | hosts / cloudflared config.yml 写入 |

---

## 12. 运行与调试

### 12.1 环境前置

```
Node.js ≥ 18
Rust ≥ 1.70
Windows 10/11 (WebView2 通常已预装)
可选: Git, Cursor, Node.js (for DSH), cloudflared
```

### 12.2 开发启动

```bash
# 1. 安装前端依赖
npm install

# 2. 仅前端（无桌面壳）
npm run dev
# 访问 http://localhost:1420

# 3. 完整 Tauri 开发模式
npm run tauri -- dev
```

### 12.3 快捷调试

#### 调试主窗口
```powershell
npm run tauri -- dev
# DevTools: Ctrl+Shift+I
```

#### 调试天玑窗口
在天玑窗口中按 `Ctrl+Shift+I` 打开 DevTools。

#### 调试托盘后台线程
托盘运行在独立窗口，可以通过 Tauri `emit` 日志或在 Rust 代码中 `eprintln!` 输出到 `cargo run` 终端。

### 12.4 Rust 后端日志

`eprintln!` 输出到 Tauri Dev Server 的终端窗口。
推荐格式: `eprintln!("[cursor] 切换失败: {e}");`

### 12.5 前端错误

React ErrorBoundary 捕获后渲染 fallback UI，控制台可见堆栈。

---

## 13. 打包与发布

### 13.1 版本同步（三处）

| 文件 | 字段 |
|------|------|
| `package.json` | `"version": "0.2.39"` |
| `tauri.conf.json` | `"version": "0.2.39"` |
| `Cargo.toml` | `version = "0.2.39"` |

> 另需同步 `package-lock.json` 的 2 处 `"version"`（随 `npm install` 写入），见 [README.md](../README.md)「版本号同步」。

### 13.2 构建

```bash
# 安装依赖
npm install

# 构建
npm run tauri -- build

# 调试构建
npm run tauri -- build -- --debug
```

### 13.3 产物

| 类型 | 路径 |
|------|------|
| NSIS 安装包 | `src-tauri/target/release/bundle/nsis/AI Workbench_<version>_x64-setup.exe` |
| MSI 安装包 | `src-tauri/target/release/bundle/msi/AI Workbench_<version>_x64_en-US.msi` |
| 便携 exe | `src-tauri/target/release/ai_workbench.exe` |
| MSI | `src-tauri/target/release/bundle/msi/` |

### 13.4 发布检查清单

- [ ] 三处版本号已同步
- [ ] DSH 认证补丁已测试（0.1.5-rc.1 / rc.2 等版本兼容）
- [ ] Cloudflared 临时 / 命名隧道均测试
- [ ] Hosts 读写 + 备份恢复 + atomic replace
- [ ] Cursor 账号初始化 + 切换 + 启动
- [ ] 导入/导出 JSON（含密钥明文警告）
- [ ] 关闭到托盘 → 托盘菜单可见
- [ ] 天玑快捷键 `Ctrl+Alt+K`（需要 admin 可能有权限限制）

---

## 14. 扩展指南

### 14.1 新增一个 Setting（用户偏好持久化到 localStorage）

**Step 1**: 在 `types.ts` 的 `AppSettings` 添加字段
```typescript
interface AppSettings {
  // ...existing
  myNewFeature: boolean;
}
```

**Step 2**: 在 `store.ts` 的 `DEFAULT_SETTINGS` 添加默认值

**完成** — persist 中间件自动合并。

### 14.2 新增一个 SQLite 表实体

**Step 1**: 前端 `core/types.ts` 添加 TypeScript 接口

**Step 2**: 前端 `core/storage.ts` 添加 table enum + load/save 方法

**Step 3**: 前端 `core/store.ts` 添加 load/add/update/delete 方法（使用 `withTable` + `optimisticUpdate`）

**Step 4**: 后端 `lib.rs` setup 中 `CREATE TABLE IF NOT EXISTS ...`

**Step 5**: 后端 `db_commands.rs` 添加表类型 + load_sql + insert_row

**完成** — 自动走 db_load/db_save 通道。

### 14.3 新增一个 Tauri IPC 命令（仅 Rust）

**Step 1**: 在对应模块 `src-tauri/src/xxx_commands.rs` 添加 `#[tauri::command]` 函数

```rust
#[tauri::command]
pub async fn my_new_command(arg1: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        // blocking work
        Ok("result".to_string())
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}
```

**Step 2**: 在 `lib.rs` 的 `invoke_handler` 中注册：
```rust
.my_new_command
```

**Step 3**: 前端调用：
```typescript
const { invoke } = await import('@tauri-apps/api/core');
const result = await invoke<string>('my_new_command', { arg1: 'hello' });
```

### 14.4 新增一个导航 Tab

**Step 1**: 在 `App.tsx` 的 `Tab` type 联合添加新类型

**Step 2**: 在 `NAV_NODES` 数组中添加导航项

**Step 3**: 在 JSX `main-body` 中添加条件渲染

**Step 4**: 创建新组件 `NewFeaturePage.tsx`

### 14.5 新增 i18n key

在对应 locale 文件（`locales/zh-CN/xxx.json` 和 `en-US/xxx.json`）添加 key-value，然后在组件中：
```typescript
const { t } = useTranslation('xxx');
t('myKey')
```

---

## 附录 A：事件（Emitter）清单

### Rust → Frontend 事件

| 事件名 | Payload | 触发时机 |
|--------|---------|----------|
| `generate-text-chunk` | `{ id, text }` | AI 流式每 chunk |
| `generate-text-done` | `{ id, elapsedMs, limited, promptTokens?, completionTokens?, contextChars?, budgetRatio?, trimmedRounds? }` | AI 流结束；桌宠用 `elapsedMs` / `limited` 决定撒花还是「步数用完了」 |
| `generate-text-error` | `{ id, error }` | AI 流错误 |
| `agent-step` | `{ id, tool, status, summary, detail, arg? }` | 天玑代理每一步；`arg` 是参数主串（path / command / pattern…），前端用它渲染本地化步骤，`summary` 保持中文（要喂模型与 digest） |
| `agent-plan` | `{ id, steps }` | 模型自己的 `update_plan` 计划卡（纯展示，不占动作步数） |
| `agent-approval` | `{ id, callId, tool, summary, preview, previewKind, deadlineAt }` | 天玑代理等用户确认；`deadlineAt` 是自动拒绝的 epoch ms，同时 `request_user_attention` 闪 `ai-hub` + `main` 两个窗口（天玑窗不进任务栏），落定后清掉 |
| `dsh:install_progress` | `{ stage, percent, message }` | DSH 安装进度 |
| `dsh:update_progress` | `{ stage, percent, message }` | DSH 更新进度 |
| `cloudflared-log` | `{ id, tag, line }` | cloudflared 日志行 |
| `cloudflared-url` | `{ id, url }` | 隧道拿到公网 URL |
| `tray-minimized` | — | 用户关闭窗口到托盘 |
| `ai-hub-pet-toggle` | — | 托盘「显示/隐藏桌宠」：主窗读 settings 后真正写盘并调 `set_ai_hub_bubble_visible` |
| `navigate-tab` | 主窗口路由字符串 | 打开对应页面，支持 `settings/tianji` 和旧入口 `tianji-assistant` |

> 这些事件都由 `app.emit` **广播给所有窗口**，所以桌宠窗（`ai-hub-bubble`）不用自己的通道：它直接 `listen` `agent-*` / `generate-text-*` 演情绪（`src/lib/petBrain.ts` 是唯一映射表）。
>
> 旧表里列过的 `ai-hub-bubble-enabled`（`boolean`，气泡显隐）**没有任何发射方**：`App.tsx` 里那条死监听已在 2026-10-26 删除，开关实际走 `set_ai_hub_bubble_visible` 命令（桌宠菜单里的"隐藏桌宠"写 `settings.aiHubBubbleEnabled`，主窗经 `storage` 事件同步），别再按这条事件写代码。

### Frontend → Frontend 跨窗广播

| 事件名 | Payload | 用途 |
|--------|---------|------|
| `app-theme-changed` | `AppTheme` | 设置页改主题后通知天玑 / 桌宠窗（各自 `applyDocumentTheme`） |
| `ai-hub-pet-changed` | `PetConfig & { packRev? }` | 设置页改桌宠形象 / 尺寸 / 安静模式后通知桌宠窗——它是另一个 webview，自己的 store 不会自动刷新；`packRev` 变了桌宠窗才去重读自备素材目录 |
| `ai-hub-pet-gaze` | `{ x, y }`（-1..1 归一化方向） | `tray/gaze.rs` 每 70ms 读全局光标推给桌宠窗（窗不可见时降频到 400ms 且不发） |
| `ai-hub-pet-hot` | `{ hot, x, y }` | 同一节拍里的命中判定翻转：`hot` 决定 `set_ignore_cursor_events`（窗内透明留白穿透给桌面），`x/y` 是光标在可交互矩形内的归一化位置，前端据此做悬停摸头；左键按住期间强制不穿透 |

### Frontend → Rust Event

| 事件名 | 触发 |
|--------|------|
| `tray-minimized` | App.tsx handleClose() |

---

## 附录 B：示例模板

提示词页只保留一个示例「报错诊断」（`buildExampleSnippet()`，id `seed-debug`）：片段表为空时放入，只放一次（localStorage `snippets-example-seeded` 置 `1`），用户删掉后不再补回。旧版曾注入 5 个 `seed-*` 片段并在缺失时按 id 补回；其余 4 条（git status 简报 / curl JSON POST / 角色提示框架 / Commit message 模板）现在由 `loadSnippets` 删除，前提是名称与内容仍是原样，用户改过的保留。原文在 `store/helpers.ts` 的 `LEGACY_SEED_SNIPPETS`，仅用于比对。

---

## 附录 C：Provider 元数据

`lib/aiProviders.ts` 包含每个 provider 的：
- displayName
- defaultBaseUrl
- apiKeyHint
- authType（api / token_plan）
- 特殊行为（如 mimo 用 `api-key` header）

---

*Generated from source analysis on 2026-09-15*

## IM BOT 共享能力平台（2026-12 增量）

前后端入口、SQLite 迁移、技能格式、MCP 命令与新通道接入以 [IM BOT 平台](im-bot-platform.md) 为当前事实。旧章节的企微单通道布局及 Node SkyWalking MCP 已被替代。

## 能力中心（2026-12-11）

全局资源服务、原存储身份保留、检查与实际使用范围见 [能力中心](capability-center.md)。IM 页旧技能/连接器管理已移除。
