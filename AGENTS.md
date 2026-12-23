# AGENTS.md

面向 AI 编码代理的项目指南。改代码前先读本文件；现行链路与源码入口见 [工程文档导航](docs/README.md)，历史设计与交接见 [Code Wiki](docs/CODE_WIKI.md) 和 [交接文档](交接文档.md)。

## 能力资源归属（新增功能必读）

- 新增可配置的技能、第三方 MCP 服务或连接器时，**资源定义、发现、增删改、启停、凭据和检查入口统一归能力中心**。复用共享目录与类型化 IPC；不要在业务模块再写一份技能正文、服务配置表、资源编辑器或工具探测命令。
- 业务页只保存资源绑定（技能名、服务/连接器 ID）和本项目的使用设置。允许用户在业务页选择或更换绑定；管理按钮应携带工作区和返回地址，离开未保存草稿前先确认。缺失或停用的绑定须说明原因，不能静默改绑。
- 宿主仍负责授权。像逆向工程这样的任务内置工具，由运行时定义派生只读目录供中心展示；**看见工具或检查成功不等于授权调用**。评审新能力时核对三处：谁管理资源、业务保存了什么、调用时由谁验证权限。接入范例见 [能力中心](docs/capability-center.md#逆向工程如何接入)。

## 项目定位

**已确认定位（见 `ROADMAP.md`）**：**AI 驱动的开发工具箱**——集成天玑、DeepSeek 本地服务、多模型执行与开发者本机工具。

- **愿景**：本地优先。配置和业务数据保存在本机；选用云模型、IM 或其他外部通道时，相关请求发往所选服务。提示词库用于模板复用，已移除旧提示词优化功能。
- **功能分层**：AI 工作台提供 DSH、模型广场、提示词库、能力中心；工程管理提供多仓 Git 与逆向工程；协同办公、账号资产、智能互联、网络管理与系统工具是独立业务域。
- **已移除的功能，不要再去找**：自动化测试执行 / 测试用例管理 / 覆盖率 / 漏洞扫描整套能力已删除，其历史文档（`test-assistant-*.md`）也已清理，相关数据表在 `lib.rs` setup 中被 `DROP TABLE`。Git 报告页是**静态分析 + 按需 AI**：只读 git diff，不执行测试、不产出覆盖率。若需查阅旧实现，`git log -- docs/test-assistant-summary.md` 仍可回溯（最后出现在 `4a03f74`）。工具箱页的 **HTTP 客户端**同样已整体删除：`HttpClientTool.tsx` / `devtools_commands.rs`（该域只剩这一条命令，文件一起删了）/ `http_saved_requests` + `http_history` 两张表（setup 里 `DROP TABLE`）/ devtools i18n 的 `http.*` 与 `group.network`，工具箱现在是 10 个（转换 / 生成 / 解析 / 计算 / 系统五组）。
- **AI 能力在范围内**：天玑流式对话、仓库工具代理、报告与提交里的模型调用都可以继续做。天玑定位是本机 Harness：桌面普通会话进 `agent_run_session`、检查点任务进 `agent_run_task`，均使用共享代理执行层，按四档权限决定能做什么（`agent_policy.rs` 的 `tool_gate` / `offered_tools` 是唯一事实，档位字符串解析 fail-closed：未知值回落只读）：**只读权限**（默认）只能读文件、搜索、跑只读 git；**编辑权限**可直接改工作区内文件，其它命令、删除移动、启动或结束程序、系统设置（hosts / 隧道 / 运行时）先问用户，审批可选「本轮同类都允许」或「以后都允许」（同类按 `action_kind`：命令按程序名分，git 按子命令分，允许 `git add` 不等于允许 `git pull`；「以后都允许」记在**最细的已知范围**：有当前分支就写 `settings.agentAlwaysAllowByBranch`（仓库 → 分支 → kind，分支由 `git_current_branch` 问一次，切分支 / 天玑窗重新获得焦点 / 每轮跑完都会重查，detached HEAD 与非 git 目录回落到仓库层）、只有仓库写 `settings.agentAlwaysAllowByRepo`、都没有才写 `settings.agentAlwaysAllow`，每层上限 20 条（分支层每个仓库只留最近 5 个分支，写入时按对象键序回收），设置页「记住的审批」可展开逐条删除或一键清空，只在 `Gate::Ask` 出现——审查档与完全权限不给，改前确认降下来的那一档也不给）；设置项 `settings.agentDiffConfirm` 开着时编辑档的 `write_file` / `edit_file` 先弹带 diff 的审批卡（`agent_policy::needs_diff_confirm`，拒绝即不落盘）；**审查托管**（EXP）先让 AI 审，只有明确放行才不问用户；**完全权限**不再询问，并且**可以访问整台电脑**（其它档位不出当前工作区；选整个工作区时根目录是工作区文件夹，见 `aiHub/repoSelection.ts` 的 `agentTarget`），必须由用户在菜单里主动选、首次二次确认，快捷键不会轮到它。模型标了「支持看图」时，完全权限还提供截屏和鼠标键盘操作（`agent_computer.rs`，左上角紧急停止，天玑窗口不进截图，首次使用确认截图会发给模型服务商）。任何档位都不放开：Git 冲突交给用户（仓库合并中 / 有未合并路径时，git 写操作与改文件一律拒绝并提示去 Git 管理 → 提交页，`agent.rs` 的 `conflict_block`；含冲突标记的文件不让 AI 改；`-X`/`-s` 选边、`checkout --ours/--theirs`、强推、`rebase`、`stash drop/clear` 在黑名单里），危险命令黑名单（`command_blocked`，git 部分按子命令和参数判定：`agent_policy::git_call_blocked`）、受保护路径（`agent_fs::Protected`：Windows、Program Files、本应用数据目录、任何 `.git` 目录不能写；磁盘根目录和用户主目录不能删 / 移）、删除一律进回收站。**等用户确认时不要静默失败**：审批 5 分钟超时自动拒绝，所以 `agent.rs` 的 `emit_approval` 会 `request_user_attention` 闪任务栏（天玑窗 `skip_taskbar`，主窗一起闪）、payload 带 `deadlineAt`，前端答案滚出视野时吸一条审批条；「等确认时唤回窗口」是用户主动开的 localStorage `qa-approval-focus`（默认关，只在 `useAskStream` 里调既有 `show_ai_hub`，不改 `bubble.rs`）。代理改过工作区（写文件 / git 写操作）后 `aiHub/config.ts` 的 `stepsMutatedWorkspace` 会作废 120s 上下文缓存，避免下一问还带着改动之前的 diff；缓存条目另外带一份 `workspace_fingerprint` 摘要（`agent_freshness.rs`），`useAskContext` 在 TTL 内命中前先比对，编辑器保存 / 外部 `git checkout` 也会触发重采。长任务由模型自己的 `update_plan` 工具产出计划卡（`agent-plan` 事件 → `AiHubTurn.plan` → `AgentPlanCard`，全档位可用的纯展示工具，不占动作步数），桌面 Code/Work 多轮上下文由 `model_budget::resolve_budget` 按实际模型窗口、工具定义和输出预留分配预算，再由 `agent_compaction` 裁短旧工具结果并压缩早期问答；原文保存在 SQLite。窗口来源为手动覆盖 → 当前接口/型号匹配的能力缓存 → 精确型号资料 → 未知 48k，天玑设置可额外封顶。新模型配置默认自动输出（最多 8192，兼顾已知输出能力与小窗口）；旧配置保留手动 `maxTokens`。进度条为总输入 / 有效窗口，压缩压力另按内容预算计算。其它入口仍沿用原预算策略。2026-10-23（M4）又加了四样：`symbols`（启发式定义定位，全档可用，`agent_symbols.rs`）、`web_fetch`（只认 https + `settings.agentWebAllow` 白名单，白名单空则连工具都不下发，跳转逐跳重过白名单（≤3 跳），读/编辑档 Ask，`agent_web.rs`）、`task`（只读子代理，16 轮 / 800 字结论 / 不能嵌套也不能写，默认关，`settings.agentSubagents` 打开才下发）和「撤销这次改动」（`agent_undo.rs`：写文件前快照到 `%APPDATA%\com.ai-workbench.app\agent-snapshots\<requestId>\`，保留 20 轮 / 50MB，`emit_done` 带 `undoToken` → `AiHubTurn.undoToken` → 答案下方按钮）。MCP 客户端（`mcp.rs`）：「能力中心 → 能力资源」中配置的第三方 stdio MCP 服务（表 `mcp_servers`）只把启用且填全的随 `agent_run` 下发，后端每轮开场为每个服务起一次进程列工具（`cmd /c <command> <args>`，换行分隔 JSON-RPC，`initialize` → `tools/list`，一次调用一个进程、用完即关，服务失败只让这一轮少几个工具），工具名 `mcp_<server>_<tool>`，派发靠本轮列到的 (server, tool) 表查找；闸门是 `tool_gate` 的前缀规则——完全权限 `Allow`、审查 `Review`、其余一律 `Ask`（工具能力由服务决定，不能沿用"未知工具即放行"）。截图和文字上下文一样只发给所选模型服务商，不落盘、不上传密钥。**2026-10-25 起天玑不再只做代码**：产品轨 `settings.aiHubTrack`（`code` | `work`，输入区 Code/Work 胶囊，跨窗同步）与任务模式正交——Work 未钉住时默认按 `doc` 收窄工具与建议词，Code 轨保持原自动行为；任务模式（对话 / 代码 / 文档 / 数据 / 调研 / 运维）是设置项 `aiHubTaskMode`，语义是「**钉住**」——默认**自动**（空值 / `code` 都算：不收窄工具、路由交给自动判断，与旧默认行为一致），想限定场景才键入 `/mode` 在面板里钉住（二级清单 = 自动 + 五种场景，`aiHub/ModePicker.tsx` 胶囊已删），钉住优先于轨默认，解除钉住回到轨默认；「设置 → 天玑设置 → 权限与审批」的任务模式下拉同样只有 自动 + 五种场景，后端按 `agent_tools::mode_allows` 收窄工具子集（读、写文件、计划在任何模式都保留，只收窄命令 / 系统 / 网页；doc/data 额外允许 `run_command` 走 Ask）；会话 `AiHubTurn.blocks` 持久化 `tool_use`/`tool_result` 供多轮透传，旁证 JSONL 在 `%APPDATA%\...\agent-sessions\`；输入框的 `/` 是**唯一**的输入面板（内置 `/clear`、`/plan`、`/mode`，外加项目技能 `/skill:name` 与原有片段——`SnippetPicker` 已下线，片段作为面板里的一个分组）；`@` 是工作区文件补全（`harness_list_files`，最多 200 条），选中的文件直接变成附件 chip（与「附加文件」共用 `attachments` 的限额与删除逻辑，不再有独立的后端 refs 通道）。
- **明确不做**：多平台（仅 Windows）、插件浏览器深度开发。
- 平台：仅 Windows 10/11
- 命名：产品叫 **AI Workbench**，里面的 AI 助手 2026-10-23 由「智枢」改名 **天玑**（中文文案、文档、错误提示统一用「天玑」；英文侧仍是 `AI Hub`）。代码标识不变：窗口标签 `ai-hub` / `ai-hub-bubble`、路由 `#/ai-hub`、目录 `src/components/aiHub/`、设置键 `aiHub*`、事件 `agent-*`。旧文档、旧 commit 里出现的「智枢」指的就是天玑。
- 标识：`com.ai-workbench.app`，核对版本 `0.2.57`（实际版本以 `package.json` 为准）
- 用户数据：`%APPDATA%\com.ai-workbench.app\ai-workbench.db`（SQLite；`ai_models.api_key` 落库用 Windows DPAPI `enc:v1:` 前缀，导出 JSON 仍为明文并有警告；勿打包进安装包）
- **提示词库独立路由**：「提示词库」从模型广场第三 Tab 移到「AI 工作台」分组，默认紧随模型广场。唯一结构在 `src/lib/navStructure.tsx`；`snippets` 是独立路由，`App.tsx` 直接渲染 `SnippetsManager`，旧 `ai-prompt` 重定向到它。模型广场仅保留「模型列表 / 模型对比」，旧 `workbench-models-page-view=prompts` 回落列表。提示词表、参数替换、天玑插入及排序数据沿用原实现。
- **2026-12-09 旧快捷应用启动器下线（覆盖下文历史记录）**：旧独立启动器页面、侧栏与菜单配置入口、收藏/分组状态和专属文案样式均已删除。旧 `app-launcher` 路由回落工具箱。`app_launcher_commands.rs` 是应用接入、天玑、配额安装检测和端口查杀的共用能力，不能整体删除；端口控件样式现为 `.ports-*`。`quick_app_launchers` 不再创建或读写，旧库数据保留。天玑只匹配本机已安装程序。
- **历史记录：2026-12-09 协同办公分组（现行分组见下节）**：`ai`（AI 工作台）按「Harness / 模型广场」排列；其后新增 `collaboration`（协同办公），默认按「快捷应用 / 工作待办 / 提示词库」排列。原协同办公应用接入页改名「快捷应用」，仍用 `desktop-apps` id、`desktopApps` 文案键与 `DesktopAppsPage.tsx`，未恢复旧 `app-launcher` 启动器。分组默认展开来自 `NAV_NODES.defaultOpen`；已有组序里缺少的新默认组按默认相邻关系插入。
- **历史记录（现行分组见下节）**：旧侧栏分组为AI 工作台（Harness/协同办公/工作待办（单一清单 + 日期筛选，组件在 `src/components/workTodo/`；独立日程/看板已移除）/模型广场（含提示词 Tab）/快捷应用；顺序只由 `App.tsx` 的 `NAV_NODES` 决定，2026-10-21 把 `desktop-apps` 上移到 Harness 之后（同一轮由「桌面应用」改名「协同办公」，接管本机应用窗口并嵌入，文案走 `navigation.json` + `desktopApps.json`，id 与路由 `#/desktop-apps` 未变；2026-11-07 起页面支持可取消启动等待、白话错误卡、应用库统一搜索流、多槽位单屏/并排布局，内置应用只剩 DeepSeek Harness——切换交接走 `DesktopAppsPage.tsx` 的 pendingHostedHides 确定性交接与 `lastActiveHostedRef` 孤儿守卫，show 一律走 `enqueueShow`，嵌入修复 `stray_frame_ok`/`is_helper_class` 勿回退），并把 `app-launcher` 从系统工具移进来放在末尾（id、路由、`.devtools-tool` 尺寸来源都没变）；2026-10-22 模型广场（历经「模型配置」→「模型管理」→「模型广场」，labelKey `modelConfig` 未变；页面 Tab 为「模型列表 / 模型对比 / 提示词」（提示词原独立侧栏项，已并入），数量徽标移到列表 Tab 上、页面大标题移除）先是移到工作暂存之后，短暂移进账号资产分组后又移回 AI 工作台，最终顺序在工作待办之后、快捷应用之前；页内含场景模型绑定、本机 Ollama/LM Studio 探测；天玑另有 Profile（内置 + 自定义 systemRole / temperature，存 `settings.aiHubProfiles`；2026-10-25 起选择与编辑都在「设置 → 天玑设置 → 交互权限」，不再占输入框那一排胶囊）/ 轻附件（选择器给真实文件名，也能从资源管理器拖进来，2026-10-26 起还能在输入框 Ctrl+V 粘贴文件——资源管理器「复制」只带 `CF_HDROP`，Chromium 给的 `File` 没有路径，所以走 `read_clipboard_files`（PowerShell 读 `Clipboard.GetFileDropList`）拿路径再复用拖放那条管线；纯文本粘贴仍是默认行为；文本附件超 8000 字符会明示；图片（png/jpg/webp/gif，≤3MB）同样能当附件——`read_image_file` 读成 base64 后以 `image` 块随消息发出（`harness.ts` 的 `buildUserMessage(text, images)`，协议层 `agent_protocol` 翻成 Anthropic `image` / OpenAI `image_url`），只在标了「支持看图」的模型上允许，粘贴 / 拖放 / 选择器三条入口共用 `attachDroppedFiles` 那一套判断；图片不吃 8000 字符预算，只占 3 个附件名额）/ `/` 提示词（焦点留在输入框、打字即过滤 + `↑↓` 选择），用量台账在设置页（天玑的「下一步提示词」预测可用 `settings.aiHubSuggest` 关掉）；**提示词优化独立页与天玑「优化提示词」入口已整体删除**（`PromptOptimizer` / `OptimizeBar` / `promptOptimize.ts` / `prompt.css` 不再保留）→ 账号资产（Cursor/账号配额；WorkBuddy 页 2026-10-22 已整体删除（页面壳 `WorkBuddyManager.tsx`/`.css` 与仅被它引用的 `AccountPoolTable`/`CheckinPanel`/`ProtocolPanel`），`components/workbuddy/` 只剩账号配额页复用的 `ScanAddFlow`/`ManualAddModal`/`CredentialForm` + `WbModal.css`，`lib/workbuddy.ts` 与双语 `workbuddy.json` 保留；扫码加号、签到、自动签到设置都在账号配额页）→ 工程管理（Git 管理/环境变量）→ 网络管理（网页工具/内网穿透/Hosts 管理）→ 系统工具（工具箱 `devtools`，2026-10-21 快捷应用移走后只剩它一个）→ 设置。快捷应用页面根节点带 `.devtools-tool`，与工具箱页共用尺寸来源（当前默认结构见 `src/lib/navStructure.tsx`，文案以 `src/locales/*/navigation.json` 为准），页内只剩应用网格一个视图。**「端口查杀」已于 2026-10-21 从快捷应用页搬进工具箱**，是 `group.system` 分组下的第 10 个工具（`src/components/devtools/PortKillerTool.tsx`，后端 `port_commands.rs` 的 `find_port_listeners` / `kill_port_listeners`）——工具箱其余 9 个仍然是纯前端、零后端命令，它是唯一带命令的那个；天玑工具箱同样挂这份（主窗与天玑都包了 ConfirmDialogProvider）
- **常用站点-脚本（2026-10-23）**：预设模板体系升级——内置模板（`SCRIPT_PRESETS` 写死在 `PluginBrowser.tsx`，SkyWalking 大脚本来自 `scripts/skywalking-log-query.user.js` 经 `?raw` 注入，**v7.1.2 起液态玻璃质感浅色/深色双主题**）之外新增**用户自定义模板**：SQLite 表 `script_templates`（name/description/match_patterns/code，走 `db_load`/`db_save` 白名单），面板分组「内置模板 / 我的模板」，卡片点击=用模板新建、hover 操作组=分享（导出 JSON）/编辑/删除；脚本编辑弹窗底部「存为模板」一键把当前表单内容存成模板；`···` 菜单含模板导入/导出（JSON `kind: "ai-workbench-script-templates"`，按名称+代码判重合并）。头部操作区按**容器宽度渐进收纳**（`.plugin-header` 是 `container-type: inline-size` 容器，`.header-flat-btn[data-flat=…]` 由 `plugin-tabs.css` 的 `@container` 断点逐级放出：≥720 导入/导出、≥900 从网址导入/模板导入导出、≥1080 全部平铺并隐藏 `···`），**预设模板按钮常驻不收纳**

## 当前默认导航（0.2.57）

- AI 工作台：Harness → 模型广场 → 提示词库 → 能力中心 → IM 机器人；协同办公：工作待办 → 快捷应用 → 常用站点；工程管理：代码仓库 → 逆向工程；账号资产：账号配额 → Grok Build（代码标识及兼容数据仍使用 Cursor）。
- 系统工具：开发工具 → 运行环境 → 公网隧道 → Hosts 切换。
- 默认结构看 `src/lib/navStructure.tsx`。`navCustomize.ts` 的布局版本 1 迁移提示词库，版本 2 迁移环境变量和逆向工程，保留非旧默认归属的显式换组。迁移不要改路由 ID；设计和证据见 [启动与数据](docs/工作台基础/启动与数据.md)。

## IM BOT 平台更新（覆盖此前企微页面布局）

IM 页面现为 `ImBotPage.tsx` + `components/imBot/` 的账号、方案、运行三个入口，业务模型及 Zustand 在 `src/lib/im/`；SQLite `im_workspace` 为唯一配置源，旧 wecom*/weixin* 设置只作迁移来源。机器人独立准入与凭据，绑定共享能力方案。`im_runtime.rs` 将企微和微信文本适配到同一会话、引擎路由、审批和调度，禁止第一台 BOT 资源回退。IM 回答引擎可选天玑、DSH 或 Codex CLI。Codex 采用临时隔离线程和宿主动态工具，按四档权限和显式绑定提供代码、文档、文件操作、查询、外部资源和 IM 交互。企微和个人微信私聊支持图文、常见文档及附件回发，个人微信群聊仍不开放。Codex 禁用 CLI 原生执行，文件工具限工作区，文档可独立授权。只读档仅执行白名单内只读 Git 命令，编辑档的普通命令和后台进程需 IM 审批，审查档逐次人工审批，完全权限免审批但仍受宿主安全检查。历史及记忆按会话、方案和绑定版本、权限、资源及授权目录隔离。`im_config.rs` 按显式方案资源构造请求，`im_services.rs` 管技能消费与任务，管理写入归能力中心，`im_mcp.rs` 提供带本机授权的 MCP。`--im-mcp` / `--skywalking-mcp` 在 GUI 启动前处理；SkyWalking 查询统一走 Rust，旧 Node 副本已删除。迁移、能力登记与通道扩展见 `docs/im-bot-platform.md`。更改运行身份或配置接口先读该文档。

## 技术栈与目录

能力中心：`capability-center` 在 AI 工作台提示词库后，全局管理技能/连接器/MCP 服务/对外授权。管理写入走 `capability_commands.rs` 类型化单项 API，沿用原存储与 ID；加载不启动 BOT，保存仅更新受影响且实际运行的实例。`ImBotPage` 只剩账号/方案/运行，`NetExtensionPanel` 只保留天玑 MCP 使用摘要和跳转。文件技能保存必须携带内容指纹，MCP 检查只 handshake+list、关闭独立进程。消费端统一技能目录并尊重停用，见 `docs/capability-center.md`。

| 层 | 技术 |
|---|---|
| 前端 | React 18 + TypeScript 5.5 + Vite 5 |
| 后端 | Tauri v2 + Rust（rusqlite bundled） |
| 状态 | Zustand 5（业务数据→SQLite，settings→localStorage key `workbench-settings`） |
| i18n | i18next（`src/locales/zh-CN` / `en-US`） |
| 样式 | 纯 CSS（`src/styles/` 按域分片，`index.css` 汇总，`data-theme` 驱动） |

```
src/                  # React 前端
  App.tsx             # 主容器 + 侧栏导航（gitMounted/dshMounted 保活）
  main.tsx            # hash 路由：默认主窗 / #/ai-hub / #/ai-hub-bubble
  core/               # store.ts（全局状态）、types.ts、storage.ts、boot.ts、constants.ts
  components/         # 单文件单组件，页面级组件 + 各类 Modal
  lib/                # 业务工具（theme、browser、webTools、pluginHotkeys…）
  hooks/              # useTauriEvent、useInvokeError
src-tauri/src/        # Rust 后端
  lib.rs              # Tauri Builder + invoke_handler 注册 + setup（建表/迁移/托盘）
  *_commands.rs       # 按域拆分的 IPC 命令（git/report/ai/dsh/hosts/cursor/cloudflared/plugin/
                      # runtime/tool/db/cancellation/app_launcher/port/update/pet_pack…）；共 252 条注册（含 `read_document_file`：文档附件文本层、`ocr_image_file`：图片 OCR；2026-11-02 账号配额新增「自定义 / 中转站」：`custom_add_key` / `custom_quota_fetch`（`custom_quota.rs`，API Key + 接口地址，按 sub2api `/v1/usage` → OpenAI 兼容 `credit_grants` → `billing/subscription`+`usage` → new-api `/api/usage/token` → one-api `/api/user/self` → `/v1/models` 兜底的顺序探测余额接口，接口地址存 `quota_accounts.base_url`）；2026-10-28 企微排障：`wecom_log_tail` 通道日志尾 / `wecom_session_recent` 最近会话旁证）
                      # （计数口径：`generate_handler!` 列表里 `模块::命令,` 的行；含
                      # `workspace_fingerprint`（2026-10-23 M2：工作区新鲜度摘要，见 `agent_freshness.rs`）/
                      # `agent_undo`（2026-10-23 M4：撤销一整轮的写文件，见 `agent_undo.rs`）/
                      # `set_ai_hub_bubble_box`（2026-10-24 桌宠改造：桌宠窗尺寸运行时化，
                      # 见「架构约定 8」）/
                      # `pet_pack_commands` 五条（2026-10-24 自备形象：挑图 / 读图 / 落盘 / 读目录 / 清除，
                      # 素材只进应用数据目录，见「架构约定 8」④）/
                      # `detect_local_ai_endpoints` / `regenerate_test_report_ai_section` /
                      # `git_fetch_branch` / `git_publish_branch`（2026-10-22 批量建分支用：前者只推进
                      # 一个远端跟踪引用，后者在 origin 上建分支、不碰工作区）/
                      # `git_pending_commits`（2026-10-22 推送预览用：只读，列出这次推送会带走的提交
                      # 与每条改动的文件，对比范围三档由 `pending_commit_scope` 判定）；
                      # 原 `devtools_commands.rs` 随 HTTP 客户端一起删除，该文件已不存在）
  纯函数层             # git_merge.rs：合并 / 变基状态、冲突列表、diff3 分段与冲突解决命令（冲突只交给用户）；
 # change_report.rs：Git 报告的模块 / 层级 / 风险 / 缺测 / API 判定 +
                      # AI 分块与幻觉校验；report_commands.rs 里的提示词构造函数
                      # （requirement_block / output_rules / build_ai_*）——可单测、不含 IO；
                      # agent_policy.rs：天玑四档权限（tool_gate / action_kind / 工具列表 / 策略提示词 / 审查结论解析）；
                      # agent_stream.rs：代理回合 SSE 切行、流式 <think> 过滤、Anthropic SSE 折叠回非流式 body；
                      # agent_budget.rs：token 估算与三级裁剪（工具结果 → 最老轮次 → 系统提示），
                      # 桌面会话由 model_budget.rs 统一窗口/输出预算并经 agent_compaction.rs 压缩；其它入口沿用 fit_context；agent_freshness.rs：工作区指纹
                      # （git HEAD + status + dirty mtime；非 git 走封顶 3000 文件的 mtime/size 遍历）；
                      # agent_symbols.rs：`symbols` 启发式定义定位（关键字 + 名字，复用 agent_fs::walk）；
                      # agent_web.rs：`web_fetch`（https + 白名单三级 off/allowlist/open + 跳转逐跳重过白名单 + html 转文本）与可选 `web_search`（Brave/Tavily，需配置 key）；
                      # agent_lsp.rs：`lsp`（definition / references / diagnostics；TS+Rust stdio，不可用 → LSP_UNAVAILABLE）；
                      # agent_undo.rs：写文件前的逐字节快照与撤销（保留 20 轮 / 50MB，命令 `agent_undo`）；
                      # mcp.rs：MCP 客户端（stdio + 换行 JSON-RPC，一次调用一个进程，工具名 `mcp_<server>_<tool>`）；
                      # —— harness 层（2026-10-25 泛化） ——
                      # agent_protocol.rs：内容块消息协议（text / image / tool_use / tool_result），
                      #   前端镜像 `src/components/aiHub/harness.ts`；`agent_run` 新增 `messages` 入参，
                      #   旧的 `history + user` 仍可用（包成 Text 块走同一条路径）；
                      # agent_tools.rs：工具注册表（名字 / 分组 / 闸门类别 / 并发预取 / 是否算动作步），
                      #   `agent_policy` 的闸门表与 `agent.rs` 的 round_is_action、is_readonly_tool 都从它派生；
                      # agent_context.rs：上下文管道（项目文档 / 记忆 / 技能索引 / `/skill:name` 正文），
                      #   总 24k 字符上限，来源标注给前端；`@` 选中的文件走附件，不进这里；
                      # harness_config.rs：`.ai-workbench/`（项目内，可入库）与全局 `%APPDATA%\...\harness\` 的
                      #   发现与合并（项目优先、全局兜底），命令 `harness_config_load` / `harness_list_files`；
                      # agent_hooks.rs：PreToolUse / PostToolUse / Stop（只读权限不跑，Pre 非零退出即拒绝）；
                      # agent_memory.rs：`remember` 工具写入 memory.md（项目 / 全局，32KB / 200 条上限）；
                      # agent_docs.rs / agent_table.rs：docx / pdf 文本层（lopdf，无 OCR）、xlsx/xls（calamine）、
                      #   csv/tsv 读取；表格进内存 SQLite（表名 `t`），只允许单条 SELECT，最多 500 行；
                      # agent_session_log.rs：每轮 user/assistant/tool JSONL 旁证（`%APPDATA%\...\agent-sessions\`）；
                      # agent_fs.rs（路径范围 / 受保护路径 / 文件工具 / diff）、agent_proc.rs（cmd / PowerShell /
                      # 后台进程）、agent_sys.rs（系统与工具箱能力）、agent_computer.rs（截屏 / 键鼠）
  cursor/ tray/       # Cursor 多身份、系统托盘与天玑窗
  codebuddy/          # WorkBuddy 域：adapter.rs（上游协议全 JSON 化，端点不写死）+
                      # credential.rs（token/cookie 解析、JWT exp、掩码）
  wb_*.rs             # WorkBuddy Manager：wb_commands（账号池）/ wb_checkin（签到 + 调度 loop）/
                      # wb_capture（扫码登录窗 + 凭证回传）。反代网关/密钥/IP 管控已移除（2026-09-27）
docs/                 # CODE_WIKI.md（架构百科）、cloudflared.md、各计划文档
```

新后端命令必须同时改三处：命令实现文件 → `lib.rs` 的 `mod` + `invoke_handler` 注册 → 前端 `src/core/store/invocations.ts`（或直接 invoke 处）。

## 常用命令

```bash
npm install
npm run dev              # 仅前端 Vite（无桌面壳）
npm run tauri -- dev     # 完整桌面开发
npm run build            # tsc && vite build（本项目唯一的类型检查入口，无独立 lint）
npm run tauri -- build   # 发布构建（NSIS 安装包）
cargo test --manifest-path src-tauri/Cargo.toml   # Rust 后端单测
```

改完前端跑 `npm run build` 验证类型；改完 Rust 跑 `cargo test`（在 `src-tauri/` 下）。

`npm run build` 若报 `[vite:esbuild-transpile] remove C:\...\Temp\esbuild-xxx: Access is denied`，不是代码问题：本机（杀软 / 文件锁）不让 esbuild 删系统 Temp 里的临时文件。把临时目录指到工作区再跑即可（`.build-tmp/` 已存在且不入库）：

```powershell
$env:TEMP = (Resolve-Path .build-tmp).Path; $env:TMP = $env:TEMP; npm run build
```

## 主题与视觉风格

设计系统在 `src/styles/`：`tokens.css`（全部主题块与 token，**字面色值只该出现在这里**）、`theme-glass.css`（主题覆盖层，文件名沿用）、`base.css`（含 `body.resizing` 清单）、`layout.css`（标题栏/侧栏/全局滚动条）、`components.css` / `controls.css` / `modal.css` 等通用件，其余按页面一域一文件（`git-pages.css`、`ai-hub.css`、`devtools.css`…）。`index.css` 按原级联顺序 `@import` 全部分片，**同优先级规则靠源顺序决胜，调整 import 顺序等于改样式**；新页面加分片就追加在末尾。主题由 `html[data-theme]` 驱动，类型 `AppTheme = 'light' | 'dark' | 'system' | 'silver'`。默认 `light`；旧 `glass` / `ice` 归一为 `light`，不要再新增这两个主题选项。

| 主题 | 关键字 | 风格 |
|---|---|---|
| `light` | 默认浅色 · 白雾磨砂 | 白雾半透明背景 + slate 蓝 accent `#356a9e` |
| `dark` | 深色 | 深底高对比 |
| `silver` | 冷银玻璃 | 深底 + 冷银 accent `#B8C0CC` + 径向渐变光斑 |
| `system` | 跟随系统 | 移除 `data-theme` 属性 |

**Token 约定**（新增颜色/间距一律用 token，禁止散落硬编码色值）：

- 品牌：`--accent` / `--accent-strong` / `--accent-dim` / `--accent-border` / `--on-accent`
- 语义色（略降饱和）：`--green` / `--red` / `--yellow` 及对应 `*-dim` / `*-border`；需要别的透明度用 `color-mix(in srgb, var(--red) 14%, transparent)`，不要写 rgba 字面量
- 叠加层：`--overlay-1..4`（hover / 分隔 / 选中等叠在表面上的浅层，深色主题是白、浅色主题是墨蓝，约 3% / 5% / 8% / 12%）；需要自定透明度的阴影写 `rgba(var(--ink-rgb), a)`
- 背景层级：`--bg-0`（常为 transparent）/ `--bg-1` / `--bg-2` / `--bg-3` / `--bg-hover` / `--input-bg`
- 文字四级：`--text-0`（主）/ `--text-1` / `--text-2` / `--text-3`（最弱）
- 边框：`--border` / `--border-subtle`；圆角 `--radius-sm|md|lg|xl|full`；间距 `--space-1..8`
- 阴影：`--shadow-xs|sm|md|lg`、`--card-shadow`、`--surface-highlight`（卡片 / 次要按钮的 1px 顶边内高光，与投影用逗号叠加）、`--chrome-bg` / `--chrome-line`（标题栏/侧栏 chrome，**每个主题块都要定义**，漏了会回退到浅色的半透明白）
- 圆角刻度 sm 5 / md 8（控件）/ lg 12（卡片）/ xl 16（弹框）/ full（胶囊）；只有 1–2px 的细节圆角可以写 px
- 有意写死的颜色（Windows 关闭键红 `#e81123`、DEV 徽标琥珀、厂商品牌色、原生 `select option` 实底）就地注释原因；`npm run check:css`（`scripts/check-css-tokens.mjs`）会拦 `transition: all`、写死的蓝色、刻度内的 px 圆角、未定义变量和多余的 `var(--x, 回退)`，行尾 `/* token-ok: 原因 */` 可豁免。它不挂在 `build` 上，改样式后手动跑

**视觉语言**：极轻阴影、发丝边框、`Inter`（正文，`--font-sans`，基础字号 12.5px，`tabular-nums`）+ `JetBrains Mono`（代码 `--font-mono`）；图标统一 `lucide-react`。主题差异从 `tokens.css` 与 `theme-glass.css` 的现行规则查起，不沿用旧玻璃/冰蓝选择器。

**主题应用**：`src/lib/theme.ts` 的 `applyDocumentTheme()` 写 `data-theme`；`system` 时移除属性。多窗口（天玑）通过 localStorage `workbench-settings` + `app-theme-changed` 事件同步。新主题色必须在 `tokens.css` 各主题块补齐全部 token，不能只改一处。

**Logo**：母版 `docs/brand/logo-silver.png`（冷银）/ `logo-ice.png`（冰蓝）；打包图标 `src-tauri/icons/`；侧栏 `src/assets/logo-silver.png`。

## 项目规范

### 代码组织

- **组件**：`src/components/` 单文件单组件（PascalCase `.tsx`）；页面级组件与 Modal 平铺；弹窗外壳统一用 `ModalTitleRow`（Esc/关闭/busy 规则）+ 确认框走 `ConfirmModal` 的 `useConfirm` / `useConfirmChoice`（不要手写 `window.confirm`）。
- **状态**：通用白名单业务表经 Zustand `store.ts` → `storage.ts` 持久化，整表事务不能当单项补丁。能力中心、IM 与逆向工程使用各自的类型化 IPC。UI 设置以 localStorage 的 `workbench-settings` 为主，SQLite `app_settings` 为恢复副本。乐观更新用 `optimisticUpdate`，通用 invoke 封装用 `tauriInvoke` / `withTable`。
- **下拉选择统一**：单选使用 `src/components/Select.tsx`（`value` + `onValueChange`，支持原有 `option` / `optgroup` JSX、数字/空值/禁用项），不再新增原生 `<select>`；长列表与分组列表自动提供搜索。复杂带提示/图标/徽标的单选使用共享 `GroupedSelect`，多选使用 `MultiSelectDropdown`，浮层样式集中 `src/styles/select.css`。弹窗内浮层走 portal，保留焦点与键盘操作；全局快捷键将 `.mp-trigger` / `.mp-menu` 视为输入控件。
- **IPC 透传**：前端调用优先经 `src/core/store/invocations.ts`（薄封装），不要在组件里散落裸 `invoke` 字符串重复定义。
- **Rust**：按域拆 `*_commands.rs`；注册三件套缺一不可（实现 → `lib.rs` `mod` + `invoke_handler` → 前端 invocations）。错误结构化用 `config.rs` 的 `ErrorCode` / `WorkbenchError`。
- **命名**：TS camelCase / 接口 PascalCase；Rust snake_case；DB 列 snake_case；Tauri 命令 snake_case 动词开头（`git_commit`、`run_test`）；事件 kebab-case（`generate-text-chunk`、`test-run-output`）。

### 交互与 UX

- 天玑/托盘/全局快捷键等多窗口行为以 `交接文档.md`「天玑窗要点」为准，不信任窗口缓存可见性。
- 长任务必须可取消（`CancelGuard`）并有实时进度事件；报告侧是 `test-report-collect-progress`（多仓采集）与 `test-report-ai-progress`（AI 分块）。
- **任何「Enter 即执行」的输入框，先挡输入法组合**：`if (e.nativeEvent.isComposing || e.keyCode === 229) return;`——否则拼音选词的回车会把半截内容发送或提交。已覆盖天玑提问框、片段搜索、历史重命名、参数填充。
- 危险操作（删账号、覆盖 Hosts、批量推拉）必须二次确认并给出影响范围列表。
- **设置页是「左栏分类 + 右栏卡片」**：`Settings.tsx` 的 `SETTINGS_TABS` 定义常规设置、菜单配置、天玑设置、用量统计、关于版本。窄窗下分类导航横排。卡片使用 `hidden={tab !== id}` 保持挂载。新增设置项放入对应分类，使用 `.setting-item` 包住一行控件及其说明，卡内分组用 `.settings-group`。菜单配置通过 `.settings-pane` 托管 `MenuManager`，由组件提供工具条与分组卡。桌宠的开关、形象、导入素材、大小和安静模式位于「常规设置 → 桌面宠物」。IM 机器人位于主侧栏「智能互联」。
- **天玑设置入口**：主窗口「设置 → 天玑设置」与天玑标题栏「历史」旁的齿轮共用 `#settings/tianji`。`App.tsx` 兼容旧 `#tianji-assistant` 路由，`applyNavCustomization` 会忽略保存的旧侧栏项。`TianjiAssistantPage` 的四个页签为交互权限、助手能力、预算兼容、联网扩展。快捷键、角色档位、写入审批和记住的审批在交互权限。并发读取、自动重试、跳过 `.gitignore` 和只读子代理在助手能力。上下文预算、工具结果上限和 Anthropic 流式兼容在预算兼容。网页抓取、MCP 服务和天玑 API 在联网扩展。首次进入时挂载面板，切换设置分类或内部页签时保留表单草稿，离开整个设置页后卸载。天玑 API 状态仅在对应页签可见时轮询。`AiHubApp` 将 `AppSettings` 中的能力与预算设置映射到 `AgentRunRequest`。
- 空态、加载态、错误态要区分（如 Git 提交页区分「筛选内无改动」vs「真正无改动」）。
- **IM 机器人页（`ImBotPage.tsx` → 企微 `WecomSettingsCard.tsx`）按「一个一级 Tab = 一种性质」组织**：通道=连接（凭据/扫码/业务 API）、回答设置=AI 行为（引擎与模型/回答与上下文/证据源三个二级页签）、访问策略=准入（会话准入：私聊/群聊/配对，无二级页签）、运行诊断=排障（页顶连通检查清单 + 诊断查询 + 日志）。2026-11-06 按此归堆：引擎视图卡片顺序为「引擎与模型 → 权限档位（渠道权限 + 全局活动回合上限）→ 工作区与文档」，会话与共享任务说明在「回答与上下文」尾部；一级 Tab 摘要行展示关键状态（访问策略有待审批时 `is-pending` 黄色高亮）。往企微页加设置项先按性质挑归属，别把连接、行为、权限、排障混进同一个 Tab。
- **企微入站图片是否内联给模型，按模型三态 `visionMode` 现算**：`wecom_orchestrator` 的 `WecomAgentConfig::accepts_images` → `model_capability::effective_vision`，手动「文本」严格不发图、手动「看图」强制内联、`auto`/缺省才用模型名与厂商规则库兜底（`Unknown` 保守判否）。不要退回只看模型配置里的 `vision` 布尔值——它可能停在 false，正是「DSH 档能看图、天玑档只收到一行落盘路径」的根因；单图超过 4MB（`wecom_media::MAX_INLINE_IMAGE_BYTES`）不内联，回一条压缩提示。图片判定与模型名会写进 `wecom_log` 的 `media-in` 便于排障。
- **企微天玑档的模型 / 思考强度按机器人独立保存**：模型下拉来自本地 `ai_models`（存 `AIModelConfig.id`，空 = 跟随场景模型 `aiHub` 的回落链），思考强度三档 `low/medium/high`。后端 `AgentRunRequest.thinking` 只对 Anthropic（`thinking.budget_tokens` 1024/2048/4096，并把 `max_tokens` 抬到 budget+1024）与 OpenAI 官方 o1/o3/o4/gpt-5（`reasoning_effort`，同时去掉 `temperature`）生效，其余线路由 `model_capability::thinking_kind` 判否后静默忽略（前端 `modelThinking.ts` 同口径置灰下拉）。Anthropic 的 thinking 块在流式折叠里必须连同 `signature` 原样回放（`agent_stream.rs` 的 thoughts/signatures），否则多轮工具调用会被 400。
- 文案中文为主、通过 i18n 双语；数字/代码/路径用等宽字体展示。

### 质量门槛

- **逆向工程独立质检按项目开关执行**：开启时通过后才交付；关闭时跳过模型质检并记录「已跳过」，不阻止手动、定时运行或按项目配置自动交付。固定源码、宿主覆盖核验、文档快照、Git 提交边界与外部编辑检查始终生效。

- 前端：`npm run build`（tsc）零错误；无独立 ESLint 配置。改了 CSS 再跑 `npm run check:css`。
- 后端：`cargo test`（单测内联 `#[cfg(test)] mod tests`，纯函数层优先覆盖解析/判定逻辑）。
- 新增带 `backdrop-filter` 的 UI：同步加入 `body.resizing` 关闭清单。
- 提交信息风格：`feat:` / `fix:` / `refactor:` + 中文简述（见 `git log`）。

## 架构约定

1. **IPC 读写表只走 `db_load` / `db_save`**（Rust 侧表白名单，整表全量写）。Git 报告**本体不落库**：采集结果只存在 `report_commands.rs` 的进程内缓存（`REPORT_CACHE`，上限 16 条 FIFO），AI 步骤靠 `reportId` 取回同一份数据。唯一持久化的是 **AI 结论历史**（`report_history.rs` 的 `report_ai_history`，上限 50 条 FIFO）。这个区分是有意的：报告是可重算的投影，AI 结论要花一次模型往返，删了就得重跑。
2. **Schema 迁移**：`CREATE TABLE IF NOT EXISTS` 不会给已有库加列；加列必须走 `pragma_table_info` 判存在再 `ALTER`，或 `lib.rs` setup 里的幂等 `ALTER TABLE` 行。
3. **命名映射**：TypeScript 用 camelCase，SQLite 用 snake_case，`storage.ts` 负责双向转换。
4. **三层分层（报告类模块）**：纯函数（serde/标准库，`change_report.rs`）→ 命令层（tauri、起 git 进程、发事件，`report_commands.rs`）。新逻辑优先落在纯函数层以便 `cargo test`。
5. **AI 提示词格式只有一份实现**：section 列表与逐行格式由 `report_commands::output_rules()` 生成，前端 `src/lib/reportAi.ts` 的 `parseAiLine()` 负责解析回来——改用例行格式必须同时改这两处（后端单测 `output_rules_only_add_the_coverage_section_with_an_ask` 钉住了契约）。
6. **取消机制**：AI 流式（天玑）用 `request_id`，报告 AI 用 `reportId` 作 token，共用 `CancelGuard`（`cancellation.rs`）。
7. **页面保活**：Git / DSH 面板用 `gitMounted` / `dshMounted` + `.page-panel.is-active`，切走隐藏不卸载。
8. **桌宠（`ai-hub-bubble`）五条事实**：① 情绪状态机 `PetMood`（`lib/petSkins.ts`）只有七个值，改名要三处一起改——`lib/petBrain.ts` 的事件映射表、`components/aiHub/PetStage.tsx` 的 FX 层、`styles/ai-hub-bubble.css` 的 `mood-*` 规则。② 桌宠窗尺寸是**运行时值**（`settings.aiHubPetSize`，96/112/128/160；builder 用区间 `BUBBLE_BOX_MIN..MAX_W/MAX_H` 而不是钉死 min==max，否则 `set_size` 会被夹回原形），改尺寸与「就地菜单」撑高都走 `set_ai_hub_bubble_box`，**底边中心锚定**（`bottom_center_anchor`，高只往头顶长），前端 mount 时必须按「位置 → 尺寸 → `ai_hub_bubble_ready`」的顺序调用，否则非默认档位第一帧会跳。③ 桌宠不接自己的后端通道：`app.emit` 是广播，它直接 `listen` `agent-step / agent-plan / agent-approval / generate-text-*` 演状态；形象 / 尺寸 / 安静模式由主窗设置页经 `ai-hub-pet-changed` 事件通知（另一个 webview 的 store 不会自动刷新），广播 payload 里的 `packRev` 变了它才去重读素材目录。④ **三种皮肤与素材来源**：`PetSkinId` = `panda`（默认）/ `orb`（水晶圆盘）/ `custom`（自备包）；默认 `panda`（存档 id）画面是原创 PNG「熊猫娘」（`PandaGirlPet` + `pet-panda-girl.css`，素材 `src/assets/pets/panda-girl/`，好感分档话术与 wake/shy/mutter 拟人互动，素材不搬 dsh-pet）；`custom` 走位图/视频；`orb` 为圆盘。2026-10-25 自绘矢量机甲（`artisan`，`MechaPet.tsx` + `pet-mecha.css`）整体下线，旧存档经 `SKIN_ALIAS` 落到 `custom`，空包再回落熊猫。**自备包与历史参考位图仍在 `src/assets/pets/<名字>/`；默认小肥鱼不再播 PNG 翻页**：唯一姿势 PNG + `timeline.json`（`{"fps":12,"clips":{"情绪":[["姿势文件",连续格数],…]}}`，由一次性生成脚本产出：脚本不进仓库、产物进仓库）。`PetStage` 是定频轮播，所以「同一张图连续占几格」就是停顿——节奏全在这张表里，运行时不加新概念（`lib/petSkins.ts` 的 `builtInSkin()` 负责展开，两个形象共用这条装配）。**别把每个姿势钉成一格**：那样眨眼和敲键盘同速，看着呆；idle 要 6s 一轮、眨眼约 3s 一次才自然。作画网格定 128 是因为它必须 ≥ 最大显示尺寸（160 档图片是 0.82×160≈131 CSS px）——64 网格在那儿要被放大两倍，发丝描边就糊成方块。角色四周留 8 格空白，否则耳朵顶到窗口边、和定位在 `top:10~12%` 的情绪特效（zzz、思考点）打架。**custom** 走 `%APPDATA%\com.ai-workbench.app\pets\custom\<情绪>[-序号].png|webm`（文件名前缀即情绪、缺的情绪退回 idle），导入走 `pet_pack_commands.rs` 五条命令 + `lib/petPack.ts` 归一化管线：抠背景（四角主色，容差外一圈按混色反解回前景本色，否则角色外会套一圈背景毛边）→ 裁到紧包围盒 → **全部塞进同一边长的正方形、脚贴底、水平居中**（缩放比不一致角色就忽大忽小，基线不一致切情绪就跳位）；**自备包是空的时 `petSkin("custom")` 回落到内置熊猫**，而不是给一扇看不见的窗。曾经内置过的 GIF（皮卡丘/机甲等）与自绘矢量形象（麻薯/超级玛丽）都已下线。**红线只针对第三方美术**：`src/assets/` 不收来路不明的角色——2026-10-24 实测调研：颜值能打的开源桌宠几乎都不可随包分发（`PC2005-cloud/dsh-pet` 代码 MIT 但素材写明「禁止商用」且角色是 CC BY-NC-SA，`WindowPet` 内置角色是原神/宝可梦盗图，`VPet`/`BongoCat`/`Taromati2`/Sprout Lands 非商用或需另行授权），与本仓库 MIT 冲突；CC0 素材（`luizmelo/pet-cat-pack`、`styloo/dog2d`、Kenney）虽然可商用，但要走浏览器会话才能从 itch.io 取。**本仓库自己生成的原创帧不受此限**（熊猫就是这么来的）。**但「借题材」不等于「抄设计」**：2026-10-24 有人要求照《王者荣耀》鲁班七号「电玩小子」皮肤做桌宠，那是复刻受保护的角色设计（发型、帽徽、服装色块分布、机甲纹样），已拒绝；改成只做「爱打电玩的小工匠」这个类型 —— 侧戴棒球帽、头戴耳机、蓝夹克配紫袖、别扳手、跟一台小无人机，配色与版型自己定。换别人的形象仍走导入，素材许可由导入者承担。**2026-10-25 的两次教训**：① 想「让腿露出来」只该动 `BODY` 的高度与 `FOOT` 的横移（身体上收 3px、脚各外移 2px），整只重画会立刻丢掉原来的辨识度（第一版这么干被打回）；② `waiting` 段加了「烧香」彩蛋（手捧三炷香、低头闭眼、青烟半透明），**香杆必须画在描边之后**——1px 的木色杆要是也走 `outline()`，三根会连成一片黑栅栏，而且要把杆色从黑改成木色 `wd` 才能和黑爪子分开。⑤ **眨眼与视线都不在节拍表里（2026-10-25）**：`idle` 现在只循环呼吸与歪头，眨眼是 `PetStage` 用随机计时器（2.4~7.4 秒、16% 双眨、68ms 一格）插播的独立片段（`timeline.json` 的 `blink`，由 `builtInSkin()` 展开成 `PetSkinDef.blink`）——**别再把它钉回 idle**，定频轮播里钉着就等于「每 5.5 秒按同一个拍子眨一次睛」，这正是它呆板的根。视线由 `tray/gaze.rs` 每 70ms 读一次 `GetCursorPos`（只在桌宠窗可见、方向变了才发，`emit_to` 到 `ai-hub-bubble`，payload 是 -1..1 的归一化方向，事件名两边都叫 `ai-hub-pet-gaze` / `PET_GAZE_EVENT`），前端 `applyGaze()` 只写 CSS 变量、不产生 React 渲染：`--qa-gaze-x/y` 走图像层的独立 `translate` 属性（110ms，快，像眼球先扫过去），`--qa-tilt-x/y` 走 `.qa-pet` 的 3D 转向（420ms，慢，像重心跟上）——两档缓动必须分开，同速同幅就成了整张贴纸在平移。指针真在窗里时以窗内局部坐标为准（`hoverRef`），离开后才吃全局方向；`prefers-reduced-motion` 与 `mood-sleepy` 下位移都关掉。⑥ **2026-10-26 交互重修（四条别踩回去）**：**多显示器**——`clamp_bubble_position` / `set_bubble_box` / `reveal` / `ready` 统一走 `monitor_for_box`（按**窗口中心**用 `app.monitor_from_point` 选屏，纯函数 `clamp_to_work_area` 有单测；`default_bubble_position` 仍用主屏，它只是"首次出现"的默认值），旧代码钉死 `primary_monitor` 会把副屏上的桌宠每次松手都拉回主屏；**拖拽别再调 `startDragging()`**——tao 是 `ReleaseCapture + PostMessageW(WM_NCLBUTTONDOWN)` 进系统移动循环，webview 收不到 `pointerup`，`endPointer` 不执行、`phase` 永远停在 `dragging`（不吸附、不落地、立绘一直"被拎着"）；现在是 JS 拖动：`screenX/screenY` 差值 × `scaleFactor` 得物理坐标、rAF 合并 `setPosition`、松手拿最后一帧目标坐标 `snapAndPersist`；**点击穿透**——`set_ai_hub_bubble_box` 多一个 `hit: [x,y,w,h]`（逻辑 px，`w = 0` 表示整窗，菜单打开时下发整窗），`tray/gaze.rs` 在同一 70ms 节拍里做命中测试并翻转 `set_ignore_cursor_events`（左键按住期间强制不穿透，否则拖到一半会丢事件），翻转时 `emit_to` 一条 `ai-hub-pet-hot`（`{ hot, x, y }`，`x/y` 是矩形内归一化坐标）；前端用 `.is-hot` 与 `:hover` 取并集（穿透期间收不到 `pointerenter/leave`，单靠 `:hover` 会一直卡着）；**手势语义**——单击只互动（头 / 身 / 裙边三分区），**双击打开天玑**（窗口在挂载时问 `system_double_click_ms`，即系统 `GetDoubleClickTime`，读不到才用兜底 500ms；别写死一个数），换形象只在右键菜单（手快连点两下就换装太突兀）；菜单顺序固定为 显示主窗口 → 打开天玑 → 换形象 → 安静 → 隐藏 → 设置（设置压最后）；托盘菜单有「显示/隐藏桌宠」，它只 `emit("ai-hub-pet-toggle")`，状态与位置由主窗 settings 处理（桌宠被 park 到屏外后这是唯一的叫回入口）；首次运行说一次 `petFirstHint`（`settings.aiHubPetHintShown`，安静模式不说也不记）；连戳害羞在裙边（`TAIL_SHY_*`），`bubbleTip` 与设置页 `bubbleHint` 两处文案必须跟行为一致。

## 样式硬约定（窗口 resize 性能）

主窗无边框 + 自定义标题栏，resize 时整篇 CSS 重栅格化：

- **禁止 `transition: all`**，禁止把布局属性（width/padding/margin/font-size/gap…）放进 transition。只用 `--transition-colors-fast` / `--transition-colors`（仅 color/border/shadow/opacity/transform）。
- 唯一例外：`.sidebar` 折叠宽度、`.dsh-progress-fill`；`App.tsx` resize 期间给 `body` 加 `.resizing` 临时关闭。
- **新增带 `backdrop-filter` 的界面必须加进 `src/styles/base.css` 的 `body.resizing :is(...)` 清单**。
- 拖拽区用 `data-tauri-drag-region`（不是 Electron 的 `-webkit-app-region`）。

## 页面尺寸与自适应约定（大小窗口都要好看）

- **页面内容宽度只有一个来源**：`tokens.css` 的 `:root { --page-max-width: 1440px }`，由 `.page-scrollable`（≥1400 视口的宽屏块）、`.snippets-page`、`.drafts-page`、`.runtime-page`、`.models-container`、`.git-manager-column`、工具页 `.devtools-tool`、常用站点页 `.plugin-browser` 共同引用。**新页面不要再写自己的 `max-width` 常量**（历史上 960 / 1080 / 1440 三套并存，导致各页占比忽高忽低）。**只有 `.page-scrollable` 自带居中**（`responsive.css` 在 ≥1400 给它 `margin: auto`）；像常用站点页那样列表自己滚动、直接挂在 `.page-in` 下的整页，必须自己补 `margin-inline: auto`，否则宽窗口下 1440 的内容贴左、右边空一整条（2026-10-21 修的就是这个）。卡片网格已定：快捷应用 260 / 提示词与工作待办 320 / 模型广场与环境变量 340。
- **弹框宽度只有三档**：`tokens.css` 的 `--modal-sm`（400，默认 `.modal` / 确认框）/ `--modal-md`（560）/ `--modal-lg`（640，`92vw` / `88vh`）。在 `modal.css` 用语义类挂档（如 `.models-modal` → lg、`.drafts-modal` → md）；也可显式加 `.modal-md` / `.modal-lg`。快捷应用 `.modal-card` / `.modal-card-wide` 对齐 sm / lg。**域样式不要再写独立 px 宽度。**
- **卡片列表用 `repeat(auto-fill, minmax(min(100%, <N>px), 1fr))`，不要用 `@media` 切 `1fr 1fr`**。已定：快捷应用 260 / 提示词与工作待办 320 / 模型广场与环境变量 340。断点写死列数在宽屏下会把卡片拉到 700px 高、内容飘在顶部。
- **输入/输出区靠 flex 长高填满窗口**：`.dt-content` 是 flex 列，工具根节点 `flex: 1 0 auto`（长高但不低于自然高，内容多时页面照常滚动），主区 `flex: 1 1 auto; min-height: <原 px>`；原来的 `max-height: 280/340/360/420px`、`60vh` 等死上限改成 `min-height` 地板。有意不填满的只有：时间戳（单行 input）、HTTP 参数/请求头表格——撑开只会得到空盒子。
- **textarea 高度交给容器，统一 `resize: none`**（只删声明会让浏览器回退成 `resize: both`，反而能横向拖）。
- **吸顶工具条**：`position: sticky; top: 0; z-index` 之外，滚动宿主必须 `padding-top: 0`（间距改由吸顶元素 `margin-top` 提供），否则内容会从宿主那圈上内边距里露在吸顶条上方。磨砂表面用 `--chrome-bg` + `blur(20px) saturate(1.08)`（与侧栏同配方），不要 `color-mix(--bg-1 …, transparent)`——`--bg-1` 在磨砂主题下本身就只有 3.5%~4.5% alpha，二次稀释等于没有底色。
- 布局改动落点：验证别只信截图——内嵌浏览器视口只有 ~590 CSS px（dpr=2），量宽度用 `getBoundingClientRect()` / `scrollWidth` 反推，或注入临时 `<style>` 强制容器宽度；往 React 容器里手工 `appendChild` 假数据不可靠，组件状态刷新会把非它创建的节点抹掉。

## 发布红线

- **开发标识零泄漏**：`[DEV]` 标题/托盘前缀、前端 DEV 徽标必须是编译期常量（`cfg!(debug_assertions)` / `import.meta.env.DEV`），禁止改成运行时开关。
- **版本号三处一致**：`package.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`（`Cargo.toml` 最容易漏，决定 exe 文件属性版本）。
- `src-tauri/src/bin/` 内部诊断工具由 `dev-tools` feature 门控，默认不进安装包。
- 不把 `%APPDATA%\com.ai-workbench.app\` 用户数据打进安装包。
- **应用内升级依赖资产命名**：release 里的 NSIS 资产名必须以 `_x64-setup.exe` 结尾（`update_commands.rs` 的 `pick_setup_asset` 按此后缀匹配，MSI 认 `.msi`）。改名 = 升级弹窗静默退化成「去浏览器下载」，不会报错，务必发布前核对。仓库名同时写在 `src/lib/version.ts` 的 `APP_GITHUB_REPO` 与 `src-tauri/src/update_commands.rs` 的 `GITHUB_REPO`，改一处必须改两处。
- **Release 命名统一用纯 tag**：GitHub Release 的 `name` 字段必须与 tag 完全一致（如 `v0.2.38`），**不要**加 `AI Workbench ` 之类前缀——侧栏 Release 列表、Latest 徽标、`/releases/latest` API 返回都按这个名字渲染，加前缀会和 tag 列重复。tag 本身遵循 `vMAJOR.MINOR.PATCH` 不变。发版脚本若用 REST API，`POST /releases` 的 `name` 直接写 `v<version>`。

## 危险操作提示

- 改 Cursor 逻辑：`%APPDATA%\Cursor` 是单一数据源，删除/替换链接时**只摘链、不跟随递归删**；SQLite 同步必须保留原生类型（BLOB 误写会导致 Cursor 黑屏，已有 `repair_blob_typed_state` 兜底）。
- 天玑窗：**不能在命令线程建窗**（builder 挂住）；可见性统一走 `tray::bubble::vis::{really_visible, force_visible}`，不要信任 tao 缓存；前端隐藏走 `invoke("hide_ai_hub")`。
- Hosts 写入需管理员，走 `.tmp` + `ReplaceFileW` 原子替换，写前自动备份。
- Cloudflared token 不进命令行，写临时 YAML 用 `--config` 传路径。
- DSH 认证补丁会改本机 DeepSeek 安装文件（有 `.ai-workbench-backup` 备份与还原命令）。

## i18n 与文档

- UI 文案必须同时补 `src/locales/zh-CN/*.json` 与 `en-US/*.json`，按域分文件（如 `plugins.json`）。
- 改功能时同步更新 `README.md` / `交接文档.md` / `ROADMAP.md` 中对应描述（仓库有「文档与代码一致」约定）。

## 参考文档

| 文件 | 内容 |
|---|---|
| `README.md` | 产品功能、打包、隐私说明 |
| `docs/CODE_WIKI.md` | 架构、DB 表结构、IPC 命令清单（2026-09-30 已与代码核对：版本号、工具箱命令条数、目录树；仍可能有滞后，以代码为准） |
| `交接文档.md` | 历史状态、Cursor/天玑等踩坑记录（必读） |
| `ROADMAP.md` | 阶段规划 |
| `docs/cloudflared.md` | 公网隧道专题 |
