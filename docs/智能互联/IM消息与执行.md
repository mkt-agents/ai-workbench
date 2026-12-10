# 智能互联：IM 消息与执行

> 基线：2026-12-09，`3d482c7cf12e9dcedc22e3323b8b4dd78a089c58`。返回 [工程导航](../README.md)。历史细节保留在 [企微引擎专题](../wecom-dsh-engine.md)。

## 职责与入口

侧栏 `im-bots` 归智能互联。后端分别注册企微长连接/编排、微信 iLink/编排模块，不将两平台描述成同一个传输协议。企微编排器持有 DSH 引擎、会话准入等状态；微信运行配置含 token、baseUrl、绑定用户、回答模式、文档目录和天玑配置。

证据：`src/lib/navStructure.tsx@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L110-L117`、`src-tauri/src/lib.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L38-L89`、`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L113-L137`、`src-tauri/src/weixin_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L14-L32`。

## 企微已确认的执行与回写链

`handle_msg` 是入站分派入口；编排过程进行会话与执行准入，再处理媒体、构造引擎请求。天玑分支通过 `agent_run` 执行，并用 agent bridge 把终稿/错误回写原 stream；DSH 分支消费 `DshEvent::Update/Permission/Done`，不是直接复用桌面 WebView。

- 入站与 DSH 事件分支：`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L249-L255`、`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1419-L1428`、`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1504-L1513`、`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1555-L1564`
- 天玑调用与终稿历史：`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L2167-L2189`

全局执行名额不足时终结回复“当前全局并发已满”，终止预取媒体；拿到名额后登记 requestId 与审批归属。清理器释放该回合的 owner、输出目标和待处理审批，避免下一轮误接旧确认。共享任务结束会取消代理请求。模型错误或事件流意外关闭时只发送中断说明，不把未完成正文当正式答案；已有终稿可写入回复历史。

证据：`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L900-L959`、`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L2152-L2189`。

## 微信已确认的传输链

`spawn_loop` 设置运行状态 → `poll_loop` 加载本地 cursor → 按配置创建 `IlinkClient` → `get_updates`。成功后重置重试退避；服务端错误码 `-14` 显示需重新扫码并退出轮询；客户端初始化失败保存 last_error，等待 3 秒继续。`ret=-14` 同样停止轮询并提示重新扫码。其它服务端业务错误等待 2 秒再试，传输错误从 500ms 指数退避到最多 8 秒。非空更新游标先保存，再逐条处理消息；这段源码不能证明端到端恰好一次投递。循环退出后 running 置 false。该通道不是企微 WebSocket 的别名。

证据：`src-tauri/src/weixin_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L53-L125`。

## 配置、数据流与集成边界

- 企微使用的模型/媒体能力属于编排配置；`accepts_images` 是独立判定，不把“有图片落盘路径”等价于“模型收到了图片块”。本轮仅定位其判定入口及调用点，未重放真实图片消息。
- 代理权限由共享策略决定；审批桥接拥有回合归属，不能把群内任意文本当成同一用户的审批。
- 逆向工程的生成/质检/通知有独立模块与 IPC，不应从旧 `wecom_docgen` 命名推断当前所有文档任务都从企微触发。

证据：`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L96-L106`、`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L1008-L1029`、`src-tauri/src/wecom_orchestrator.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L2192-L2199`、`src-tauri/src/agent_policy.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L63-L118`、`src-tauri/src/lib.rs@3d482c7cf12e9dcedc22e3323b8b4dd78a089c58:L811-L828`。

## 2026-12-10 增量边界

本轮 `a9215020a4c5ef2196ab7be5f3feaebffa090b10` → `ac181fd82e046b52d858fc0087f8be4bc898c035` 中，企微编排、IM 公共回答、天玑 API 与旧企微文档入口的 AgentRunRequest 均只移除空 apps 字段；未发现这些调用点新增传输协议、会话准入或回写链。它们调用的共享代理重试规则已变化，见 [天玑重试与备用模型](../AI助手/天玑与模型执行.md#原线路重试与备用模型)，不把移除空字段当业务新功能。默认智能互联顺序现为逆向工程、IM 机器人。

证据：`src-tauri/src/wecom_orchestrator.rs@ac181fd82e046b52d858fc0087f8be4bc898c035:L2017-L2025`、`src-tauri/src/im_answer.rs@ac181fd82e046b52d858fc0087f8be4bc898c035:L146-L153`、`src-tauri/src/tianji_api.rs@ac181fd82e046b52d858fc0087f8be4bc898c035:L560-L567`、`src-tauri/src/wecom_docgen.rs@ac181fd82e046b52d858fc0087f8be4bc898c035:L3076-L3083`、`src/lib/navStructure.tsx@ac181fd82e046b52d858fc0087f8be4bc898c035:L116-L124`；这些文件的 base→固定提交差异仅上述请求兼容变动（导航文件另有其它分组变化）。

## 待核实

本轮未向企微、微信发送消息，未验证公网连接、真实多 bot 竞争、审批重放或日志查询后端。SkyWalking/业务 API 到具体业务微服务的调用关系尚未沿目标服务源码确认，统一记为待核实，不从模块名生成跨服务拓扑。
