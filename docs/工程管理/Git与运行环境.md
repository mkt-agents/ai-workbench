# 工程管理：Git 与运行环境

> 基线：2026-12-09，`3d482c7cf12e9dcedc22e3323b8b4dd78a089c58`。返回 [工程导航](../README.md)。

## 职责与入口

工程管理默认包含环境变量（运行时）与 Git 管理两个入口；2026-12-09 增量将逆向工程移至智能互联，本篇继续维护 Git 与运行环境，逆向工程专题保留原文档路径。此次仅调整默认入口归组，未改 Git 命令或运行时切换逻辑。对比证据：`src/lib/navStructure.tsx@83a641395b0b2d6ea2cca13e799eeccf06e71613:L100-L117` → `src/lib/navStructure.tsx@a9215020a4c5ef2196ab7be5f3feaebffa090b10:L100-L117`。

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

`invokeSwitchRuntime` → `switch_runtime` → 阻塞线程 `switch_runtime_sync` → 读取环境快照/已发现版本 → 查找目标 → 计算变更计划 → 必要时先改系统范围 → 再写用户范围 → 广播环境变化 → 验证实际解析结果。

- 目标必须匹配已发现运行时的 path/bin_path，未发现先提示刷新或手动添加。
- 需要提升权限时先从系统 PATH 摘除已知运行时及相关系统 HOME 项，再写用户 PATH。系统操作取消/失败时用户范围保持原样，返回 `verified=false` 与“未修改”说明。
- 用户范围写入可能在系统范围成功后失败，此时明确提示部分已改，验证标记为 false；这不是跨注册表操作的原子事务。
- 支持 Node/JDK/Maven/Python 的结果描述；安装下载的版本字符串先校验，下载 URL 由后端构建。

证据：`src/core/store/invocations.ts@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L660-L662`、`src-tauri/src/runtime_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1781-L1879`、`src-tauri/src/runtime_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1914-L1926`、`src-tauri/src/runtime_commands.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1970-L1979`。

## 待核实

本轮没有发起 Git 写操作、联网拉推、UAC、运行时安装或修改环境变量。已核实的是静态分派与失败分支，不代表当前机器上的远端或 PATH 已完成切换。
