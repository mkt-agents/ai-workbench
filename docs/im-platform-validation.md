# IM BOT 平台验证记录

最终代码基于 `5b00fda`，开发分支 `codex/im-platform`。未改版本、未发版、未合并主分支，未连接真实 BOT、OAP 或模型服务。

## 自动检查

| 检查 | 最终结果 | 证据位置（工作树内忽略的本机日志） |
|---|---|---|
| `cargo test --offline --manifest-path src-tauri/Cargo.toml` | 1404 通过、0 失败、18 忽略；main/doc tests 通过 | `.build-tmp/rust-verified.log` |
| `npm run build` | tsc 与 Vite 构建通过 | `.build-tmp/frontend-release-check.log` |
| `npm run check:css` | 通过 | 命令输出 |
| `node scripts/test-im-platform.mjs` | 通过 | 命令输出 |
| 中英文文案结构 | 332 个键一致 | JSON 键集合比较 |
| `git diff --check` | 通过 | 命令输出 |

构建仍有 unused/dead-code 警告及既有的大包/静态动态导入提示。前端构建使用工作区可用的临时目录，避开本机 esbuild 临时文件删除被拒绝问题。Rust 使用现有依赖缓存离线验证；最初联网基线遭注册表超时，未将网络错误作为通过结果。

## 关键回归

- 旧账号独立方案、微信旧实际配置快照、空 SkyWalking 环境的扁平回落、确定性导入。
- SQLite CAS、过期运行 apply 拒绝、首次恢复快照 DPAPI、事务失败回滚、资源引用唯一性、方案版本单调。
- 微信虚拟收发、控制指令与审批不被模型任务阻塞、账号/通道身份隔离、无第一台 BOT 资源回退。
- 委托任务显式 session 复用、单轮取消、取消不停止下一轮、终态冻结、结构化超时/繁忙状态。
- 标准与旧格式技能、原文件编辑路径范围、YAML 元数据和长正文保留、禁用技能不注入、跨目录发现保留偏好。
- 授权限定资源和任务归属、撤销后拒绝、无递归 MCP、外部 Full 收窄、全局记住的审批清除、无隐式调度和发布。
- 文档预览工作树与原仓 HEAD/工作树/index 隔离，自动推送、通知、MCP 与调度关闭。
- 查询筛选词不会误识别为业务实体，显式同名 keyword 仍保留；短回复格式规则不放宽原约束。

全量回归首轮发现两项失败，定位并修复后复跑通过；最后的 `doc_type` 数值/兼容字符串修复也已包含在 1404 项最终结果中。

## stdio 与 Windows 验证

使用可执行文件副本把 PE subsystem 改为 Windows GUI，验证与正式 GUI 程序相同的继承 stdin/stdout 路径。副本和测试 DPAPI 凭据在测试后清除，没有启动 Tauri 数据库或真实通道。

- `--im-mcp`：本机命名管道、DPAPI 授权认证、初始化、工具列表、通知不输出响应、EOF 退出 0；测试包含当前 SID DACL 和首实例保护。
- `--skywalking-mcp`：初始化与工具列表、本机模拟 OAP 的 24 次预算、第 25 次拒绝、新轮次恢复预算、JSON-only stdout 与退出 0。查询实现与宿主相同，按引擎和会话隔离令牌。
- `--wecom-business-mcp`：四个非 Full/未知档只读工具、直接写调用本地拒绝、Full 八工具目录、加密配置、初始化/通知/EOF。没有调用真实业务 API。

复现脚本在 `.build-tmp/bridge-probe.ps1`、`.build-tmp/skywalking_gui_probe.py` 及对应 business probe 中，仅作本机证据，不随安装包交付。

## 浏览器验证

Browser 插件未提供，使用已安装 Playwright 和 Edge，以 Vite 本地夹具模拟 IPC。验证 1440×1000、1365×1000 和 800×650；无页面异常或框架 overlay。

- 六入口切换、机器人列表/筛选、方案编辑、共享影响确认、保存后 revision 更新、窄窗无横向溢出和双语。
- 模拟微信扫码确认，保存后绑定用户自动加入 allowUsers，Token 为加密值，账号可启用。
- 项目/全局技能各保存一次，内置技能复制为自定义技能。
- 委托任务启动后切换页面，仍能看到结果、取消及审批控件。
- 全局性能快照保留范围说明，点击请求清除过滤并打开相应诊断。

夹具 `.build-tmp/im-ui-qr.tsx`、脚本 `.build-tmp/im-qr-regression.mjs` 和 `.build-tmp/im-snapshot-regression.mjs`；截图保存在本机可视化目录。截图使用虚构账号与模拟数据，不是生产运行证据。

## 待真实环境验证的范围

企微/微信真实认证、私聊/群聊收发、目标 OAP 和 DSH 提供商、已有待校准素材字段，以及目标机器 NSIS 安装运行。本次未构建或安装发布包。飞书和钉钉完整通道未实现，仅保留通知连接器和扩展接缝。DSH 企微业务写操作的权限差异见 `docs/im-bot-platform.md`，不把只读/编辑/审查档声称为已有远程写审批闭环。

## IM页面优化增量（2026-12-11）

纯前端布局与交互变更：npm build、CSS和既有IM/能力回归通过。浏览器夹具 .build-tmp/im-polish-regression.mjs 验证筛选/搜索/完整ID复制/方案直达/弹窗Esc/800px保存栏/主题与英文，无pageerror。截图 im-polish-*.png 为虚构账号模拟数据，不是线上运行证明。本轮未重复Rust测试，未主动点击真实账号开关或重连。

## 运行记录增量（2026-12-11）

修复旧settings CSS容器依赖（复现标题display:block，修复flex），运行记录三工作区与任务草稿内存。浏览器 .build-tmp/im-runs-regression.mjs / im-runs-failure-layout.mjs 验证范围钻取、查询保留、任务启动/原码审批/结果复制/请求跳转/取消与异常结果保留、800px/英文主题，无页面异常。诊断样式 .build-tmp/im-diagnostics-regression.mjs 曾覆盖事件表/高级筛选/会话和通道日志。前端构建/CSS及既有回归通过，未调用真实BOT，未重复Rust全量。

## 提示词去重与间隔（2026-12-11）

红绿回归复现DSH首用户块追加通道提示。修复后wecom_orchestrator定向40通过，全量cargo test1420通过/0失败/18忽略，含两引擎唯一通道说明、用户与证据保持原样、各节空行、企微媒体规则和原安全约束保留。日志 .build-tmp/prompt-dedup-red.log、prompt-dedup-focused.log、prompt-dedup-full.log。未通过模型真实调用验收，不修改历史消息。

## 提示词紧凑间隔（2026-12-11）

标题下一行正文、仅章节间一个空行；技能块连接统一，技能正文内部空行保留。先复现旧formatter多加标题后空行，再修复；全量cargo test1422通过/0失败/18忽略。新增宿主格式幂等/标题衔接和技能块边界测试，通道说明仍只一份。证据 .build-tmp/prompt-layout-red.log / prompt-layout-full.log，未修改历史任务正文。
