# AI Workbench (AI 工作台)

基于 **Tauri v2 + React + Rust/SQLite** 的 Windows 桌面应用，定位为 **AI 驱动的开发工具箱**。核心是 **DeepSeek 本地服务**，辅以模型配置、提示词、Git / Cursor 多身份与账号配额，以及公网隧道、常用站点、Hosts 管理等能力。所有数据留在本机，不上传密钥。

## 效果图

![AI Workbench 效果图](docs/screenshot.png)

## 功能特性

### AI 工作台

- **天玑（AI 助手）**：全局快捷键唤起的多轮流式对话，Code / Work 双轨与任务模式钉住，同一会话可逐轮切换模型。四档权限（只读 / 编辑 / 审查托管 / 完全），写文件与执行命令前可用 diff 审批，改动可整体撤销。
  - 支持图文对话、文档附件（docx / pdf / xlsx / csv）与本机 OCR，`/` 命令面板与片段、项目级技能与记忆、MCP 服务接入
- **企业微信机器人**：Bot ID + Secret 长连接，私聊配对与群聊 @ 触发，复用天玑的代理能力；可选文档优先问答、逆向文档每日更新与 SkyWalking 线上排障。细节见 [DSH 排障边界](docs/wecom-dsh-engine.md)。
- 企微的「通道汇总」提供概览、事件诊断和日志。事件诊断可查询本地仍保留的最近 7 天记录。概览在有数据时显示最近运行快照。「日志」默认打开会话日志，快照和会话日志都可跳到关联请求的诊断结果。
- **逆向工程**：按工作区管理多个 Git 来源仓库，支持全量建档、按已处理提交增量更新和日期回填。文档直接写入所选文档仓库的相对目录，打开目录即可查看；生成或质检失败时保留已写入文件，支持续跑和查看差异。来源仓按固定 SHA 分析，文档新增内容优先沿用现有分类，无合适分类的技术说明放到 `工程文档/<来源仓库>/`。
  项目设置可选择独立天玑 / DSH 模型，编辑文档生成和质量检查提示词，配置定时运行及可选群通知。日常更新按提交采集点持续追踪，日期回填保留原增量起点。文件原始内容与批次结果保存本机快照，结束运行后文档继续保留。
  大工作区按固定源码的文件大小与模块目录合并批次，每批最多 48 个文件与约 160KB 源码；DSH 在任务内复用进程，每批使用独立上下文。续跑保留已完成批次，仅重排剩余文件。群通知按已验证摘要列出功能与规则变化、文档补充，省略本机路径和源码引用。
  临时源码证据按任务独立存放，同轮各批复用路径，重试分配新目录，避免上次异常退出留下的目录阻塞任务。
  当前任务状态集中在进度卡展示；概览在有当前任务时显示上次运行，没有当前任务时显示最近结果，减少重复提示。
- **Harness**：管理并内嵌本机 DeepSeek 本地服务（DSH）的 Web UI。
- **模型广场**：多厂商与 OpenAI 兼容接口，连接测试、按场景绑定、探测本机 Ollama / LM Studio；保留模型列表与模型对比，API Key 经 Windows DPAPI 加密落库。
- **提示词库**：AI 工作台下的独立页面，管理本地提示词，支持参数替换、搜索、标签、拖拽排序、JSON 导入导出及插入天玑。
- **工作待办**：结构化待办（标题 / 标签 / 描述），日视图 / 看板 / 仪表盘；数据仅本机。

### 账号资产

- **Cursor**：多账号一键切换（同一时刻仅一个账号在线）
- **账号配额**：Cursor / WorkBuddy / DeepSeek / Claude 等额度看板与签到；小米 MiMo 支持扫码登录与自动续期，适配迁移后的 `mimo.mi.com/platform/` 开放平台

### 工程管理

- **Git 管理**：多仓库扫描与身份绑定；批量拉取 / 推送 / 建分支（推送前预览提交清单）；IDEA 式 diff 查看与暂存；冲突一律交给人处理
- **Git 报告**：基于 diff 的静态分析，可选 AI 补充覆盖与必测场景
- **环境变量**：本机开发运行时配置

### 网络管理

- **公网隧道**：基于 cloudflared 的临时 / 命名隧道（[文档](docs/cloudflared.md)）
- **常用站点**：站点书签 + 油猴式用户脚本（内置 / 自定义模板，支持 JSON 分享导入导出）
- **Hosts 管理**：读写系统 hosts，多套配置切换与备份恢复（需管理员）

### 系统工具

- **工具箱**：JSON、编解码、时间戳、Cron、UUID、Hash、JWT、正则、计算器、端口查杀
- **快捷应用**：常用应用一键启动 / 关闭

### 设置

- 多主题（含冰蓝、冷银、香槟金三款液态玻璃风格主题）、中英双语、开机自启
- 「设置 → 天玑设置」下有四个页签「交互权限 / 助手能力 / 预算兼容 / 联网扩展」。在「交互权限」可设置快捷键和角色档位，在「联网扩展」可配置网页抓取、MCP 服务和天玑 API。
- 天玑窗口右上角「历史」旁的齿轮可直达「天玑设置」。打开后收起对话窗口，重新唤起天玑可继续当前对话和输入。
- 本机 AI 用量台账（近 14 天走势默认显示曲线）、应用内检查更新、数据导出 / 导入

## 侧边栏导航

侧栏使用紧凑布局，分组标题带展开箭头；选中项采用轻底色圆角矩形与左侧短标记。菜单区独立滚动，设置与侧栏折叠按钮固定在底部。支持在「设置 → 菜单配置」中调整分组、排序与名称。

```
AI 工作台
├── Harness
├── 协同办公
├── 工作待办
├── 模型广场（列表 / 对比）
└── 提示词库

账号资产
├── Cursor
└── 账号配额

工程管理
├── 环境变量
├── Git 管理
└── 逆向工程

智能互联
└── IM 机器人

网络管理
├── 常用站点
└── 公网隧道

系统工具
├── 工具箱
├── 快捷应用
└── Hosts 管理

设置（固定在侧栏底部）
├── 常规设置
├── 菜单配置
├── 天玑设置
├── 用量统计
└── 关于版本
```

## 技术栈

| 层 | 技术 |
|---|---|
| 前端 | React 18 + TypeScript + Vite 5 |
| 后端 | Tauri v2 + Rust |
| 持久化 | SQLite（`rusqlite` bundled） |
| 状态 | Zustand 5 |
| 样式 | 纯 CSS（`data-theme`） |
| i18n | i18next |

## 快速开始

### 环境要求

- Node.js 18+
- Rust 1.70+
- Windows 10/11
- WebView2（Win10/11 通常已预装）

### 安装与开发

```bash
git clone <repo-url>
cd ai-workbench
npm install
npm run tauri -- dev
```

仅前端 Vite（无桌面壳）：

```bash
npm run dev
```

## 打安装包（Windows exe）

发布前先**同步版本号**（四处保持一致）：`package.json`、`package-lock.json`（2 处）、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`（最容易漏，决定 exe 文件属性版本）。当前版本：`0.2.48`。

```bash
npm install
npm run tauri -- build
```

| 类型 | 路径 |
|------|------|
| NSIS 安装包 | `src-tauri/target/release/bundle/nsis/*.exe` |
| MSI（若生成） | `src-tauri/target/release/bundle/msi/` |
| 便携 exe | `src-tauri/target/release/ai_workbench.exe` |

### 分发注意

- 需要目标机器具备 **WebView2**
- DeepSeek 功能依赖本机 **Node.js + npm**（全局 `@deepseek-ai/dsh`）
- 公网隧道依赖本机 `cloudflared`（应用内可安装或指定 exe）
- 修改 Hosts 需**管理员**运行
- **不要**把用户数据目录（`%APPDATA%\com.ai-workbench.app\`）打包进安装包；安装包不含用户的 API Key / Token

## 隐私说明

- API Key、Tunnel Token、Cursor 密码备忘等保存在本机 SQLite：`%APPDATA%\com.ai-workbench.app\ai-workbench.db`
- 不会上传密钥；请勿分享数据库或导出的含密钥 JSON
- 书签图标只向**目标站点自身**请求 `/favicon.ico`，不经过第三方图标服务
- 「常用站点 → 从网址导入」由本机直接向你填写的脚本地址发起请求（不经第三方中转）

## 免责声明

- 本项目为个人开发的本地工具，与 DeepSeek、Cloudflare、Cursor 等厂商**无任何隶属或合作关系**；相关名称与图标仅用于描述兼容对象，版权归原作者所有
- Hosts 修改、公网隧道等功能仅供合法用途，使用者需遵守当地法律法规
- 使用本项目产生的任何直接或间接风险由使用者自行承担

## 项目结构（摘要）

```
ai-workbench/
├── src/                 # React 前端（App、components、core、locales）
├── src-tauri/           # Tauri + Rust 命令（见 src/lib.rs invoke_handler）
├── scripts/             # 构建检查脚本与内置预设脚本
├── docs/                # 截图、品牌图、专题文档
└── package.json
```

后端命令按模块拆分于 `src-tauri/src/*_commands.rs`，完整列表以 `src-tauri/src/lib.rs` 注册为准。

## 已知限制

1. 目前仅面向 **Windows**
2. 天玑是本机 Harness（四档权限 + Code/Work 双轨 + 工具代理）；侧栏 DeepSeek Harness 仍是独立的 DSH 深度对话入口
3. DeepSeek / cloudflared 依赖本机环境
4. Git 提交页基于收藏仓库扫描

## 许可

MIT
