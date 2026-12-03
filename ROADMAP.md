# AI Workbench 路线图

> 产品定位（已确认）：**AI 驱动的开发工具箱**。以 **DeepSeek 本地服务** 为核心 AI 引擎，Git/Cursor 身份管理为基础能力，AI 模型配置与系统工具（Hosts / Cloudflare 等）为辅助。

---

## 产品愿景

一个本地优先的桌面 AI 助手，通过集成 DeepSeek 本地服务执行 AI 任务，支持多模型配置（提示词独立页已下线，天玑优化仍可用），并管理开发者的 Git/Cursor 多身份与本机隧道/Hosts 等上下文。所有数据留在本机。

---

## 功能分层

| 层级 | 功能 | 当前状态 | 处置 |
|---|---|---|---|
| **核心** | DeepSeek 本地服务（安装/启动/停止/iframe，侧栏保活） | ✅ 已实现 | 维护 |
| **核心** | 多模型配置 + 连接测试 | ✅ 已实现 | 维护 |
| **核心** | 提示词优化 | ⏸ 独立页已下线（代码保留）；天玑优化仍可用 | 暂缓 |
| **核心** | Cursor 管理（备份/恢复/切换） | ✅ 已实现 | 维护 |
| **基础** | WorkBuddy Manager（CodeBuddy 账号池 + 自动签到） | ✅ 已实现（上游协议待真机抓包校准） | 维护 |
| **基础** | Git 管理（工作区+多仓提交+身份快速条） | ✅ 已实现（持续打磨中） | 维护 |
| **基础** | 运行时切换 | ✅ 已实现 | 维护 |
| **辅助** | Hosts 管理 | ✅ 已实现 | 保留，低优先 |
| **辅助** | Cloudflare Tunnel（多隧道 / Token / config.yml） | ✅ 已实现 | 维护 |
| **辅助** | 插件浏览器 | ✅ 已实现 | 保留，低优先 |
| **待清理** | 遗留组件 / 死代码 / 未使用翻译 | ✅ 已处理 | 维护 |

### 明确不做

- ❌ 多平台支持（当前仅 Windows）
- ❌ 插件浏览器深度开发

AI 能力不再列为不做。天玑已是多模型流式对话，并带当前工作区内的工具代理（读、搜、写、命令）；写文件和执行命令必须在天玑里确认，路径跳出工作区即拒绝。后续的对话页、检索、桌面操控也可以做。

---

## 阶段规划

### 逆向工程可靠性（2026-11-06）

- 第一批：多仓采集不因 diff 截断漏掉后续仓，文件清单不再静默裁80条。
- 生成与质检直写原仓文档目录（写前限制 doc_dir）；清单超 24k 字符按仓/文件自动分批；预览只写不提交。正式轮校验原仓分支与脏状态后可提交/推送。
- 超时/断流/执行上限/提交推送失败不再误判成功或推进游标；推送失败保留精确SHA待推送，下次不重新生成。
- 第二批（2026-11-07）：文档任务保存独立天玑模型快照；来源仓按固定 SHA 建只读临时 worktree（仅采集，不写文档）。
- 质量自检可解析明确阻断项并默认停止提交；运行中可停止；历史拆分为 Git 提交、远端推送、群通知三列。
- 第三批（2026-11-07）：docgen 调度独立并发；定点失败当日补跑、cron 错过有限补跑、显示后端计算的下次时间；新增一次性全量建档（仅无游标来源仓）。
- 第四批（2026-11-07）：持久化代码—文档映射并注入生成提示词；模型须输出显式代码引用；历史显示质量阻断项数量。引用只代表可追溯事实，不推断调用关系或因果。
- 后续结构化质量 JSON、调用关系/影响分析、补跑次数上限与真实 DSH/通知端到端验收仍未实施。

### 阶段 1：文档对齐（P0）✅ 已完成

- [x] 重写 `README.md`：同步真实架构、功能列表、项目结构
- [x] 重写 `交接文档.md`：同步真实架构、完整 Rust 命令清单
- [x] 同步 `MISSION.md` 中的约束描述
- [x] 同步 `ROADMAP.md` 中的功能分层

### 阶段 2：死代码清理（P1）✅ 已完成

- [x] 移除 `AIModelConfigModal.tsx`（已合并到 AIAssistant）
- [x] 移除 `MarkdownContent.tsx`（未被任何组件引用）
- [x] 清理未使用的翻译命名空间键
- [x] 清理 `navigation.json` 中未使用的键
- [x] 移除未使用的依赖（`react-markdown`、`remark-gfm`）
- [x] 移除未使用的 Rust crate（`hex`、`futures`、reqwest `stream`）

### 阶段 3：体验优化（P1）✅ 已完成

- [x] 窗口缩放性能优化
- [x] 侧边栏导航结构优化
- [x] 默认落地 DeepSeek 页；System 组默认展开；取消 tab 强制 remount
- [x] Git 最近项目写入闭环
- [x] i18n 一致性：侧栏 + Git / 模型 / Cursor / DeepSeek 主流程
- [x] 设置页检查更新（打开 GitHub）
- [x] 开机自启已实现

### 阶段 4：安全与架构（P1–P2）✅ 已完成

- [x] SQLite IPC 改为 typed `db_load` / `db_save` 白名单
- [x] Cursor `account_id` 路径加固
- [x] 收敛未使用的 Cursor 对外 invoke 命令
- [x] DSH 认证补丁失败时 UI 提示

### 阶段 5：发布就绪（P2）✅ 已完成

- [x] 基础测试：git 邮箱校验、plugin 路径沙箱、cursor account_id、db 仓储
- [x] 构建产物清理：`dist/`、`target/` 已在 `.gitignore`
- [x] 版本号规划与安装包流程（README）
- [x] 设置页真实版本 + Releases 检查更新

### 阶段 6：系统工具增强（P1）✅ 已完成

- [x] Cloudflare：安装/选 exe、临时隧道、命名隧道（Token）
- [x] Cloudflare：config.yml 认证、多隧道并行、按隧道日志
- [x] Cloudflare：双栏布局与样式精修
- [x] 文档同步：README / 交接文档 / `docs/cloudflared.md`

### 阶段 7：Git / DeepSeek 体验（P1）✅ 已完成（2026-09）

- [x] Git 页保活 + 摘要 TTL / 并发限制
- [x] 工作区（`git_workspaces`）分组、扫描子仓、批量绑定身份
- [x] 提交页 `CommitChangelist`：多仓变更树、左右 diff 高亮、按块暂存、stash、修改上一次提交、最近说明、页头切分支、AI 生成说明
- [x] 工作区筛选联动当前仓；筛选漏检空态区分 + 自动扩筛选
- [x] DeepSeek 运行态顶栏贴合；侧栏保活避免 iframe 重刷；检测中文案去重
- [x] 提示词页下拉 Portal，避免小窗裁切
- [x] 文档同步：README / 交接文档 / ROADMAP / `docs/git-page-refactor-plan.md` 演进说明

### 阶段 8：AI 随手可及（P0）✅ 已完成

详见 [`docs/workbench-upgrade-plan.md`](docs/workbench-upgrade-plan.md)。

- [x] M1：系统托盘 + 关窗进托盘 + `Ctrl+Alt+K` 天玑窗 + 上下文芯片
- [x] M2：托盘运行态（DSH / 隧道）+ JSON 导出/导入
- [x] M3：精简片段库 + 天玑插入

---

### 阶段 9：Cursor 稳定性与工作区共享（P0–P1）✅ 已完成（2026-09）

- [x] 修复黑屏：共享状态同步把 `ItemTable` 值统一转 BLOB，导致 Cursor `JSON.parse` 失败（`GlassWorkbench startup failed`）
  - 同步改为保留原生 SQLite 类型；新增 `repair_blob_typed_state()` 把「文本型 BLOB」还原为 TEXT（启动迁移 + 启动前兜底）
- [x] 共享 Cursor 机器级数据：`globalStorage` 内的 `anysphere.*`、`conversation-search.db`、扩展存储跨账号共享（当时 `state.vscdb` 仍按账号独立；单一数据源改造后它也是共享的一份，登录态靠切换前归还快照隔离，见阶段 24）
- [x] 启动加固：直接 `Command::spawn`（去掉 `cmd /c start`，修复空格路径与窗口站隐患）
- [x] 删除安全：`remove_tree_removing_links` / `remove_path_for_link` 只摘链不跟随，避免误删默认 Cursor 数据
- [x] 性能：运行态探针 TTL 缓存（WMI 2.5s / tasklist 500ms）、退出整定 2.5s→800ms、前端聚焦仅在登录标记变化时写库
- [x] 可维护性：无主 profile 自动清理、`read_cursor_diagnostics` 诊断导出、账号搜索/排序、Cursor 页 i18n 收口

**成功标准**：切号不再黑屏；AI 工作区/会话在账号间可见；切换与聚焦无明显卡顿。

---

### 阶段 11：功能页完善（P1–P2）✅ 已完成（2026-09）

- [x] **模型配置**：批量删除（含默认模型警示）、Esc 关闭弹窗、名称重复校验、Max Tokens 校验、分组/折叠视图持久化、测试结果带时间戳、组头健康计数（失败 / 未测试，折叠后仍可见）与一键展开或折叠全部分组；分组视图改为**纵向面板 + 统一卡片网格**：扁平与分组共用 `auto-fill minmax(min(100%, 340px), 1fr)`；页面宽引 `--page-max-width`；提供商品牌图标 `public/ai-providers/`；卡片骨架「信息三行 + 底部操作条」，模型 ID / URL 超长省略，meta 行 `nowrap`
- [x] **提示词**（原片段库）：JSON 导出/导入（指纹去重）、克隆、名称重复校验与保存禁用态、场景标签、固定 4 行预览、双击/回车使用、Esc 关闭、空态区分；类型统一为 prompt
- [x] **Hosts**：写入系统前二次确认、编辑器脏状态标记 + 启用/注释行统计、另存为配置、`backup_hosts_now` 手动备份、配置名称重复校验
- [x] **内网穿透**：`open_in_browser` 公网 URL 浏览器打开（运行列表/绑定卡/临时隧道三处）、日志关键字过滤 + 自动滚动开关 + 复制/导出、绑定域名重复校验、删除运行中绑定警示
- [x] **天玑**：多轮追问（`generate_text_stream` 新增可选 `history`，最近 50 轮原文，超出后压缩成摘要）、重新生成、新对话、复制反馈、Esc 弹窗优先、参数弹窗 Enter 提交
- [x] **DeepSeek**：运行时浏览器打开（复用 `open_in_browser`）、自定义启动端口（localStorage 持久化）；空态内嵌「安装」按钮、可选进入页面自动启动、运行中每 8s 探测进程（外部关闭自动回落未启动态）
- [x] **Git 仓库页**：仓库搜索过滤、批量移除所选（仅移出列表）、分组折叠持久化

**新增 Rust 命令**：`backup_hosts_now`、`open_in_browser`；`GenerateTextStreamRequest.history`。

---

### 阶段 12：天玑入口修复与首发更新（P0）✅ 已完成（2026-09）

- [x] 修复「点击桌面悬浮球 / 托盘「天玑」/ `Ctrl+Alt+K` 全部无反应」
  - 根因：`ensure_ai_hub_window` 从命令线程调用 `WebviewWindowBuilder::build()` 后**永不返回**（HWND 已创建、builder 挂住），`toggle_ai_hub` 因此永远走不到 `show()`
  - 对策：启动后在**主线程预建**天玑窗（`prebuild_ai_hub_window` → `run_on_main_thread`，延迟 1.2s 不拖慢冷启动），toggle 只做显示/隐藏；窗口未就绪时只调度预建、不阻塞
- [x] 显示/隐藏不再信任 tao 的可见性缓存：改用 `IsWindowVisible` 读真实状态 + `SetWindowPos` 兜底（本机 `ShowWindow` 会被忽略，导致 tao 缓存与真实窗口失配，后续调用全部变 no-op）
- [x] 新增 `hide_ai_hub` 命令：天玑窗 `Esc` / 关闭按钮改走该命令（原 `getCurrentWindow().hide()` 同样会被缓存问题吞掉）
- [x] 将天玑配置集中到「设置 → 天玑设置」（`#settings/tianji`）。对话窗口标题栏的齿轮直达该页，原侧栏入口移除，旧 `#tianji-assistant` 链接自动跳转。
- [x] 托盘点击 / 二次启动唤回主窗口同样加兜底；窗口 API 失败不再静默吞掉
- [x] 打包：`src-tauri/src/bin/` 内部工具改为 `dev-tools` 特性门控，不再进入安装包
- [x] 版本号同步至 `0.1.1`，发布 GitHub Release `v0.1.1`（NSIS + MSI）

**成功标准**：天玑三个入口均可正常唤起/关闭；安装包只含主程序。

---

### 阶段 13：Git 账号域名绑定与体验优化（P1）✅ 已完成（2026-09）

- [x] 新增 `git_host_configs` 表，支持按域名（host）绑定 Git 账号
- [x] 域名匹配逻辑：HTTPS / SSH / ssh:// 三种 URL 格式提取 host（Rust + TypeScript 双端一致）
- [x] 身份解析优先级：仓库路径精确绑定 > 域名绑定（origin）> 当前 git config
- [x] AccountManagerModal：每个账号卡片显示绑定的域名标签；表单支持编辑域名列表
- [x] 全局 Git 身份（user.name / user.email）查看与编辑
- [x] 仓库页 / 提交页自动应用域名匹配的身份（静默、非阻塞）
- [x] 账号管理弹窗布局优化：滚动区、底栏固定、响应式卡片网格
- [x] 添加身份匹配规则提示
- [x] 修复：删除账号时同步清理对应的仓库路径绑定、域名绑定
- [x] 版本号同步至 `0.1.4`，发布 GitHub Release `v0.1.4`（NSIS + MSI）

**成功标准**：同域名下的仓库无需逐个绑定；删除账号无残留记录。

---

### 阶段 14：天玑体验深化与代码瘦身（P1）✅ 已完成（2026-09）

- [x] 上下文容量从 2000 → 12000 字符，支持更丰富的 git diff / 日志
- [x] 上下文缓存（TTL 30 秒），同窗口重复提问不重复拉取 git 数据
- [x] 并行拉取 git 仓库状态与 diff（Promise.all），减少等待
- [x] 升级系统提示词：角色化、任务化（debug / explain / polish），主动利用上下文
- [x] 历史会话重命名（内联编辑）
- [x] 历史会话导出为 Markdown 文件
- [x] 键盘快捷键：Ctrl/Cmd+N 新建对话
- [x] 上下文加载指示器（按钮旋转动画）
- [x] 抽出 `aiHubConfig.ts`：系统提示词、默认芯片、工具函数独立模块

**成功标准**：天玑回答具体、智能；历史会话可管理可导出；代码模块更清晰。

---

### 阶段 15：Git 报告页体验升级（P1）✅ 已完成（2026-09）

* [x] 报告面板拆分为概览 / 改动文件 / 提交 / API / AI 五个视图，切换视图不重复采集
* [x] 改动文件支持路径搜索、层级 / 风险多选筛选、展开折叠、结果计数与 150 条截断提示
* [x] 概览提供高风险摘要横幅，可一键跳转并自动套用风险筛选
* [x] 概览可与文件列表互相下钻：缺测数字一键跳到「只看缺测」，接口变更行点击定位到对应改动文件
* [x] 改动文件行把路径拆成「目录 / 文件名」两段渲染，目录先让出宽度，长路径不再把文件名截掉；分组折叠箭头由 `▸` 文本字符改为图标
* [x] 改动基准新增「指定日期区间」（`since` / `until`，两端含当日）：后端把日期窗口解析成 commit 范围（`resolve_date_window`），使 diff、提交列表与文件归属同源；日期形状在进 git argv 前校验
* [x] AI 支持本机保存的自定义 system 提示词（`generate_test_report_ai` 可选透传）与章节级复制
* [x] AI 支持粘贴需求 / 验收标准（可选 `requirement` 参数，本机记忆、上限 8000 字符）：追加「需求覆盖对照」章节，逐条判 已覆盖 / 部分覆盖 / 未见对应改动
* [x] 「必测场景」改为固定用例行格式（`[P0] 场景名 ｜ 前置 ｜ 步骤 ｜ 预期`），面板渲染为优先级卡片（后端 `output_rules()` 生成 ↔ 前端 `src/lib/reportAi.ts::parseAiLine()` 解析）；需求改动后提示重新生成；导出附带需求原文
* [x] AI 结论历史：生成成功即落 `report_ai_history`（目标 / 基准 / 模型 / 需求快照 + markdown，上限 50 条 FIFO），AI 页可只读回看、复制、删除；报告本体仍不落库
* [x] AI 生成提速：`plan_ai_chunks` 改为按体积装箱（原来每个模块一块，跨 10 个模块就是 10 次模型往返 + 1 次汇总），map 并发 4 → 2，并对 429 / 限流 / 5xx 做退避重试
* [x] 单章节重新生成（`regenerate_test_report_ai_section`：仅重跑所选 `##` 章节后拼回正文）
* [x] 左树显示仓库改动徽章，采集后刷新；仓库级记忆上次采集模式 / 基准 / 提交数

**成功标准**：大报告可先看概览再定向下钻；筛选与 AI 提示词均可本机记忆；测试人员能对着需求逐条核对覆盖情况、直接取用用例卡片；现有报告解析测试保持通过。

### 阶段 16：大小窗口适配统一（P1）✅ 已完成（2026-09-30）

* [x] 工具箱页左侧 184px 工具栏改为顶部一行工具条（9 个工具平铺，分组用分隔线区分，组名与说明进 chip 的 title），横向空间全部让给内容区
* [x] 撤掉「当前工具」独立横条（46px）：工具名看高亮 chip、说明并入工具条右侧文字（≤1200px 隐藏）、`1-9` 看 chip 上的数字徽标；随之删除「最近使用」列表与 `common.recent` / `common.shortcutHint` 文案键
* [x] 页面内容宽度收敛到唯一 token `--page-max-width: 1440px`，替换掉并存的 960（`.page-scrollable` 宽屏块）/ 1080（片段库、环境变量、Git 列）三套常量——Cursor / WorkBuddy / Hosts / 快捷应用在 ≥1400px 宽屏被压到 960px 的问题一并解决
* [x] 输入 / 输出区按 flex 长高填满窗口（`.dt-content` 改 flex 列 + 根节点 `flex:1 0 auto` + 主区 `flex:1 1 auto`），原 `max-height: 280/340/360/420px`、`60vh` 等死上限改为 `min-height` 地板；textarea 统一 `resize: none`
* [x] 卡片列表改自适应列数（快捷应用 260 / 片段库 320 / 模型配置与环境变量 340，写法 `minmax(min(100%, Npx), 1fr)`），删掉「≥900 强制单列」「≥1100 固定两列」这类断点
* [x] Hosts 页双栏：页面宽 > 860px（容器查询 `hosts-page`）时左编辑器 / 右栏按黄金比 1.618 : 1 分列、高度锁定为窗口剩余高度（各自内部滚动，矮于 420px 退回整页滚动）；更窄叠成一列、编辑器回到 `clamp(280px, 50vh, 520px)`。弹窗内那个「内容」框用 `.hosts-editor-page` 区分、保持原样
* [x] 快捷应用：工具条吸顶固定（sticky + 宿主 `padding-top:0`，避免内容从宿主上内边距露出），磨砂主题下与侧栏同配方 `--chrome-bg` + `blur(20px) saturate(1.08)`，并登记进 `body.resizing` 关闭清单；首屏空态垂直居中
* [x] `.models-container` 已并入 `--page-max-width`（工具条 / 滚动区 / 提供商品牌图标同步优化）；Git 页 / 报告弹窗本就自适应；提示词独立页已下线
* [x] 冰蓝、冷银和香槟金共用半透明内容面板和液态玻璃风格控件，应用到配额操作栏、服务商栏、站点地址工具栏和天玑输入区
* [ ] 后续可选：`.userscript-list`（≥1100 强制两列）尚未并入统一策略；`.settings-page` 是**有意**的 720px 窄表单列，不跟 token

**成功标准**：同一份内容在 800px 最小窗与 1920px 宽屏都不出现大片空白或横向溢出；各页内容宽度占比一致；新增页面只需引用 `--page-max-width`，不再产生新的宽度常量。

### 阶段 17：升级日志预览 + 应用内升级（P1）✅ 已完成（2026-09-30）

* [x] 升级前能在应用内看到这个版本的更新说明（GitHub release 正文，Markdown 渲染、摘掉 `<img>`/`<br>`、GFM 任务列表符号化、超 4000 字截断）
* [x] 应用内下载安装包：流式写 `%APPDATA%\com.ai-workbench.app\updates\`，先 `.part` 后改名，每 1MB 发 `app:update_progress`，30s 无数据超时，复用 `CancelGuard` 可中途取消
* [x] 下载完自动接棒安装：分离的 PowerShell 看门狗等本进程 PID 消失 → `/S` 静默装 → 非零退出码改弹交互界面；主进程走与托盘「退出」相同的路径（先停 cloudflared 会话再 `app.exit(0)`）
* [x] 完整性口径 = `content_length` 对比落地大小（不引入 sha2 依赖）+ 下次启动版本号自然复检；对不上报 `UPDATE_SIZE_MISMATCH` 并删半成品
* [x] 每条失败路径都给**可点出口**（重试 / 改用浏览器下载），错误码进 `common.errors.*`；不再出现"只有一段红字"的错误态
* [x] 设置页补「清除已跳过的版本」——`update-skip-version` 以前只进不出
* [ ] 后续可选：预发布渠道（`-rc` / `-beta` 参与检测并加开关）、下载完由用户点了才退出、装完自动拉起新版本

**成功标准**：从「发现新版本」到「装好」不离开应用；取不到日志或资产时明确降级到浏览器，不假装成功。

### 阶段 18：AI 工作台链路打磨（P1）✅ 已完成

本阶段当时的范围是把「模型配置 → 天玑 / 报告 / 提交 → 片段」打磨到位。阶段收尾时写过「不做内置 Chat / Agent / RAG」，这条产品限制已经取消。

* [x] **按场景模型绑定**：`settings.aiSceneModels`（aiHub / report / commit / optimize）→ 各入口 `resolveSceneModel`；模型页「场景绑定」面板可改
* [x] **本机探测**：`detect_local_ai_endpoints`（Ollama `:11434` / LM Studio `:1234`）一键写入配置
* [x] **Harness**：上次同步到 DSH 的模型/时间状态条；认证补丁失败引导外开浏览器或还原；引导清单补 Node 下载与补丁提示
* [x] **天玑**：输入 `/` 插入片段；回答来源行展示耗时与 token（后端 usage 优先，否则估算）
* [x] **模型对比台**：模型广场 Tab，2–3 模型并发生成并排耗时（非对话页）
* [x] **报告 AI 单章节重跑**：章节旁按钮 → `regenerate_test_report_ai_section` + `replaceMarkdownSection`
* [x] **密钥 DPAPI**：`secret_protect` 在 `db_load`/`db_save` 加解密 `ai_models.api_key`（`enc:v1:`）

**成功标准**：可为「天玑」与「报告 AI」绑定不同默认模型；本机已开 Ollama 时模型页 ≤2 次点击完成接入。

### 阶段 19：天玑深化 + 片段/用量（P1）✅ 已完成

* [x] **天玑 Profile**：曾有内置代码助手和自定义 systemRole。选择框只剩「默认 / 代码助手」后已从天玑拿掉，回答风格不再单列切换。（2026-10-21 阶段 22 接回来：内置 + 自定义 systemRole / temperature，composer 档位旁可选）
* [x] **轻附件**：选文本文件或「附加当前输入」，最多 3 个、合计约 12K 字符，随问题发给模型（非 RAG）
* [x] **本机用量台账**：localStorage 累计天玑 / 报告 / 提交调用与估算 token；设置页只读 + 清空
* [x] 近 14 天走势默认显示曲线，视图切换按「曲线」「柱状」排列
* [x] **片段任务绑定**：`task_bind` 列；天玑点诊断/解释等且输入为空时自动填入绑定模板
* [x] **片段导出 v2**：JSON 含 `version: 2` 与 `appVersion`，导入兼容旧包

**成功标准**：天玑可一键切 Profile 与附代码；设置页能看到本机用量；片段可绑任务并跨机互拷带版本号。

### 阶段 20：天玑升级为本机 Harness（P0）✅ 已完成（2026-10-18）

* [x] **四档权限**：只读权限 / 编辑权限 / 审查托管 EXP / 完全权限，仿 DeepSeek Harness；纯问答并入 `agent_run`，代理回合流式输出
* [x] **修正**：步骤输出可展开；写入审批显示 diff；审批「允许一次 / 本轮同类都允许 / 拒绝」，不再一次批准放开整轮；「继续」读后端 `limited` 标记
* [x] **文件与命令**：按行读、精确编辑、删除进回收站、移动、按名找文件、正则搜索；cmd / PowerShell、超时；后台进程（dev server）启动 / 读输出 / 停止
* [x] **本机与系统**：完全权限可访问整台电脑（受保护目录除外）；打开文件和网址、剪贴板、进程与端口
* [x] **工具箱能力**：hosts 读写、cloudflared 隧道启停、运行时版本切换
* [x] **操作电脑（EXP）**：模型标「支持看图」+ 完全权限时截屏、鼠标、键盘；左上角紧急停止，天玑窗口不进截图
* [ ] 后续可选：Anthropic 代理回合流式；多显示器截图；截图区域放大

**成功标准**：只读权限下问答逐字流式；编辑权限改文件能看到 diff 审批；完全权限下能读写桌面文件、结束占用端口的进程；看图模型能打开记事本输入一句话并保存。

### 阶段 21：提交页冲突交给人 + 差异 / 三栏合并（P0）✅ 已完成（2026-10-18）

* [x] **冲突安全**：冲突文件单独一组、不能直接暂存或提交；合并拉取不再 autostash、冲突时保留合并状态交给用户；推送被拒 / 无法快进按错误码提示「合并远程」；合并 / 变基进行中拒绝推送、拉取、储藏、撤销
* [x] **按钮状态**：执行中只有正在运行的按钮转圈并显示进度，其余禁用不转圈；批量失败清单常驻
* [x] **差异面板**：合并 / 左右对比、双行号、按块折叠与暂存、F7 上下一处改动、忽略空白、自动换行
* [x] **三栏合并**：IDEA 式整文件三栏（本地 | 结果 | 合入，行对齐、同步滚动），前端 Myers + diff3 分出未更改 / 单侧改动 / 两边相同 / 冲突；栏间 >> / << / × 逐块采纳、追加或忽略，「应用不冲突的改动」魔棒，接受本地 / 接受合入，结果可手改；删除与二进制冲突整文件选择，完成后「提交合并」，可二次确认中止合并
* [x] **差异大窗口**：双击文件 / Ctrl+D / 放大按钮打开；上一处 / 下一处改动、上一个 / 下一个文件、并排 / 统一、忽略空白、高亮单词、折叠未更改、完整文件、差异计数导航（定位后变「第 K / 共 N」，点开可跳转任意一处改动）
* [x] **按块还原 / 暂存**：差异里每个改动块可还原（未暂存写回文件，先确认、可撤销；已暂存则取消暂存）或暂存这一块；2026-10-21 起这两个按钮改用 ↺ / + 图标且只在悬停该块首行、键盘聚焦时显出（原先的 » / « 会被误读成冲突采纳箭头，而普通差异里根本没有冲突采纳），完整文件模式同样可用（2026-10-21 一度按错理由收成只读，当天纠正）；被截断的 diff（>200KB）会把按块与整块操作一起禁用并在顶部说明；三栏合并栏间还原、弯曲连接色带、Ctrl+Shift+← / → 与 Ctrl+Z / Ctrl+Y
* [x] **天玑**：冲突仓库里 git 写操作与改文件在任何档位拒绝并提示去提交页；git 黑名单按子命令判定；「本轮同类」按 git 子命令分组；`.git` 受保护
* [ ] 后续可选：应用内处理 rebase / cherry-pick（现在只提示去终端）；三栏合并里块内单词级高亮（推送预览弹框已随阶段 25 完成）

**成功标准**：两台机器改同一行后推送，提交页停在「合并中」并能在三栏面板里解决、提交合并、推送成功；天玑在同样情况下停下并给出去提交页的按钮。

### 阶段 22：天玑功能与交互体检（P0 + P1）✅ 已完成（2026-10-21）

* [x] **输入法**：天玑内所有「Enter 即执行」的输入框都加了 composition guard（选词回车不再误发送 / 误提交）；`/` 片段弹层不再抢焦点，改用 textarea 继续打字过滤 + `↑↓` 高亮 + Enter 插入
* [x] **请求链**：失败重试与「重新生成」带回原来的附件；代理改过工作区（写文件 / git 写操作）后立即作废 12 秒级上下文缓存；纯聊天且只读档不再挂工具菜单；发送历史加 48K 字符预算，超出的最早轮次丢掉并在来源行显示「省略 N 轮历史」
* [x] **审批可达**：等待确认时任务栏闪烁（天玑窗不进任务栏，故主窗一起闪）+ 卡片显示 5 分钟倒计时；答案滚出视野时底部吸一条审批条；可选「等确认时自动唤回窗口」（localStorage `qa-approval-focus`，默认关）；回合进行中关窗先确认一次
* [x] **会话**：上限 30 → 50，超出时明确告知丢了哪条；删除走二次确认；历史面板可搜索 / 全部导出；用户消息可复制 / 编辑 / 「从这里重新开始」；导出补每轮步骤、耗时与 token
* [x] **Profile 接回来能用**：composer 左下角档位旁可选 Profile（内置 + 自定义 systemRole / temperature，存 `settings.aiHubProfiles`），`ProfileModal` 做 CRUD；`useAskStream` 的 `profileSystemRole/profileTemperature` 首次真正被传入
* [x] **下一步预测**：设置页可关（`settings.aiHubSuggest`，默认开），预测调用计入本机用量台账
* [x] **渲染与复制**：Markdown 内联扫描改 sticky 正则单次扫描（不再逐字符切后缀）；代码块复制走 `invokeCopyToClipboard` 并在失败时可见提示；流式长回答用 `useDeferredValue` 让输入不卡
* [x] **后端策略**：`Permission::parse` 未知值改为 fail-closed 回落只读；步骤日志带 `arg`（参数主串），en-US 下不再中英混杂；模型报错按 401/404/429/400-上下文/5xx 与超时 / DNS / TLS / 连不上分档给中文建议，原文收进「查看原始报错」
* [x] **附件**：用 `pick_source_file` + `read_text_file` 取真实文件名（不再 `file-1.txt`），超 8000 字符在 chip 与 block 头明示；支持从资源管理器拖文本文件进窗口（`onDragDropEvent`，非文本给提示）
* [ ] 有意不做：天玑窗最小化 / 取消 `skip_taskbar`（`tray/bubble.rs` 显隐禁区）；手动选中的模型跨重启持久（与场景模型绑定冲突，需要另设优先级规则）；「打开 X」后不关窗（回执已写进会话，关窗是快问窗的有意行为）

**成功标准**：拼音选词回车不发送；断网重试带附件；审批时切到别的应用能看到闪烁并在 5 分钟内决定；AI 改完文件后追问「有哪些未提交改动」回答的是改后的事实；连打 51 轮告知淘汰了哪条；en-US 下步骤日志不再混中文。

### 阶段 23：仓库页批量操作重构（P1）✅ 已完成（2026-10-22）

* [x] **结果常驻清单**：批量拉取 / 推送 / 建分支 / 切分支 / 绑定不再只给一条 8 秒就消失的 toast —— `src/components/git/BatchReport.tsx` 每个仓库一行（成功 / 跳过 / 失败 + 剥掉 `[CODE]` 前缀的中文原因）常驻在批量条下方，底部「只重试失败项（N）」按原动作只重跑失败子集（该确认的仍确认）
* [x] **预跳过**：非 Git / 无提交 / 无上游 / 已最新 / 无 origin / 无待推送的仓库不进 git、直接标成「跳过 + 原因」，不再和真正的失败混在一起；`branchNoRemoteWarning` 承诺「不推送」却照样推送的矛盾一并改掉
* [x] **批量推送**：批量栏新入口，确认框先按仓列出「领先 N / 落后 N（推送会被拒绝）/ 无上游（将在 origin 新建分支）」，有风险项时整框转警示色
* [x] **筛选拆分**：状态筛选把含糊的「待同步」拆成「待拉取 / 待推送」两档，旧的 localStorage 值 `sync` 自动回落「全部」
* [x] **批量切换分支修复**：切换形态此前对每个仓库都抛「本地已存在分支」——等于这个功能一直不可用（`switchExisting` 只有创建形态会勾）。现在按每个仓库自己的引用判定：已在该分支 = 跳过，本地或仅远端有 = 切过去（DWIM 建跟踪分支），两边都没有 = 失败并说明；同时并入 `git_merge::ensure_repo_clear` 冲突门，合并中 / 有冲突的仓库拿到「去提交页」而不是原始 checkout 报错
* [x] **选区可视化**：批量条常驻「全选当前 N 个」（只作用于当前筛选可见的仓库，取消同样只退可见项）；「已选 N 个仓库」徽标点开是一张选区名单，一行点掉一个，被筛选隐藏的选中项有标注
* [x] **从远端建分支（选基点 + 只建远端）**：创建形态多了**基点**与「落到」（默认**只在 origin 上建、不动本地工作区**，可切回本地建好并切过去）；选了基点还可勾「先从远端取基点」。新命令 `git_fetch_branch`（只推进一个远端跟踪引用）与 `git_publish_branch`（`push origin <baseRef>:refs/heads/<new>`），基点一律先解析 `refs/remotes/origin/<base>` 再退到本地同名分支，避免从落后的本地 tip 分叉；远端已有同一分支说成「未重复创建」而不是失败，没 origin 的仓库在这条路上预跳过。要落地就再点「批量切换分支」（DWIM 建跟踪分支），所以没加第三个动作。真实 git 的两条 `#[ignore]` 单测钉住「origin 指向基点同一个提交 / HEAD 与脏文件都不动 / 本地不出现该分支」与「fetch 推进跟踪引用、基点不走本地陈旧引用」
* [x] **批量可取消**：跑动中批量条出现「取消」——协作式停止，还没轮到 git 的仓库直接标「已取消 · 未执行」（一个子进程都不会起），正在跑的几个仍跑完并照常记账；结果清单的按钮随之变成「重试未完成项（失败 + 已取消）」，收尾的强制重读只读真正动过的仓库
* [ ] 后续可选：**掐断正在跑的那几个 git 子进程**（现在取消只管队列，在途的 pull/push 会跑到底；要给批量加 `CancelGuard` token 就得让每条 git 命令都接进来）；推送预览弹框（待推送提交 + 文件列表）已随阶段 25 完成

* [x] **弹层不再被裁**：共享 `DropdownMenu` 补上 `max-height` + 溢出滚动，并按打开时的实际可用空间决定朝上还是朝下开（`.is-up`）——之前分支/选区一多，浮层就顶出弹窗和窗口底边（实测 319×552 的小窗里 12 行选区名单从「底边 614 > 视口 552」变成全可见，短菜单仍朝下开）。弹窗内的基点选择后来并进列表本身，不再需要弹层
* [x] **建分支弹窗按「本地已有 / 只在远端」分组**：原来的「仅本地 / 本地+远端 / 仅远端」三态标签说的是 git 引用类型，跨十几个仓库批量操作时没有信息量，用户读不出「所以会怎样」。现在一个分支名只出现一次，按「有任一仓库本地存在」归组；新建形态下**点一行是选基点**（不再顺手填进分支名输入框——新分支名本来就不该从已有分支里挑），列表上方一行摘要跟着写「基点：x（N/M 个仓库有，缺 K）」，缺的仓库数在行上做成 chip；切换形态保持「点一行 = 要切到的分支」。少了一个可点的东西：原生 `select` 连同它的三态选项整体退役

**成功标准**：一次批量推送后能在页面上逐个看到哪个仓库成功、哪个被拒、哪个无事可做，并且只对失败的那几个重跑；批量切换分支在真实仓库上第一次能用，冲突仓库被明确指回提交页。

## 成功标准

- 新开发者读 `README.md` 即可在 5 分钟内跑起来并理解真实架构
- 无死代码、无未使用依赖、无编译警告
- 文档与代码完全一致

### 阶段 24：Cursor 页说明重写与账号安全（P0）✅ 已完成（2026-10-22）

- [x] **完成初始化校验登录归属**（`check_capture_identity`）：此前 Cursor 里登录的是 A 时点 B 的「完成初始化」，会把 A 的令牌写进 B 的快照，并让 `reclaim_duplicate_email_slots` 删掉 A 的备份与配置目录（A 的行永久「快照不完整」）。现在邮箱不匹配直接拒绝，消息同时给出两个地址并指路「编辑」；`finish_account_profile` 多收一个 `expected_email`（命令名不变）。闸门使「本行邮箱 ≡ 共享库邮箱」恒成立，跨账号误删从此在构造上关闭
- [x] **重复邮箱拦截**：添加账号预填的是当前登录邮箱，且没有查重——同一地址加第二行会触发上面那条删除路径，所以同批改
- [x] **操作互斥**（`opLocked`）：DB 瘦身正在 force-kill + VACUUM 时，切换 / 添加 / 删除 / 三个清理按钮全都点得动；现在共用一个互斥标记，所有写入型 handler 与按钮一起收
- [x] **登录态不再谎报**：`cursorAuth/accessToken` 键存在（值为空）曾被当成已登录，标题栏渲染成空白而不是「未登录」；改为 `snapshot_reports_login`（有邮箱或令牌真有值），前端再挡「有标记但没人名」的坏读取，避免把别的行的「当前登录」刷掉
- [x] **删除账号要关 Cursor**：profile 被占用时原来只吐一条 OS 错误；现在前端先挡并说明，后端用不建目录的路径解析（`backup_dir_path` / `cursor_profile_dir_path`），顺带修掉「读一次页面就给未初始化账号建一个空 `cursor-backups/<id>`」的副作用（它同时让「备份目录不存在」这条判定变成不可达死码）
- [x] **磁盘占用口径自洽**：`dir_size` 会跳过所有 `state.vscdb*`，而「N 个可清理」报的正是这些字节——现在把旧全量库加回总数、活库改按 `-wal/-shm` 整簇统计（与瘦身面板一致），每行「备份 X」同一口径，tooltip 写明范围
- [x] **文案与代码对齐**：`slimMessage` 原来宣称「重建共享层 state.vscdb」，实际是合并后删除（`action: "removed"`）；`cleanupMessage`、`diskStaleShort`、`slimWarning`（补「不会自动重新打开」）一起修，`CursorDbSlimTarget.action` 的注释去掉从不产生的 `"rebuilt"`
- [x] **使用说明重写**：底部 7 条平铺（编号一半在 i18n、第 7 条写死在 JSX）换成「添加与初始化 / 日常切换 / 删除与维护」三组 `<ul>`，开头一句讲清「同一时刻只有一个账号登录，工作区与会话共享、只换登录态」；向导从 5 步压到 3 步并把「知道了」记住（原来每次进页面都重新出现）；切换失败不再往中文消息后面硬拼英文句子、也不再静默写剪贴板
- [ ] 后续可选：**无主备份目录清理**——`cleanup_cursor_orphan_profiles` 只扫 `cursor-profiles`，`cursor-backups` 里没有任何账号引用的旧目录（本机实测 10 个）不会被报出也不会清；要做得新增计数/字节字段与确认文案，并对「仍含 auth.json 的目录」单独决策，收益不匹配当前改动面

### 阶段 25：推送前先看会推走什么（P1）✅ 已完成（2026-10-22）

- [x] **新命令 `git_pending_commits`（只读）**：返回这次推送会带走的提交（hash / 标题 / 相对时间 / 该条改动的文件）与范围内总数。对比范围三档：有上游用 `@{upstream}..HEAD`；没上游但本地有同名远端跟踪引用（`origin` 优先）就用它；否则 `HEAD --not --remotes` 算「还没出现在任何远端分支上的提交」。unborn HEAD 返回空表而不是让 git 报错冒成失败；`--no-merges` 与 `rev-list --count` 同口径；列表上限 50 条、`truncated` 说明共多少；`-c core.quotePath=false` 让中文路径不再变成 `"\346..."`。范围参数全在纯函数 `pending_commit_scope` 里拼死，命令只收一个 `path`；`cargo test` 里三档判定 + 解析各有单测，另有一条真仓测试钉住「无提交 / 无远端引用 / 设了上游」三段与中文路径
- [x] **预览弹框 `PushPreviewModal`**：一仓一段，段头 = 仓库名 + 分支 + 后果说明（「领先 N / 落后 N，推送会被拒绝 / 无上游，将在 origin 新建远端分支」——措辞从原批量推送确认框抽成 `gitPushScope.pushTargetNote()`，只有一份实现）；段内逐条列提交与它改动的文件（按路径排序，一条最多 12 个文件，余下折成「还有 N 个文件」）。顶部「共 M 条提交，来自 N 个仓库」+ 读取失败计数，有首次发布或落后项时整框转警示色。四路并发读（`GIT_CONCURRENCY`），哪个仓库先读回来先渲染；`usePushPreview()` 让弹框和 `useConfirm` 一样可以 `await`，调用点流程不用重写
- [x] **三处推送入口接上预览**：仓库页批量推送、提交页「批量推送」与「提交并推送」（后者 `addedCommits=1`，弹框明说「下面还没算上你即将提交的那 1 条」，因为读的是提交之前的 HEAD）；仓库页单仓推送**只在非快进时**问（无上游 = 要建远端分支、落后 = 会被拒），快进推送保持一键不多一层。推送被拒后的「先拉再推」二次确认不变
- [x] **退役纯文字确认**：`describePushTargets()` 与 `batch.pushTitle` / `pushConfirmMessage` 两个键删除
- [x] **窄窗不压名字**：段头 `flex-wrap`（319 实测旧方案把仓库名压成 0 宽、说明溢出 36px；现在名字留 8em 底线，说明放不下时整条换到第二行右对齐），摘要行同样允许换行；弹框宽度挂 `--modal-lg`，只有列表区内部滚动
- [ ] 后续可选：每条提交下的文件列表按目录折叠成树（现在平铺 + 计数）；`%cr` 相对时间仍是英文（后端 `LC_ALL=C`），要本地化得改后端输出时间戳、前端再格式化

**成功标准**：点推送前能看到「这次会推走哪几条、各改了哪些文件」；没上游的仓库一眼看出会在 origin 建分支；单仓快进推送不多一次弹框。

### 阶段 26：桌宠改造——先好看，再知道自己在干什么（P1）✅ 已完成（2026-10-24）

- [x] **动效复活**：换成 GIF 之后 `ai-hub-bubble.css` 里 SVG 时代的 `.pet-ear / .pet-eye / .pet-bolt / .pet-visor` 与 `qa-pet-bob / blink / spark` 全是死选择器（形象只剩素材自己在动，看着就呆）。现在拆成两条轴：`.qa-pet-img` 演身体（呼吸 / 干活颠 / 贴玻璃敲 / 撒花连跳 / 垂头 / 慢呼吸打瞌睡），`.qa-fx` 演头顶（思考点、绕轨点、问号、火花、乌云、Zzz），只用 transform + opacity，`prefers-reduced-motion` 一并关掉
- [x] **情绪状态机**：`lib/petSkins.ts` 定七个 `PetMood`，`lib/petBrain.ts` 把 `agent-step / agent-plan / agent-approval / generate-text-done / -error` 映射成情绪 + 话术（等审批「在等你点允许」、跑完「搞定，用了 N 秒」、被拒「好，不做了」、回合数用完「步数用完了」）；3 分钟没动静打瞌睡，任何信号唤醒。桌宠窗不加后端通道——`app.emit` 本来就是广播
- [x] **尺寸改成运行时值**：`BUBBLE_SIZE` 硬钉（builder `min==max` + 四处 `set_size` + 位置数学）换成 `set_ai_hub_bubble_box`，档位 96 / 112 / 128 / 160；`bottom_center_anchor` 保证撑高只往头顶长（单测 `growing_for_the_menu_keeps_the_feet_on_the_ground` 钉住「脚不动」）。菜单开时窗高 +116，关时收回
- [x] **就地菜单**：右键从「直接隐藏天玑窗」改为唤出四行菜单（打开天玑 / 换个形象 / 安静一会儿 / 隐藏桌宠）；菜单开着时第一下点击只负责收起，不顺手开窗
- [x] **桌宠设置搬进主窗**。形象、大小和安静模式现在位于「设置 → 常规设置 → 桌面宠物」。修改后通过 `ai-hub-pet-changed` 通知独立的桌宠 WebView。旧 localStorage 键 `qa-bubble-pet` 用于缺省回退。
- [x] **顺手修的**：shiny / robot 身后残留圆盘光晕穿帮（旧规则只认 pikachu 与已下线的 gundam）、零引用死文件 `pikachu-shiny.png`、气泡语半透明底改实底 `--float-bar-bg`
- [x] **素材改成自备包，不随包分发第三方美术**：想内置开源桌宠前先查了许可——`PC2005-cloud/dsh-pet`（DSH 桌宠，3.8k★）代码 MIT，但 README「许可」把素材单列为「禁止商用」、角色本身 CC BY-NC-SA；`WindowPet` 的内置角色是原神/宝可梦盗图；`VPet` / `BongoCat` / `Taromati2` / Sprout Lands 都是非商用或需另行授权。与本仓库 MIT 冲突，于是内置只留 `orb`，形象改由用户在设置页「桌宠形象 → 导入形象」入库：`pet_pack_commands.rs` 五条命令读写 `%APPDATA%\com.ai-workbench.app\pets\custom\<情绪>[-序号].png|webm`，`lib/petPack.ts` 在本机画布里抠背景（四角主色 + 边缘混色反解，不留背景色毛边）、裁紧包围盒、把所有帧归一到同一边长正方形并脚贴底，主窗导入后经 `ai-hub-pet-changed` 的 `packRev` 通知桌宠窗重读；自备包空着时回落到内置熊猫。曾经内置的 GIF 与自绘矢量形象（麻薯 / 超级玛丽）一并下线
- [x] **内置原创形象 + 节拍表（2026-10-24 补）**: 先做 `panda`，再用同一条管线加 `artisan`（电玩小匠）：素材许可自己写的才谈得上进安装包，于是自己生成一套——`src/assets/pets/panda/` 放唯一姿势 PNG（128 格作画，产物 144，四周留白）+ `timeline.json`（`fps` 与每情绪 `[姿势文件, 连续格数]`）。「同一张图连续占几格」就是停顿，节奏全靠这张表：idle 一轮 6.0s、眨眼约 3s 一次；working 打键一阵一停；happy 带下蹲与落地压扁；sleepy 点头往下栽；error 发抖；drag / tap 挥爪。定频轮播下如果每姿势只占一格，所有动作同速且眨眼 0.75 秒一次，就是「呆」的数学原因；作画网格低于最大显示尺寸（160 档图片 ≈131 CSS px）则会被放大糊成方块，两条都修掉了。皮肤顺序 `panda → orb → custom`，默认 `panda`（自绘矢量机甲 `artisan` 已于 2026-10-25 下线）；`builtInSkin()` 让新增内置形象只需要「一份素材目录 + 一份表」。有人要求照搬《王者荣耀》鲁班七号「电玩小子」皮肤，那是复刻受保护的角色设计、与 MIT 随包分发冲突，已改成只做题材的原创形象
- [ ] 后续可选项：桌宠人格（本地话术库 + 可选模型润色）、`pet_memories` 表、主动关怀（每日首问打招呼 / 久坐提醒）；`timeline.json` 的节拍表也可以开放给自备包（现在自备包仍按文件名派生 8/12fps）

**成功标准**：桌宠在跑命令时颠、等审批时拍玻璃并冒话、跑完撒花；右键出菜单且撑高时脚不离原位（实测 112×112 → 112×228，底边同一像素）；96 / 160 换档不跳位；最窄档下菜单四行完整、无溢出。

### 阶段 10：备选规划（📋 待定）

> 详细方案见 [docs/workbench-upgrade-plan.md](docs/workbench-upgrade-plan.md)

- [x] **Phase 1（P0）** — 系统托盘常驻 + 全局快捷键 `Ctrl+Alt+K` + 迷你天玑窗（已随阶段 8 完成）
- [x] **Phase 2（P1）** — 片段库（`{{param}}` 模板）已随阶段 8 完成；剪贴板历史未做
- [x] **Phase 3（P1）** — 纯前端工具箱集（JSON / 时间戳 / Base64 / URL / UUID / JWT / 正则 / Hash）+ 端口/进程查看与 kill（**该工具曾整体移除**：`devtools_*` 三条命令与前端组件都不在了。2026-10-09 以「端口查杀」形态回归，当时落在快捷应用页；**2026-10-21 搬进工具箱页**，成为 `group.system` 分组下的第 10 个工具，命令换成 `port_commands.rs` 的 `find_port_listeners` / `kill_port_listeners`）
- [x] **Phase 4（P2）** — 托盘聚合 dsh/隧道运行态 + 数据导出/导入（已随阶段 8 完成）
- [x] **Phase 5（P2，可选）** — 轻量 HTTP 客户端（复用 `reqwest`）**已于 2026-10-09 移除**：工具箱页用不上请求调试（有专门的抓包/调试工具更合适），删掉后工具箱页不再有任何后端命令

**成功标准**：任意界面 ≤1s 唤起 天玑窗；剪贴板日采集无感运行；后台服务状态托盘一目了然；数据可导出迁移。

### 阶段 27：天玑对标 Claude Code / DeepSeek Harness（P5）✅ 已完成（2026-10-26）

对标结论与细节见 [`docs/ai-harness-upgrade-plan.md`](docs/ai-harness-upgrade-plan.md) §P5。M1–M4 主干已关账后，按真实差距补「理解精度 / 交互编排 / 生态深度」，不堆权限复杂度。

* [x] **`ask_user`**：结构化多选 / 自由文本澄清，复用审批通道（`kind=question`），全档放行、不占动作步
* [x] **真·计划闸门**：`plan_first` 开启后只下发只读 + 计划工具，`exit_plan_mode` 等用户批准后升档（写 / 命令 / MCP）
* [x] **`lsp` 最小集**：definition / references / diagnostics（TS + Rust stdio）；不可用返回 `LSP_UNAVAILABLE`
* [x] **MCP 进程池 + resources**：同 server 会话复用（空闲 120s）；`list_mcp_resources` / `read_mcp_resource`
* [x] **只读子代理**：结论预算 800→3000；同轮多 `task` 并行保持
* [x] **联网三级 + 可选搜索**：`off` / `allowlist` / `open`；Brave / Tavily `web_search`（需配置 key）
* [ ] 后续可选：可写子代理、命令输出流式回灌、会话 resume/fork、多显示器截图

**成功标准**：先出计划再动手时写工具不可见直至批准；缺信息时模型能弹选项卡；装了 rust-analyzer / tsserver 时 `lsp` 能定位；同一 MCP 服务连续调用不再每次冷启。

### 企微渠道（2026-10-25）

* [x] 智能机器人通过 WebSocket 长连接支持私聊配对和群聊 @，复用天玑 `agent_run`。从侧栏「智能互联 → IM 机器人」进入企微通道，可配置 Bot ID 和 Secret。
* [ ] Webhook / 自建应用 Agent 双模、媒体消息、企微业务 CLI
* [x] **DSH 有限日志采集（2026-10-28，代码落地）**：Rust 解析 RFC3339/中文起止时间与关键词，入口日志 → 最多 3 条 trace → 关联服务日志；区分同 trace 精确关联与短窗候选，不等于 DSH 自主调用 SkyWalking MCP。v2先验证日志源（基础地址/完整`/graphql`，最多2次探测），失败或未执行直接确定性回复；单故障时刻±15分钟，近似查空补±60分钟，业务ID分别查。源就绪时允许最多2轮DSH代码JSON补查，本地校验真实`code_ref`、原ID保留及证据引用（含`[R1L1]`）；首次与补查共享120秒累计采集耗时/24次HTTP，单次采集最多300条日志/6个服务或实例目标，错误与预算耗尽返回 `partial`；OAP 支持固定 UTC 偏移或跟本机，追问条件/游标仅在内存保留 30 分钟、不存日志正文（既有会话旁证另计）。DSH 回合看门狗现为 **1800 秒（30 分钟，2026-11-12 由 600 放宽）**；界面显示实际PID/build与最近排障请求、采集证据/展示日志、采集WARN、截断/待查页及未解释决策；缺字段显示未提供，累计补查可含重复，区分旧安装版和开发实例。实现边界见 [DSH 引擎说明](<docs/wecom-dsh-engine.md>)。
* [x] **WARN/决策取证修正（代码落地，2026-10-28）**：按实际page_size处理30条满页，定点补查最多3页；WARN/decision与长cause优先有界摘录，元数据锚定同实例/线程±2秒上下文，无新增匹配时可至±30秒且不超原window。结论分result/direct_cause/trigger_verified，过滤0只是失败出口、normal trace不排除业务异常；累计截断/待查页限制覆盖，24HTTP/120秒不加大。前端`tsc --noEmit`与双语10次SSR分支断言通过；未全build或真实OAP/桌面端到端验收。
* [ ] **DSH 性能同条件验收（2026-10-29，实现待测）**：同模型、原 reasoning 不变，不自动降深度，24HTTP/120秒预算不增。QueryBudget 请求内连接/成功响应cache+singleflight，全局每OAP最多2在途；无service且剩余预算≥20的独立双ID组2并发、pagination及trace/decision依赖链串行。EvidenceStore最多256KiB retained摘录、indexed/delta，不跨用户缓存；合格`diagnostic_report`直接渲染以省额外summary，旧`final_answer`引用/源码行核验后映射同renderer，未形成合格报告才走final_model。diag保留旧phase并可展开同request summary阶段表，raw标签/次数/耗时/首事件/字符/工具/校验失败/会话动作分别显示，不把父子阶段重复求和；total为执行耗时，queue单列，与聊天尾注分口径，cacheHits按lastInvestigation请求ID单列。真实优化前baseline：461.7秒/31.6秒collect与255秒/49.2秒collect，尚不作为A/B提速结论；下一轮固定问题/模型/窗口/OAP与源码版本采样，同时守住证据质量、分页/取消与预算临界。见 [性能待测口径](<docs/wecom-dsh-engine.md>)。
* [ ] **本轮会话与性能回归（2026-10-29）**：完整「新会话」reset，active追问reuse不resume；带gaps lower-level final保留缺口直出省final_model；首轮18/reserve6而parent24/120不变，首轮低于旧并发阈值20而保守串行（尚未实现首两页新并发）；time_window_mismatch独立于empty；source_hints实际读stack源码±8且不跨用户缓存。真实对照group total355.161/acquire60.964/planning166.935+44.373/final82.538秒，dm190.361/74.074/69.207/46.493秒，差异主要在模型规划/总结，不归因群平台，不冒充本轮提速。局部前端检查与主流程fullbuild、后端和真实重放分别记录，见 [本轮验收口径](<docs/wecom-dsh-engine.md>)。
* [ ] **同提示私群格式/内容回归与耗时验收（2026-10-29）**：旧direct的summary/claims+6k摘录与fallback自由Markdown产生两种结构；当前 [wecom_report.rs](<src-tauri/src/wecom_report.rs>) 定义DiagnosticReport version 1，新报告与旧final映射共用renderer；最新按图一采用「结果/直接原因/具体触发原因/下游伴随/未完成」纵向排障，替代宽表。timeline最多32条校验；证据ID全局每块只展示一次，共享8块/6短引文预算，后续claim只列refs、code补日志refs；宿主提供时间/服务/实际message，严格识别后去框架前缀、服务/环境/实例包装及excerpt元数据，保留topic、未知不删，缺代码明示未核；blocking与扩展限制分别展示，不因全局trunc抹去局部事实。protected正文至Done校验，普通Markdown/无效协议转同结构部分报告，内部JSON不外露，非排障显式JSON不变；不新增polish。保持宿主timer、同stream首次final冻结、取消竞争、相同正文重试及含耗时历史；登记器4096/2048/4MiB/2小时边界不变。待验证新/旧协议、direct/final_model/partial各路径、引用与源码缺失、局部事实及真实私群回放；统一结构不承诺每次语义或逐字结果一致。旧回归已查出stock，但裸报告/wrapper、subject字符串、10条timeline超旧上限8及C未与trigger L join引发fallback；本轮兼容strict bare与省略queries的报告envelope，只对已核code claim与trigger有L交集的情况机械补C关联，不变level/结论text、不绕过无效代码检查。失败按request记稳定code；实际47/55/63形状脱敏fixture配synthetic evidence/toy source，不是完整原OAP。build标记report-v2-readable-concurrency32。本次仅增量更新文档，不执行测试、构建或源码修改；本轮结果待主流程通知，历史通过数不覆盖本轮改动。详见 [统一报告契约](<docs/wecom-dsh-engine.md>)。
* [ ] **会话隔离 / 共享任务 / 32回合上限集成验收（2026-10-29）**：私聊bot+user、群聊bot+chat+user；同机器人同群显式「创建共享任务 NAME / 加入任务 CODE / 任务状态 / 退出任务 / 结束任务 CODE（owner）」共用task上下文。元数据DB、24h无活动、全库200有效任务/32成员，结束解除绑定并清上下文；旧群历史及归属未知旧DM不自动复制迁移，新session空。全局活动回合1–32默认2，UI保留3/6等任意合法值，状态直显activeJobs/waitingJobs/maxJobs/sharedTasks；同会话串行等待与活动分开，32不改变每OAP HTTP并发2。群回复均对全群可见。本轮前端局部strict TS及86次双语SSR通过，未fullbuild/cargo；待主流程集成验证跨用户/跨群/跨bot隔离、排队上限与取消、end清理/TTL/重启，详见 [会话与并发边界](<docs/wecom-dsh-engine.md>)。
* [ ] **DSH 排障验收**：在隔离 OAP fixture 中核对解析、分页、错误分类、跨服务候选、时区、预算、取消与追问隔离；实际 OAP schema / 鉴权兼容性及端到端表现仍需验收，不将代码落地视为测试通过。

### 企微 / DSH 请求级诊断增量（2026-10-29）

- [x] 企微「通道汇总」提供概览、事件诊断和日志。事件诊断和日志面板随窗口高度伸缩，长列表可在面板内滚动。最近运行快照有数据时显示在概览中。「日志」默认显示会话日志，可从快照或会话日志打开关联请求。

本节单独记录本轮新增实现和待验收项；上方旧阶段数字保留为历史，不替代本轮最终结果。详细边界见 [诊断说明](<docs/wecom-dsh-engine.md#请求级诊断增强2026-10-29>)、[审查与建议](<docs/wecom-diagnostics-review.md>)。

* [x] **生命周期修复落地**：静默消息 reply 登记 RAII 释放；通道配置代际变更使旧队列/旧回合失效；DSH 启动锁；WS 旧代 sender/state 发布保护。
* [x] **模型配置与脱敏落地**：DSH MCP 独立顶层配置，无天玑 model 快照可传；显式模型/effort 失败中止本轮模型任务，配置 deadline 20 秒；Unicode 路径脱敏、启动/ACP stderr 先脱敏后截断。ACK 模型值仅表示配置回执，不证明实际 provider 使用。
* [x] **诊断存储与接口**。结构化 JSONL 单文件 5 MiB，最多 5 份。读取仅返回最近 7 天的事件，按最后写入时间清理已闲置 7 天的文件。Windows 轮转路径沿用旧创建时间时，近期事件仍可读取。通过 `wecom-preflight` → `wecom` → SHA-256 归一请求 ID，支持原 ID 查询。查询、单请求和导出接口每页最多扫描 1 MiB、返回 200 条事件，并报告 `readErrors/health/partial`。文件追加、覆盖或过期等变动会使游标失效，单纯改名且文件身份与内容快照一致时可继续读取。[诊断存储实现](<src-tauri/src/wecom_diagnostics.rs>)
* [x] **双语UI与历史关联落地**：按请求/phase/status/time筛选、单请求、复制已加载摘要、JSON字符串经既有 `save_text_file` 原生对话框保存；普通页50、10页/500封顶，导出是独立有界单页而非所有已加载页。会话读取 `wecom_session_recent_page` 每文件256 KiB、合计8 MiB、目录枚举最多512项（最多512个文件）；只查询、不删除旧历史，新写入记录带requestId、旧无ID不猜。日志error与空态区分。
* [x] **请求级事件已接入**：ingress/policy/admission queued/phase_ended/model selection ACK/investigation/query账本/report validated与validation failed/model completion/final delivery prepared、enqueued、retry及retry_exhausted/platform delivery_ack。
* [ ] **统一business terminal语义与覆盖验收**：`phase_ended`只表示阶段结束，不等于success；request ended仅生命周期结束，细分结果查看phase。ACK不表示用户已读，累计stream更新若缺唯一对应证据，不标成最终送达。
* [ ] **source版本快照 / 自检拆分 / 证据质量A/B**：优先补源码与部署版本的可核查对应、分别报告通道/DSH/MCP/OAP自检结果，并固定模型、effort、问题、窗口、源版本采样质量与耗时；不增加排版模型轮次，引用/源码行匹配不提升为因果语义证明。
* [ ] **第三批首批并行与真实验收**：首批并行暂未启用；生产首次18预算低于20阈值的死分支已由公共入口回归钉住，现状仍串行，不声称提速。真实企微/OAP及源码/线上版本、因果语义仍待确认。

**最终本地验证**：观测点及重启竞态收尾后，Rust全量911通过、0失败、14忽略；最终 `npm run build` 通过（系统Temp文件锁经工作区临时目录解决）；差异检查通过。保留编译警告，未改版本或commit，未重启真实通道，真实企微/OAP与桌面视觉验收另计。

### 企微回复排版优化（2026-10-29）

* [x] 简短标题与完整业务ID分层；可读查询时间、同日压缩/跨日完整日期、UTC偏移和小数秒保真。
* [x] 摘要重点与普通原因正文分层，保持证据去重/预算/校验；不改自我介绍原文、不增加模型调用。
* [ ] 真实企微字体与手机端渲染人工验收；字体族和字号不由机器人控制。

### 企微日志查询日期修正（2026-10-29）

* [x] 月日/年月日/纯ISO日期及日期时刻解析；昨天/前天为自然日，近三天为滚动72小时。
* [x] 明确日期冲突、非法日期与未消费时刻残片拒绝查询；保留无时间默认4小时与引号关键词隔离。
* [x] 公共Mock OAP核对实际queryDuration与报告范围，非法日期零HTTP；真实查询复验另计，不仅修报告文案。

### 企微配置自我介绍与新对话问候（2026-10-29）

* [x] 问候/身份短句直接回配置介绍；新对话控制子句先重置当前作用域再处理剩余正文；业务混合句不误拦。
* [x] 重置会话锁与shared owner边界、清历史失败显式返回、正确查询缓存键；2000 Unicode字符前后端一致。
* [x] 配置正文至final帧发送接缝回归，包含换行/emoji及无模型准入；真实企微验收与运行实例更新另计。

### 企微卡住回归与可见收尾（2026-10-29，本地回归通过）

主代理已核对真实事件，详见 [卡住记录](<docs/wecom-stuck-20261029.md>)。私聊e6dad457在16:33:42已有214 evidence/partial/18HTTP，16:34:03与群聊238d0caa同时channel_changed取消，planning约19秒无输出，不是600秒超时。旧代际取消仅本地discard未finish为回归；随后“还没好吗”560959ac误进reuse会话的新模型任务，136.8秒/6tool/0正文，16:41:38被用户stop。

* [ ] **受控退役收尾（实现已落地）**：暂停ingress，冻结旧final、cancel/invalidate，共用2秒旧socket发送+flush后stop；socket_drained仅writer完成，不是ACK；已冻结final不覆盖。
* [ ] **配置语义比较（实现已落地）**：[channel_config](<src-tauri/src/wecom_channel_config.rs>)按解密归一后的字段hash区分noop/热更新/冷变更，前两者不因保存而退役；source=apply/restart/sync与changedFields只记字段名，不记敏感值。16:34:03具体触发source因旧日志缺失仍unknown。
* [ ] **状态路由及独立心跳（实现已落地）**：[progress](<src-tauri/src/wecom_progress.rs>)完整短句“进度/还没好吗/查到哪了…”先查状态、不新建模型任务；“任务状态”保持shared语义。内存256条、done后2h TTL、活跃不TTL淘汰，running优先queued；30秒独立心跳不被tool活动延期，正文开始后不覆盖。
* [ ] **单Bot租约与有界出站（实现已落地）**：[bot_lease](<src-tauri/src/wecom_bot_lease.rs>)同Windows用户/Bot share_mode(0)锁；旧安装版未采用锁仍可能冲突。[WS](<src-tauri/src/wecom_ws.rs>)64项Outbox、progress合并、final/flush边界、200ms本地pacing；platform_ack仅req关联，final_frame_unknown不冒充最终送达。
* [ ] **本轮回归与真实验收**：本轮Rust全量942通过、0失败、14忽略，前端build通过；真实复测仍待进行，真实进程未重启、用户会话未主动重发。22584开发版与26820安装版共存、6000 data conflict不证明同Bot双连或取消因果。优先完成退役/配置/短句/心跳/租约/队列边界回归，再做真实复测，不声称提速。

### 企微取消回复脱敏与证据去重（2026-10-29，本地通过、真实待验收）

* [x] **回复边界与本地回归**：移除 `redact_reply` 及编排/proto/report display全部回复脱敏，保留Markdown/HTML/control转义和内部diagnostic脱敏。完整业务ID、时间、地址、路径及必要字段保留，凭据/token、手机号也不自动遮盖；群内全群可见，不主动搜集无关秘密。双引擎继续完整缓冲至Done，排障报告/引用/源码校验、进度/审批、异常/取消、首次final冻结、宿主耗时、重试/history保持，不恢复未经验证token流。
* [x] **报告展示本地回归**：按证据ID全局每块只展示一次，共享6短引文/8块预算，后续claim只列refs，code补日志refs；严格识别后去框架前缀及服务/环境/实例包装，保留topic与必要原文，未知不删。纵向格式、摘要及高亮不变，不加polish；验证不改因果与源码/线上版本边界。
* **本轮本地验证通过、真实待验收**：`cargo test wecom_` 393通过/0失败/2忽略，最终 `cargo test` 全量954通过/0失败/14忽略，diff检查通过，保留既有unused/dead_code warnings。移除旧回复脱敏测试，因此不是上一轮957；957/0/14、397/0/2及前端build、942/911等仍为历史。本轮未改前端、未跑npm build、未重启/发版或真实企微验收，见 [最新回复边界](<docs/wecom-dsh-engine.md#取消回复脱敏与证据去重2026-10-29当前增量>)。

### 阶段 28：同会话多模型 + 图文对话 + 模型类型自动识别（P1）✅ 已完成（2026-10-27）

对标 DeepSeek Harness / Claude Code 后补齐三项用户明确需求，纯增量、不改权限模型。

* [x] **模型类型自动识别**：新纯函数层 `model_capability.rs`（名称规则库 + `cargo test` 9 例），命令 `infer_model_modality`；`list_provider_models` 每条带 `modality`（优先采信厂商 `/models` 的 capabilities，回落规则库）。模型广场「添加 / 编辑」表单把旧的「支持看图」单勾改成**自动 / 文本 / 图文三态**：选模型即按规则预填、自动态下保存前再兜底重算；`/models` 列表标注「文本 / 图文」标签。存储加 `vision_mode` 列（幂等 ALTER，旧库按旧 `vision` 回填意图）
* [x] **同一会话多模型轮级切换**：`AiHubTurn` 记 `modelId` / `modelName`；composer 切模型即作用于下一轮、历史不清空；答案气泡标注「由 X 回答」；降级到 fallback 时后端 `emit_done` 带 `usedModel` 如实标注
* [x] **图文对话打通**：放开 vision 硬门控——附图时当前模型不看图则自动切到会话里的看图模型（下一帧再发）或退化成文字占位；`turnsToMessages` 新增 `stripImages`，切到不看图模型时历史 `image` 块换成文字占位，保上下文不发无效图
* [x] **文档附件走文本层（M5）**：docx / pdf / xlsx / xls / csv / tsv 拖放、粘贴或选择后经新命令 `read_document_file`（复用 `agent_docs::read_document`）抽取文本层，当普通文本附件注入上下文（PDF 无 OCR，扫描件明确提示）；分模型用量台账经核对**早已实现**（`aiUsage.ts` 按 modelId + 设置页逐模型明细 / 走势），本轮补上 fallback 场景按真正回答模型归账
* [x] 可写子代理 + 图片 OCR 已在阶段 29 落地（见下）

### 阶段 29：可写子代理 + 图片 OCR（P2）✅ 已完成（2026-10-27）

天玑最后两项后续可选项，纯增量、不降低安全下限。

* [x] **可写子代理**：`task` 子代理在**编辑权限及以上**可用 `write_file / edit_file / run_command / delete_path / move_path`；fail-closed——只读 / 审查档即便开了开关也永不获得（`subagent_tools` + 单测 `subagent_write_is_fail_closed`）。写 / 命令 / 删除 / 移动复用父回合的 `conflict_block` → `tool_gate` → 审批卡 → `execute_tool`，删除进回收站并留字节快照、move 反向改名撤销，撤销与审批都挂父 `request_id`，审批 `action_kind` 加 `task:` 前缀隔离「以后都允许」记忆。禁嵌套。新设置 `agentSubagentWrite`（默认关，需先开只读子代理）。可写生效时给模型补一句系统提示纠正静态 task 描述。
* [x] **图片 OCR（方案 B：Tesseract）**：新 `agent_ocr.rs` + 命令 `ocr_image_file`，解析顺序 环境变量 → 打包 `resources/tesseract` → PATH，缺引擎明确报错不静默。附件 chip 的「识别文字」把图 OCR 成文本附件（纯文本模型也能读图里字），图片附件新带 `path` 供重读。打包槽位 `src-tauri/resources/tesseract/`（`bundle.resources` 已声明 + README 说明布局与许可；二进制不进 git，发布构建前放入）。
* [ ] 后续可选：扫描件 PDF→位图再 OCR（需 pdfium）；命令输出流式回灌

**成功标准**：编辑档开启后子代理能改文件 / 跑命令并触发审批、与主回合共用撤销；只读 / 审查档拿不到写；装了 Tesseract（或打包分发）时「识别文字」把截图里的字抽成文本附件，没装时明确提示。

**成功标准**：添加模型时类型默认正确、可手动锁定；同一会话用 A 问完切 B 接着问、历史与标注都在；给纯文本模型发图不再报错而是自动切看图模型或降级文字。
