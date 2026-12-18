# 统一能力中心

能力中心位于「AI 工作台」，默认紧随「提示词库」，路由 `capability-center`。两个一级入口为「能力资源」和「对外授权」。前者维护技能、业务连接器、接入的第三方 stdio MCP；后者管理外部客户端调用本机能力的授权，二者不混用配置或凭据。返回 [工程文档导航](README.md)。

## 使用与界面

统一列表提供全文搜索、类型数量、来源、状态和工作区筛选；搜索匹配名称、说明及已检查的工具名称。右侧详情包含配置、提供能力和使用位置。首次不自动选择资源，800px 窄窗切为列表/详情两级。搜索和选中项属于 UI 偏好，仅保存到 `capability-center-ui`。

界面优化后，搜索、类型和可折叠筛选都集中在左侧资源栏，详情保持完整高度；窄窗由容器宽度切换为前后两级。`/` 聚焦搜索，Escape 清空关键词，列表支持上下键定位与 Enter 打开。筛选未包含当前详情时保留草稿并显示提示；撤销修改需要确认，凭据替换中的临时文本也会清除。详情底部固定保存栏区分草稿、已保存和新建状态，配置检查收进独立状态块，工具参数采用适当高度。

技能状态为可用、停用或来源文件缺失；连接器只表示已配置/待完善/检查失败；MCP 为未检查/已验证/停用/失败。“已验证”附带最近时间，不表示常驻在线。配置指纹改变后旧验证失效。

编辑使用草稿与明确保存。内置技能正文只读，可复制；自定义技能保存 SQLite；项目/全局文件技能保存原文件并保留 YAML 元信息。标准 SKILL.md、MCP `mcpServers` JSON 可导入；不支持的 HTTP/SSE/env 字段会明确拒绝，不静默丢失。MCP 导入有多个条目时逐个选择保存，避免未检查的服务批量启用。

连接器凭据提供保留、替换、清除。保留不把明文填回输入框，替换先明确采用新值，清除需确认再保存。检查连接器只做本机必填项、URL、时区和密钥解密校验，不发送通知或业务请求。MCP 测试由用户手动触发，启动独立进程只做 initialize 和 tools/list，结束后关闭，不调用业务工具。

## 管理与使用分离

- IM BOT 页仅保留机器人、能力方案和运行记录，资源在能力中心维护。旧技能/连接器/MCP Tab 地址映射到相应资源筛选/对外授权。
- BOT 方案使用共享资源选择器。已绑定但缺失的资源显示原因并可解除引用；项目技能按工作区过滤。
- 天玑设置保留 MCP 使用开关和启用数量，管理按钮进入能力中心。天玑开关只控制桌面使用，BOT 按其显式资源绑定执行。
- 逆向工程共享技能目录，项目设置 → Agent 能力按 `mcpServerIds` 选择 MCP 服务。已启用总开关的旧项目首次读取时固化当前启用且配置完整的服务 ID。工具检查和派发仅接受服务显式标注 `annotations.readOnlyHint=true` 的工具，DSH 通过 `--docgen-readonly-mcp` 桥接，调用时复核服务配置与工具声明。删除已绑定服务会同时移除项目引用。
- 带未保存设置跳转管理时明确确认放弃；返回方案或项目设置使用稳定 ID 深链。能力中心自身的资源切换、离开和保存期间都有草稿保护。

## 数据与并发

保留原 `im_workspace` 中技能/连接器、`mcp_servers` 行和 `im_mcp_grants`，不重建资源身份。原 IM 内两个重复管理组件删除。`capability_commands` 为唯一新资源写入边界：

| IPC | 行为 |
|---|---|
| `capability_snapshot(workspacePath?)` | 读取资源、真实配置引用、最近检查、缺失来源路径；不启动 BOT |
| `capability_save(req)` | 按类型保存单项资源，返回新快照和运行应用结果 |
| `capability_delete(req)` | 检查影响范围，显式 detach 时在同事务删除与解绑 |
| `capability_check(kind,id,workspacePath?)` | 本机配置验证或隔离 MCP 列工具 |

`CapabilityResourceSummary` 是列表展示模型，写操作仍使用具体类型。保存与删除校验 workspace revision；MCP 额外校验更新时间，文件技能必须校验打开时的内容指纹，拒绝外部编辑造成的旧草稿覆盖。文件写入和 DB 提交失败时尝试恢复原始字节。检查指纹不包含明文解密内容。

引用来自当前方案、账号、天玑开关、逆向文档配置和有效外部授权；页面标注“可选用”与“已配置引用”，不把目录索引当已执行。删除资源时清理关联方案、显式连接器授权和自定义文档技能引用。事务失败不提交一半。只更新受影响且实际运行的 BOT；已启用但未运行、自然停止或连接失败的实例不因保存资源而启动。应用失败逐账号报告，资源保存成功与运行应用成功分开显示。

当前技能身份沿用 name。项目/全局/内置同名遵守原覆盖规则，全部目录保持确定性，选择具体工作区可查看该作用域实际来源；没有增加第二份同名技能 ID。来源缺失根据实际路径存在性判断，不把当前筛选未发现当缺失。

## 实现入口与验证

页面在 `src/components/CapabilityCenter.tsx`，类型编辑器及选择器在 `src/components/capabilities/`；前端目录、状态和导航在 `src/lib/capabilities/`。后端在 `src-tauri/src/capability_commands.rs`，运行更新复用原热/冷配置机制。样式 `capabilities.css` 追加在总样式末尾，双语使用独立 capabilities namespace。

验证命令：

```text
npm run build
npm run check:css
node scripts/test-capability-center.mjs
node scripts/test-capability-formats.mjs
node scripts/test-im-platform.mjs
cargo test --offline --manifest-path src-tauri/Cargo.toml
```

浏览器使用本机 Vite/Playwright/Edge 夹具验证统一列表、草稿保留/放弃、影响确认、凭据保留、MCP 工具检查与搜索、删除解绑、新建、对外授权、深链、英文和800px布局。Rust 回归覆盖真实 SQLite CAS/事务回滚、文件来源冲突、停止实例跳过、共享技能消费、隔离 MCP 协议，不连接真实 BOT 或业务服务。构建仍保留既有大包/静态动态导入及 unused/dead-code 提示。
