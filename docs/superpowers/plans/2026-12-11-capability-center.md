# 统一能力中心实施记录

用户已批准：AI 工作台下模型广场后新增能力中心，统一列表和详情管理技能、连接器、第三方 MCP，独立次级页管理对外授权。BOT 页保留账号/方案/运行；其他入口只选用资源与跳转管理。资源身份/原存储保留，不启动未运行 BOT；影响查询真实、删除与解绑原子、保存按资源提交且校验版本。

## 任务

- [x] 统一资源 API：读取快照/使用关系、按类型保存删除、检查与 MCP 测试、仅更新受影响已运行账号。
- [x] 能力中心：统一搜索筛选列表、右侧类型详情、草稿保存、添加与导入、对外授权、窄窗与双语。
- [x] 原入口：侧栏/路由、BOT 瘦身、天玑 MCP 摘要跳转、共享资源选择器、逆向工程技能选择与返回。
- [x] 验证：类型构建/CSS、Rust 回归、浏览器列表编辑/路由/窄窗/无隐式启用与文档。

## 协作接口

类型 `src/lib/capabilities/types.ts`。

- `capability_snapshot(workspacePath?:string)->CapabilitySnapshot`：workspace 必有（原数据初始化但不 apply），skills 为当前作用域发现目录，mcpServers 原表，checks 最近检查，usages keyed `skill:<name>` / `connector:<id>` / `mcp:<id>`。
- `capability_save(req:CapabilityMutation)->CapabilityMutationResult` 与 `capability_delete(req)`：expectedRevision 为 workspace revision，MCP 可额外校验 expectedUpdatedAt；删除引用需 detach=true。snapshot 结果带新版本，application 逐项返回 applied/failed/notRunning；保存不启动未运行账号。
- `capability_check(kind,id)->CapabilityCheck`：connector 只验证配置，MCP 列工具，skill 检查来源存在；验证绑定配置 fingerprint，不把旧通过结果套新配置。
- 前端 `src/lib/capabilities/store.ts`：`useCapabilityStore` state `{snapshot,resources,loading,busy,error,application}`，methods `load(workspacePath?)`,`save(req)`,`remove(req)`,`check(kind,id)`；前端纯统一目录在 `catalog.ts`。
- UI 入口 `src/components/CapabilityCenter.tsx`；资源详情 `src/components/capabilities/CapabilityDetail.tsx` props `{resource,snapshot,onSave,onDelete,onCheck,onRefresh,onNavigate}`；`onSave(resource)` 传具体类型实体，`onDelete()`/`onCheck()` 无参；详情自身处理草稿/技能导出与复制，父层负责影响确认与版本请求。
- 导航工具 `src/lib/capabilities/navigation.ts`：`openCapabilityCenter({kind?,id?,view?:'resources'|'grants',action?:'skill'|'import-skill'|'connector'|'mcp',returnTo?})`；`navigateCapabilityRoute(route)` 同窗 hash，保留 returnTo。共享选择器由主代理创建。

## 边界

原分支 codex/im-platform；现有 Cargo.toml 本地状态无文本 diff，保留不覆盖。不增加传输协议、不连接真实 BOT/模型/业务 API，只用本机 fixture/mock 测试。

最终结果：Rust 1417通过/0失败/18忽略；前端构建、CSS、目录/格式/迁移回归、浏览器夹具通过。详见 docs/capability-center-validation.md。
