# IM BOT 通用能力平台实施记录

已批准设计：企微与微信多账号，共享能力方案；统一机器人、能力方案、技能库、连接器、运行记录、MCP 接入。能力组件在应用内直接调用，并通过依赖后台应用的本地 stdio MCP 对外提供工具与方案任务委托。飞书、钉钉仅预留通道适配接口，已有通知 Webhook 保留。

## 约束

- Windows、本机 SQLite、DPAPI 凭据；沿用现有四档权限、审批、取消、报告校验和企微终稿语义。
- 每个 BOT 独立凭据、准入、会话、并发、游标与运行状态。共享方案不共享运行状态。
- 资源按请求显式绑定，不能回落第一台企微 BOT。
- 业务能力迁移保持已有企微行为；微信只开放已实现的私聊文本协议能力。
- 不改版本，不主动连接生产 BOT、发送消息或发布。

## 任务与验收

- [x] 数据：统一类型、SQLite workspace 原子存储与幂等迁移；Zustand 管理业务数据，localStorage 仅保留 UI 偏好。旧账号各生成独立方案，微信快照实际配置。
- [x] 运行：通道标准消息与输出接缝，复用企微成熟调度/双引擎/审批/会话，微信多账号接入且接收不被模型任务阻塞；通道化身份与资源解析。
- [x] 界面：统一六入口，BOT 管理、方案编辑、影响范围、连接器、技能、运行记录与 MCP 配置，双语、主题 token、窄窗与键盘支持。
- [x] 技能与 MCP：兼容旧技能和标准 SKILL.md，提供内置任务技能；授权范围内的工具与长任务委托、本机桥接、状态与撤销。
- [x] 集成：启动迁移与运行应用、兼容旧入口和逆向文档、功能登记表、全量验证和独立审查。

## 协作接口

前端业务模型在 `src/lib/im/types.ts`。统一配置存储命令 `im_workspace_load` / `im_workspace_save(workspace)`；workspace 为 JSON，revision 用于并发写保护。前端通过 `src/lib/im/store.ts` 的 `useImStore` 加载/保存。

运行命令 `im_runtime_apply(req)`，`req.workspaceRevision` 必须匹配 SQLite 当前版本；`req.bots` 每项为 `{accountId, channel, profileId, profileRevision, config, weixin?}`，其中 `config` 是现有 `WecomApplyRequest`（脱离企微凭据时仍含完整引擎/权限/上下文/资源），`weixin` 为 `{botToken,botId,userId,baseUrl}`。`im_runtime_status()` 返回 `{bots:[{accountId,channel,profileId,state,detail,lastError,activeJobs,waitingJobs,maxJobs,sharedTasks,connectedMs,engine}],...}`。`im_runtime_restart(accountId)`；委托能力 `im_task_start(req)` / `im_task_status(runId)` / `im_task_cancel(runId)` 在后台复用同一内核。

旧命令保留适配。技能与 MCP 后端放 `im_services.rs` 等独立模块，数据存储放 `im_workspace.rs`，运行接入放 `im_runtime.rs` 等模块；最终 `lib.rs` 统一注册由主代理完成。

## 当前进度

- 工作树：`C:/Users/18252/.codex/worktrees/im-platform/ai-workbench`，分支 `codex/im-platform`。
- 实施完成：六入口、双通道多账号、共享方案与能力、技能、MCP、迁移恢复与文档已落地。
- 全量验证、浏览器夹具和独立审查记录见 `docs/im-platform-validation.md`。
