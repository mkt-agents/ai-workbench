# 回答引擎配置适配优化（2026-12-11）

能力方案的引擎页提取为 `ImEngineSettings`，保留保存、版本冲突、完全权限和共享影响确认。显示引擎模型来源及当前权限的实际行为，DSH 审查档明确为工作区编辑加人工审批，不再暗示会执行天玑 AI 预审。

能力方案后续改为页内工作台：常用配置集中工作区／文档目录、引擎、型号、权限和并发上限，DSH镜像与工作区同步置于常用配置底部的维护折叠区，不再有独立高级设置；回答方式位于回答规则。自动目录与按型号探测逻辑不变，全局维护仍确认且不调用问答。详见[能力方案工作台](im-bot-platform.md#能力方案页内工作台2026-12-11)。

## 目录与型号能力

DSH 在存在绝对工作区路径时自动加载目录；精确工作区缓存命中可直接返回，不启动探针。内部数组标识优先显示目录名称，目录读取失败时本地解析为友好字符串。目录缺失和读取失败分别展示，保留原已保存型号。

`im_dsh_model_capabilities(profileId,model,workspacePath?)` 使用独立只读探针、不带 MCP、不调用 session/prompt，不使用运行账号的会话。只对明确型号调用 session/set_config_option，读取响应的 configOptions，返回 model/name/status/effort/checkedAt。模型拒绝或响应型号不一致时报错，不能回落其它型号。没有 configOptions 为 unknown，有配置但无可调 reasoning_effort 为 unsupported。请求完成后关闭探针进程，沿用目录探针历史复用机制。

思考选项仅取同型号的 supported 返回值，不猜 low/high/max。切型号和刷新清理旧能力，迟到结果不覆盖新引擎或型号。已有不匹配/未确认档位不被静默修改，显示原因和“改回模型默认”。相同型号在弹窗内缓存两分钟，手动刷新清理缓存。

天玑按固定/场景/默认模型解析线路，只对已有后端适配的 Anthropic 和 OpenAI reasoning 模型提供思考调节，其它线路禁用并说明原值保留。被移除的固定型号单独显示回落提示。切引擎不抹掉另一引擎的配置。

同步前确认本机共享 ACP 镜像影响，过程不重启运行会话、不提交问答。同步时阻止关闭/保存编辑器；目录探测状态与方案保存独立。

## 验证

- `node scripts/test-im-engine-models.mjs`：友好名称、自动型号回落、缺失型号、按型号限定档位、未确认原值保留。
- 浏览器夹具：自动目录、型号切换、无猜测max、不可调禁用、旧值提示/清除、天玑支持判断、目录失败重试、同步确认、迟到响应隔离、保存值保留、英文与800px固定操作栏；无执行IPC。
- Rust新增探测回归先失败后通过，覆盖指定模型、unknown/unsupported、模型拒绝、响应型号不一致，无session/prompt。
- 最新完整Rust单元目标运行 **1437通过、0失败、18忽略**（`.build-tmp/engine-full-tests.log`）。本机普通测试编译内存不足，使用 `cargo rustc --offline --lib --profile test -j 1 -- -C debuginfo=0` 编译同一测试目标；本机原/新测试程序均遇Common Controls加载问题，仅在忽略目录副本补入版本6清单后运行，没有修改系统或测试逻辑。原始失败与加载器诊断保存在忽略目录。
- 最新源代码 `cargo check --offline --manifest-path src-tauri/Cargo.toml --lib -j 1` 通过；前端完整构建、CSS token、型号辅助逻辑和原IM迁移回归通过。保留原unused/dead-code和体积提示；未请求真实模型、OAP或BOT。

目录和配置确认不是模型调用证明。实际本轮型号、思考与失败以运行记录为准；DSH运行时unsupported effort回落策略未在本次改变。

模型分组名称兼容旧 provider 配置的 UTF-8/GBK 误解码：仅对可无损反转且收缩为中文的名称修复，同时覆盖实时 ACP 目录与磁盘缓存；group ID、模型取值及正常中文保持原样。本机已损坏的 displayName 需先备份再修正，避免刷新重新带回乱码。
