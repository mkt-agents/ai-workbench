# IM BOT 共享能力平台

企微和微信共用本机运行内核。BOT 页现为「机器人 / 能力方案 / 运行记录」，实现入口为 `src/components/ImBotPage.tsx`。技能、连接器、第三方 MCP 与对外授权已迁入全局 [能力中心](capability-center.md)。两种已接入通道均支持多账号；飞书与钉钉当前只有通知连接器，没有冒充完整机器人接入。

页面采用单标题、分段导航和在线汇总；机器人卡片使用通道品牌图标，突出连接状态、绑定方案、活动回合与队列，ID 以省略文本和完整复制按钮展示。点击绑定方案可直接打开该方案编辑。通道快捷筛选、名称/ID/方案搜索和状态筛选可组合使用，`/` 聚焦搜索、Escape 清空。共享方案在宽窗以卡片排布，显示工作区、权限和资源数量；窄窗基于容器宽度换行，弹窗固定操作区保持可见。本轮视觉改动不改变凭据、访问策略或运行权限。

## 配置归属

| 对象 | 独立保存的内容 | 代码入口 |
|---|---|---|
| 机器人账号 | 通道凭据、名称、启停、准入、配对、方案绑定 | `src/lib/im/types.ts`、`im_runtime.rs` |
| 能力方案 | 引擎、模型、思考、权限、工作区、并发、回答方式、提示词、技能和工具资源引用 | `im_config.rs`、`ImProfileEditor.tsx` |
| 连接器 | SkyWalking 测试/生产、企微业务 Corpid/应用 Secret、各平台通知地址 | `CapabilityConnectorEditor.tsx` |
| 技能 | 内置方法、自定义内容、项目/全局文件、启用状态 | `im_services.rs`、`harness_config.rs` |
| MCP 客户端授权 | 允许的方案、连接器、具体工具、写权限和撤销时间 | `im_mcp.rs` |

共享方案不共享会话、审批、并发占用、游标或历史。修改共享方案或连接器前列出影响范围；内容热更新与需要退役的配置由既有 `wecom_channel_config` 语义比较处理。保存采用 SQLite revision CAS，应用时再验证 workspaceRevision，防止旧窗口复活已停用账号或覆盖新的访问策略。方案 revision 由服务端根据有效资源变化保持单调。

企微业务连接器在天玑中沿用逐项审批；DSH 使用同程序 `--wecom-business-mcp` 调用共享业务实现，四个查询操作在各档可用，创建/追加只在用户主动选择 Full 后开放。编辑/审查档尚未实现 DSH 远程业务写审批回执，因此不下发这些写工具，直接调用也在网络请求前拒绝；界面明确显示这个差异。配置包括权限和凭据，整体用 DPAPI 保护，不依赖运行中的企微账号。

## 功能登记与组件归属

| 既有能力 | 共享实现及入口 | 通道边界 |
|---|---|---|
| 扫码、手动凭据、密钥保护、编辑、启停、重连、状态、多个 BOT | `ImAccounts`、`ImAccountEditor`、`im_runtime`；扫码继续使用原平台协议 | 企微扫码/手动；微信扫码/验证；微信密钥和游标逐账号独立 |
| 天玑/DSH、模型/思考强度、模型刷新、配置镜像、Harness 同步 | `ImProfileEditor`、`im_config`、`im_dsh_models`、`im_dsh_sync`、既有 DSH 引擎 | 模型目录不再依赖第一台企微 BOT |
| 自动、文档、文档+代码、代码、联动回答、自我介绍、私群增强 | 方案配置、共享 `Orchestrator`、技能注入 | 微信没有群聊能力，保留私聊设置 |
| 白名单、配对、撤销、群聊 @、四档权限、审批码、五分钟审批超时 | `ImAccountEditor`、原 policy/agent_policy、账号作用域审批 | 微信仅响应扫码绑定用户，并继续检查账号策略 |
| 新会话、停止、进度、历史恢复、显式共享任务、并发与等待 | 原会话/任务/调度/进度内核，虚拟发送适配器 | 微信私聊没有群共享任务；不展示或提供未实现的群协议 |
| 文档、源码、日志联动；SkyWalking 日志、trace、指标、时区、分页、证据与报告 | 共享能力、六类内置技能、原排障与报告校验模块 | 资源从当前请求绑定，无第一台 BOT 配置回退 |
| 图片/文件入站、看图、附件输出、Markdown/流程图转换 | 原媒体与格式组件，`WecomSocket` 真实/虚拟发送接缝 | 企微保持现有能力；微信现为私聊文本，不伪装图片/文件上传；企微素材字段仍需原有真机验证 |
| 企微文档、日程、智能表格查询与创建 | 独立业务连接器，`wecom_biz` | 可以从微信或外部客户端显式调用绑定的企微业务；不把 Bot 凭据当应用凭据 |
| 逆向文档、质量检查、历史、预览与调度通知 | 既有逆向工程页和 `reverse_doc` 服务 | 不重复创建旧项目；外部 MCP 只生成独立工作树预览，不能发布 |
| 在线汇总、并发、请求阶段、耗时、日志、会话旁证、导出 | `ImRuns` 复用原诊断组件 | 新事件带 channel/accountId/profileId/profileRevision；旧无归属事件不猜测，原始日志明确按全通道查看 |

## 技能

内置 `document-research`、`code-analysis`、`linked-analysis`、`log-investigation`、`reverse-doc`、`wecom-business`。这些是任务方法，执行权限和证据校验仍由宿主实施。

兼容 `.ai-workbench/skills/*.md` 和 `.ai-workbench/skills/<name>/SKILL.md`，全局目录为应用数据目录下 `harness/skills/`。优先级为项目、全局、内置；自定义技能存 SQLite。内置技能可复制再编辑，项目/全局技能经已发现目录与 canonical 路径核验后保存回原文件，保留其他 YAML 元数据。技能发现合并目录，不删除其他工作区的禁用偏好。支持标准 SKILL.md 导入导出。

## 本地 MCP

在「MCP 接入」创建授权后复制客户端配置。配置指向已安装的同一个 `ai_workbench.exe --im-mcp --grant-file <本机文件>`；程序在 Tauri GUI/单实例启动前处理 stdio，不会打开第二个应用窗口。需要 AI Workbench 已在后台运行。

stdio 仅输出换行 JSON-RPC。桥接通过拒绝远程、仅当前 Windows SID 可访问的命名管道认证；授权文件中的令牌由 DPAPI 保护，命令行不含明文令牌。撤销后后续调用立即失败，并取消该授权发起的任务与文档预览。

| 工具组 | 名称 |
|---|---|
| 资源与运行 | `profiles_list`、`skills_list`、`bots_status`、`diagnostics_query` |
| 检索 | `doc_search`、`code_search`、`log_query` |
| 业务 | `wecom_business`（查询/创建/追加按写授权区分） |
| 方案委托 | `task_start`、`task_status`、`task_cancel`、`task_respond` |
| 逆向文档预览 | `reverse_doc_start`、`reverse_doc_status`、`reverse_doc_cancel` |

外部任务限定授权方案和连接器，默认只读，Full 对外收窄为工作区权限，清除桌面全局记住的审批，不继承调度、推送和通知，也不会递归连接自身 MCP。显式 sessionId 在同一授权/方案内复用上下文；不传则新建。状态轮询不把传输终稿误当成功，取消只针对本轮，终态冻结。

外部逆向文档调用复用原质量检查流程，在应用管理的 detached 工作树生成预览；不修改原工作区、不自动发布、不触发已保存项目的通知或定时任务。结果提供项目、运行和预览目录，后续由既有逆向工程页审阅。

## SkyWalking 单一实现

天玑工具、本地 MCP 和 DSH 内置 MCP 都调用 `wecom_skywalking::run_with_budget`。DSH 的内置服务改为同程序 `--skywalking-mcp <配置路径>`，删除旧 Node 查询副本。配置认证头使用 DPAPI；按引擎、会话、配置分配独立 `.turn` 文件。每轮最多 24 次实际 HTTP；新令牌清空该轮预算及缓存，缺失/空令牌不会放宽上限。原有有限采集、时间与证据边界继续生效。

## 迁移与恢复

首次在原设置和模型水合完成后迁移：每台企微各生成方案，保留本地账号 ID 与平台 botId；微信快照当时实际使用的天玑模型与回答设置。旧原始群/私聊身份不猜测迁移。后端在同一事务写入初始配置和 `im_workspace_migration_backup` 恢复行，封存原 wecom*/weixin* 设置及初始文档，均由 DPAPI 保护；导入失败一起回滚，重复导入不能覆盖已保存数据。

`im_workspace` 是新业务配置的唯一事实，旧 localStorage 字段只保留迁移兼容数据，不继续由新页面写入。旧通道 apply 在已迁移时明确拒绝覆盖，逆向工程专用命令不受影响。恢复行没有暴露给外部 MCP；人工恢复应先退出应用、备份 SQLite，再根据对应 revision 审核恢复，不能直接运行旧版覆盖新配置。

## 新通道接入

新适配器只负责认证与接收生命周期、标准消息映射、发送和真实能力声明。按 `im_runtime` 的账号生命周期接入，复用现有会话/审批/双引擎/技能/连接器。群聊、@、卡片、消息替换、媒体必须逐项实现和验证后开放。不要复制一份企微配置页或问答内核。

## 验证入口

`node scripts/test-im-platform.mjs` 检查迁移、微信绑定白名单、技能发现保留状态；`npm run build`、`npm run check:css`；`cargo test --offline --manifest-path src-tauri/Cargo.toml`。Rust 定向覆盖 SQLite 导入与恢复、资源范围、审批与取消、虚拟发送、Windows 命名管道、独立文档预览以及共享 SkyWalking 预算。

本轮使用本地模拟 OAP 和 GUI 子系统程序副本验证两个 stdio 入口。浏览器夹具验证六入口、影响确认、方案保存、800px 窄窗与双语。真实企微/微信/OAP、出站媒体及安装包运行验收需要使用目标环境另行执行；本轮未主动连接真实 BOT 或发送消息。
