# 智能互联：IM 消息与执行

> 2026-12-18 静态核对，源码 `5bebb6f41afd0058ee7d8c247c2a6304909fd469`。返回 [工程导航](../README.md)；配置结构、迁移和新增通道见 [IM BOT 平台](../im-bot-platform.md)。

## 入口与权限来源

「智能互联 → IM 机器人」对应 `im-bots`。`ImBotPage` 只管理账号、能力方案和运行。技能、业务连接器、接入的第三方 MCP、对外授权改由 [能力中心](../capability-center.md) 维护。

- `im_workspace` 是当前 IM 配置源，旧 `wecom*` / `weixin*` 设置只用于迁移。机器人各自持有凭据、准入和通道状态，显式选择要绑定的能力方案。
- `im_config::build_profile_request` 按方案读取工作目录、权限、模型和资源。使用同一方案不等于共享账号身份；新请求不会继承桌面当前选中的仓库，也不借用第一台机器人的资源。
- 读取配置或资源目录不启动 BOT。资源变更只应用到受影响且实际运行的实例；配置保存和逐账号应用分别报告。修改通道身份和方案资源的影响范围不同。

证据：`src/components/ImBotPage.tsx@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L13-L49`、`src-tauri/src/im_workspace.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L6-L40`、`src-tauri/src/im_config.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L54-L122`、`src-tauri/src/im_runtime.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L639-L730`。

## 两种传输，共享执行

| 通道 | 入站 | 回写边界 |
|---|---|---|
| 企微 | 长连接接收回调，进入 `wecom_orchestrator::handle_msg`；保留配对、群聊与媒体处理 | 按原回复流和审批归属回写；图片进入模型还取决于所选模型的能力 |
| 微信 | `im_runtime::poll_weixin` 用 iLink 和本地游标轮询；按账号绑定过滤发送者，只归一化受支持的私聊文本，再进入同一编排器 | 通过原发送者与 `context_token` 回写；长任务和审批不阻塞后续轮询 |

微信传输错误指数退避，业务错误 `-14` 停止轮询；消息分派后保存游标，不据此承诺恰好一次投递。这里的企微与微信共享的是会话、并发准入、审批与模型调度，不是传输协议。

共享编排根据能力方案选择天玑或 DSH。前者用 Agent 事件桥接输出和错误，后者消费 ACP 引擎事件（更新、审批、完成）；二者都不使用桌面 Harness 子 WebView。微信与企微按各自适配器发送反馈。排障先核对运行记录对应的机器人与方案、回复目标和终止原因，再看模型事件；局部输出不等于完整交付。

证据：`src-tauri/src/im_runtime.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L169-L219`、`src-tauri/src/im_runtime.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L284-L345`、`src-tauri/src/im_runtime.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L374-L455`、`src-tauri/src/wecom_orchestrator.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L1453-L1472`、`src-tauri/src/wecom_orchestrator.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L2074-L2135`。

## 本机 MCP 与逆向工程边界

`--im-mcp` 是外部本机客户端的 stdio 桥，GUI 侧用 Windows 本机命名管道和显式授权校验，不是公网监听。能力方案委托可以使用方案资源，但不会变成某台机器人的身份。逆向工程有独立的项目配置和交付流程；从 IM MCP 生成隔离预览不是重用桌面正式文档交付。

证据：`src-tauri/src/main.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L42-L46`、`src-tauri/src/im_mcp.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L390-L422`、`src-tauri/src/im_mcp.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L1287-L1319`、`src-tauri/src/im_mcp.rs@5bebb6f41afd0058ee7d8c247c2a6304909fd469:L1383-L1410`。

## 历史与待核实

旧版 `weixin_orchestrator.rs`、`im_answer.rs` 已不在现行调用链中；旧协议、诊断及迁移背景见 [企微引擎专题](../wecom-dsh-engine.md)、[引擎适配](../im-engine-adaptation.md) 和 Git 历史。本轮未向真实通道发送消息，不确认线上并发、审批回写、模型兼容、旧库迁移或投递成功率。
