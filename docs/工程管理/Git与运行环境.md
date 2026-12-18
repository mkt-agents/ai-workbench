# 工程管理：Git 与运行环境

> 基线：2026-12-09，`3d482c7cf12e9dcedc22e3323b8b4dd78a089c58`。返回 [工程导航](../README.md)。

## 职责与入口

当前「工程管理」依次为「代码仓库」（原 Git 管理）和 [逆向工程](逆向工程文档.md)；「环境变量」（运行时切换）归「系统工具」。本篇仍共同说明 Git 与运行环境。路由 ID 沿用 `git`、`reverse-docs`、`runtime`；默认分组的变化不等于 IPC 或运行时切换逻辑变更。导航证据：`src/lib/navStructure.tsx@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L109-L145`。

Git IPC 的前端薄封装集中在 invocations；Rust 将 stage/unstage、commit、push/pull、创建/切换分支等操作交给阻塞工作线程，避免在异步命令线程执行 Git 进程等待。

证据：`src/lib/navStructure.tsx@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L100-L108`、`src/core/store/invocations.ts@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L495-L500`、`src-tauri/src/git_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L2698-L2725`、`src-tauri/src/git_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L2932-L3005`。

## Git 数据与错误边界

仓库绑定与身份是本机元数据，经 `storage.repoConfigs` 映射到 `git_repo_configs`；真实仓库状态不是该表的镜像，运行操作仍需要读 Git。路径、账号 ID、用户名、邮箱与时间戳分列保存。

合并冲突是写操作边界：push、pull、switch 的同步实现调用 `git_merge::ensure_repo_clear`；fetch/publish 远端分支的语义不同，不应把“读取或更新远端引用”一概描述成切换工作区。具体网络可达、凭证以及远端是否接受推送属于 Git 执行结果，业务元数据保存成功不代表远端完成。

证据：`src/core/storage.ts@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L72-L95`、`src-tauri/src/git_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1493`、`src-tauri/src/git_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1656`、`src-tauri/src/git_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1869-L1898`、`src-tauri/src/git_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1940`。

## 变更报告的已确认调用链

`invokeCollectTestReport` → `collect_test_report` → `scope_of` 解析基准/提交数/日期 → `collect_sync` 静态采集 → 分配 reportId → 缓存报告与有界 patch → 按需 AI 步骤消费同一 ID。命令名保留 test_report 不等于执行测试。报告缓存是进程内 16 条 FIFO，重启或淘汰后要重新采集。

多仓 `collect_folder_report` 为每仓独立采集，汇总行带 error；单仓错误或没有变更不会让其它仓结果一起消失。它发 `test-report-collect-progress` 进度，AI 使用合并 reportId，而不是临时重新取一份不一致 diff。

证据：`src/core/store/invocations.ts@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L574-L586`、`src-tauri/src/report_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L96-L135`、`src-tauri/src/report_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L557-L729`。

报告与自动化测试管理要分开理解：旧测试运行、场景、漏洞扫描数据表已在 setup 清理。旧文档的测试通过数不是报告产生的覆盖率，更不是本轮逆向文档执行结果。

证据：`src-tauri/src/lib.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L488-L504`。

## 运行环境的配置与切换链

`invokeSwitchRuntime` → `switch_runtime` → 阻塞线程 `switch_runtime_sync` → 读取环境快照/已发现版本 → 查找目标 → 计算变更计划 → 必要时先改系统范围 → 再写用户范围 → 同步广播环境变更 → 按注册表校验 PATH 解析结果。

- 目标必须匹配已发现运行时的 path/bin_path，未发现先提示刷新或手动添加。
- 需要提升权限时先从系统 PATH 摘除已知运行时及相关系统 HOME 项，再写用户 PATH。系统操作取消/失败时用户范围保持原样，返回 `verified=false` 与“未修改”说明。
- 用户范围写入可能在系统范围成功后失败，此时明确提示部分已改，验证标记为 false；这不是跨注册表操作的原子事务。
- 桌面快捷方式继承资源管理器的环境。切换返回前同步广播 `WM_SETTINGCHANGE("Environment")`，每个窗口最多等 250 毫秒。若广播调用失败，会提示用版本卡片的终端按钮验证。已有的终端和 IDE 仍使用启动时继承的环境。
- 支持 Node/JDK/Maven/Python 的结果描述；安装下载的版本字符串先校验，下载 URL 由后端构建。

证据：`src/core/store/invocations.ts@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L660-L662`、`src-tauri/src/runtime_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1781-L1879`、`src-tauri/src/runtime_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1914-L1926`、`src-tauri/src/runtime_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1970-L1979`。

## 2026-12-10 增量：代码仓库浏览与提交反馈

比较 `a9215020a4c5ef2196ab7be5f3feaebffa090b10` → `ac181fd82e046b52d858fc0087f8be4bc898c035`。默认侧栏显示名现为「代码仓库」，页内统一仓库总览、变更提交、变更分析；未改运行环境切换及 Git 后端命令。名称证据：`src/locales/zh-CN/navigation.json@ac181fd82e046b52d858fc0087f8be4bc898c035:L13-L15`。

### 工作区、搜索与批量作用范围

仓库总览从卡片列表改为工作区导航与紧凑状态行。共享分组把与工作区根相等的仓库也归入工作区，优先匹配最长根目录；未归属的仓库各自成为独立入口，不再汇总“其它仓库”。Windows 扩展路径前缀统一后比较，UNC 保留服务器/共享路径。

`buildRepoBrowser` 先选范围 → 名称/路径/分支/身份的多词搜索 → 算各状态计数 → 状态筛选与排序 → visiblePaths。新增“需处理”包含身份缺项或不符、非 Git 路径、读取错误、进行中的合并等操作及冲突；当前仓优先，其次需处理、未提交、待同步。

批量动作的输入是选中路径与 visiblePaths 的交集。搜索/状态筛选保留隐藏勾选但不把它们带入执行；实际换工作区会清空勾选，重复点当前范围保留，批量期间禁止换范围。旧 identity 筛选迁为需处理，旧 other 范围按当前仓/唯一独立仓回落，否则全部。

对比与证据：`src/core/repoGroups.ts@a9215020a4c5ef2196ab7be5f3feaebffa090b10:L1-L49` → `src/core/repoGroups.ts@ac181fd82e046b52d858fc0087f8be4bc898c035:L1-L65`；`src/core/pathUtils.ts@ac181fd82e046b52d858fc0087f8be4bc898c035:L1-L13`、`src/core/pathUtils.ts@ac181fd82e046b52d858fc0087f8be4bc898c035:L32-L50`；`src/core/repoBrowser.ts@ac181fd82e046b52d858fc0087f8be4bc898c035:L8-L53`、`src/core/repoStatus.ts@ac181fd82e046b52d858fc0087f8be4bc898c035:L46-L94`；页面接入 `src/components/GitReposPage.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L287-L301`、`src/components/GitReposPage.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L338-L343`。

### 提交操作与刷新链

提交区域收敛为单一提交按钮，可勾“提交后推送”；Ctrl+Enter 同样尊重此选项，Shift 仍可触发推送，输入法组词中不执行。身份选择集中到工具栏，文件、差异与说明在窄窗按任务区切换。推送与冲突处理的既有后端规则不因按钮重排改变。

手动刷新（工具栏与空态入口）现在调用 `refresh({force:true})`，立即显示加载，重读仓库列表/工作区 → `refreshRepos(withStatus:true,force)` → 共享快照 → 更新摘要、文件及选择 → 当前文件仍在变更中则重读 diff。文件消失/暂存分组变化会关闭旧预览；范围切换排除当前预览仓库时同时关闭差异弹窗。closeDiff 递增代次并清理引用，迟到的 diff 响应不回填。自动刷新仍可沿用缓存。

成功展示“已刷新仓库状态”，逐仓错误汇总提示，加载/IPC 异常不再静默吞掉。注意：diff 重读自身捕获错误并把错误文本写入差异区，因此仓库刷新完成提示不等于差异内容读取成功。

证据：`src/components/CommitChangelist.tsx@a9215020a4c5ef2196ab7be5f3feaebffa090b10:L594-L667` → `src/components/CommitChangelist.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L550-L622`；预览失效 `src/components/CommitChangelist.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L444-L466`、`src/components/CommitChangelist.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L495-L502`；手动入口 `src/components/CommitChangelist.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L1988-L1997`、`src/components/CommitChangelist.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L2183-L2194`；快捷键/推送选项 `src/components/CommitChangelist.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L1807-L1825`、`src/components/CommitChangelist.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L2456-L2488`。

### 变更分析入口

分析树沿用同一工作区/独立仓分组，新增搜索及窄窗范围选择；没有已选目标时可采用当前有效 Git 仓。单仓入口直接分析该仓，多仓工作区选择有效 Git 路径集合；报告界面集中为概览、文件、AI 三视图，仍是静态采集而非运行测试。

证据：`src/components/GitReportsPage.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L64-L82`、`src/components/GitReportsPage.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L177-L182`、`src/components/TestReportPanel.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L969-L1000`。

## 待核实

本轮没有发起 Git 写操作、联网拉推、UAC、运行时安装或修改环境变量。已核实的是静态分派与失败分支，不代表当前机器上的远端或 PATH 已完成切换。
