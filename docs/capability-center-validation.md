# 能力中心交付验证（2026-12-11）

基于 `codex/im-platform` 的 IM 平台提交继续开发。资源保留原有 ID、技能名称、SQLite 与 DPAPI 凭据，没有运行配置迁移或启动真实 BOT 的验收操作。本轮不改版本、不发版、不合并主分支。

## 最终自动检查

| 命令 | 结果 | 本机证据（忽略目录） |
|---|---|---|
| `cargo test --offline --manifest-path src-tauri/Cargo.toml` | **1417 通过、0 失败、18 忽略**；main/doc tests 通过 | `.build-tmp/capability-verified-rust.log` |
| `npm run build` | TypeScript 与 Vite 通过 | `.build-tmp/capability-final-frontend.log` |
| `npm run check:css` | 通过 | 命令输出 |
| `node scripts/test-capability-center.mjs` | 状态、引用、搜索、检查失效、旧路由映射通过 | 命令输出 |
| `node scripts/test-capability-formats.mjs` | SKILL.md/MCP 导入、来源隔离、Windows 参数与拒绝不支持字段通过 | 命令输出 |
| `node scripts/test-im-platform.mjs` | 原迁移与绑定回归通过 | 命令输出 |
| `git diff --check` | 通过 | 命令输出 |

capabilities 新 namespace 中英文 225 个键一致；修改的 imBot/settings/navigation 键一致。reverseDoc 原文案沿用英文复数键差异，本轮新增键均对应。

## 后端覆盖

- 原 MCP 行身份映射、实际方案/BOT/外部授权引用；连接器删除显式解绑与事务回滚。
- workspace CAS、MCP 更新时间和文件内容指纹 CAS；文件被其它编辑器修改后拒绝旧草稿。
- 文件技能编辑保留完整正文与 YAML 元信息，DB 提交失败恢复原文；停用不改来源正文。
- 密钥省略保留、空字符串清除、替换加密；检查结果不回显密钥，指纹改变后原检查无效。
- MCP 独立进程只有 initialize、notifications/initialized、tools/list，关闭后不进入运行池；模拟进程协议确认没有 tools/call。
- 仅更新实际运行的相关 BOT；停止微信轮询或停止通道不因资源保存重启，冷重启失败无孤儿运行实例。
- 天玑和逆向工程实际读取统一技能及停用状态；桌面 MCP 使用开关不再影响显式绑定服务的 BOT 方案。
- 提交后广播资源变化事件；天玑窗口重新读取工具与技能，窗口聚焦另有刷新。

上述关键行为采取先失败再实现的定向回归，最终包含在全量数字中。

## 浏览器与交互证据

Browser 插件未提供，使用已安装 Playwright + Edge，Vite `127.0.0.1:1438` 的本地模拟 IPC 夹具，不连接生产服务。

- 1440×1000：统一目录及初始空详情；选择后编辑技能/连接器，明确保存，显示被影响方案和 BOT。
- 凭据保留原密文、草稿取消离开后内容保留、确认放弃后切换，版本化保存，显式解绑删除。
- MCP 手动检查后查看工具、按工具名搜索；新建 MCP；对外授权次级入口。
- 800×650：列表/详情切换，无横向溢出；深链定位与返回来源，英文和玻璃主题正常，无框架错误层及 pageerror。
- 真实 App 路由函数内存测试：保存查询参数、草稿拒绝离开恢复原地址、允许离开和快速跳转最新目标生效。
- 状态层异步回归：较早的加载结果不能覆盖较新的保存版本。

脚本：`.build-tmp/capability-flow.mjs`、`capability-edges.mjs`、`capability-layout.mjs`、`capability-store-test.mjs`；截图 `capability-desktop.png`、`capability-detail.png`、`capability-narrow.png`、`capability-en-narrow.png`、`capability-glass.png` 等。均为本机虚构资源夹具，不能当作真实业务连通性证明。

## 限制与后续验收

现有 Rust unused/dead-code、Vite 大包与静态/动态导入提示仍保留。前端使用工作区临时目录避开本机 esbuild 删除权限问题。现有后台 Tauri 开发进程的自动重编译造成构建锁等待，本轮未结束该进程。

连接器的检查只验证本机配置，不表示业务服务在线。第三方 MCP 测试会启动用户配置的服务但只列工具；本轮协议验证使用模拟进程。真实企微、微信、OAP、模型调用及发布安装包仍需目标环境另行验证。本期没有新增 HTTP/SSE MCP、技能市场或 BOT 通道。

## 布局优化增量（2026-12-11）

前端构建和CSS通过。浏览器本机夹具新增验证折叠筛选、/搜索/Escape、↑↓+Enter、草稿撤销和取消、替换凭据未采用时撤销、保存保留旧密文、筛选外详情提示、MCP参数高度、页签检查块、800px无溢出、浅色/深色/玻璃/冰蓝与英文。脚本 .build-tmp/cap-polish-regression.mjs、截图 cap-polish-*.png。纯前端增量未重复跑Rust全量，不冒用上节历史测试作为本次后端变更验证。
