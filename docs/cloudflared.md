# Cloudflare Tunnel 使用说明

本应用在 **网络管理 → 公网隧道** 中管理本机 [cloudflared](https://developers.cloudflare.com/cloudflare-one/connections/connect-apps/) 隧道。实现代码：`src/components/CloudflaredManager.tsx`、`src-tauri/src/cloudflared_commands.rs`。

## 安装 cloudflared

任选其一：

1. **应用内 winget 安装**（需本机可用 winget）
2. **选择程序…**：指定已下载的 `cloudflared.exe`（无需配置 PATH）
3. **改用 PATH**：清除自定义路径，改从系统 PATH 查找
4. **打开下载页**：跳转 Cloudflare 官方下载说明

页面状态行显示是否就绪和版本；「连接设置」集中管理连接协议、程序路径、安装与下载。协议修改仅对后续启动生效，运行中的隧道需要重启。

## 临时隧道 vs 命名隧道

| 类型 | 用途 | 账号 | 公网地址 |
|------|------|------|----------|
| **临时** | 快速把本地 HTTP 服务暴露出去 | 不需要 | `*.trycloudflare.com`（进程结束即失效） |
| **命名** | 固定二级域名绑定 | 需要 Cloudflare 隧道 / Token 或本机 config | 你在控制台绑定的 hostname |

两者可以**同时运行多条**。页面分为「固定域名 / 临时域名」。每条固定域名都有独立的启停按钮、勾选框和状态。勾选多条后使用「启动所选 / 停止所选」，全选只作用于当前筛选列表。操作提供进度与取消，部分失败会显示具体域名及原因并刷新实际状态。

本地 config.yml 模式下，应用读取所选域名的 ingress 规则，生成临时运行配置。共用一个 Cloudflare 隧道的已启用域名合并到一个进程，停用一条只从运行配置移除这条域名，剩余规则继续保留，未启用的域名返回 404。变更规则需要重新连接这个进程，同一隧道上的其它已启用域名可能短暂断线。新配置连接失败时尝试恢复原有启用状态。原始 config.yml 保留完整路由。

Token 模式下路由由 Cloudflare 控制台下发。每个域名使用独立的远程隧道 Token 时支持独立和批量启停。相同远程隧道的多个绑定会提示配置独立隧道，避免显示无法实现的域名隔离。

页面顶部把视图切换、安装状态、进程数、协议、连接设置和刷新集中到同一工具栏。固定域名在宽窗口按「绑定与状态 / 公网域名到本地服务 / 操作」三列对齐；添加绑定与搜索筛选共用工具栏。窗口变窄后按内容区宽度收为两行信息，再在更窄宽度下换行操作按钮。 操作列统一为紧凑按钮组，启动/停止在左，打开、复制和三点详情在右；详情展开高亮，键盘焦点始终可见。

### 临时隧道

1. 切到「临时域名」，填写本地地址（如 `http://localhost:3000` 或直接输入 `3000`）或点最近端口
2. 视网络选择**连接协议**：默认自动协商（QUIC）；部分网络下 QUIC（UDP）不通会导致隧道无法注册，选 HTTP2 可绕过。该偏好对临时与命名隧道都生效
3. 点「启动隧道」，等待结果列表出现 trycloudflare URL
4. 所有运行中的临时域名都保留在结果列表，可直接复制、打开、停止或查看对应日志，不依赖当前输入框地址。日志默认折叠，失败时自动展开并滚动到诊断区。启动约 6 秒后复查进程；主动停止会取消复查，避免误报启动失败。

### 命名隧道（二级域名绑定）

先准备 Cloudflare Named Tunnel。使用本地配置时，在 config.yml 写好域名 ingress。使用 Token 时，在 Cloudflare 控制台配置 Public Hostname，并给需要独立控制的域名使用独立隧道。

认证二选一：

- **config.yml**：选择本机配置文件（常见于 `%USERPROFILE%\.cloudflared\config.yml`），需已含 credentials / ingress
- **Tunnel Token**：从控制台复制 token；本机仅保存，不上传

快速新建相似绑定：展开原绑定右侧「···」详情，点「克隆绑定」。弹窗复用本地地址、认证方式、config.yml 路径或 Token，备注加「副本」，清空并聚焦域名；填入新域名再保存为新 ID。运行中的绑定也可克隆，取消不保存，原记录与进程不变。保存不会自动配置 DNS 或修改 ingress。

保存绑定后点「启动」。运行中绑定需先停止才能编辑，保存错误在弹窗内显示。config 模式的实际路由来自文件 ingress，保存页面上的本地地址不会改写文件；在绑定详情点「配置域名路由」并确认后才更新配置及调用 DNS 路由。Token 模式的路由由 Cloudflare 控制台管理，不提供 config 专用操作。

启动命令示意：

```bash
# config 模式
cloudflared tunnel --no-autoupdate --config "<generated-runtime-config>" run

# token 模式
cloudflared tunnel --no-autoupdate --config "<temporary-token-config>" run
```

## 多隧道与日志

- 后端以 `HashMap` 管理会话；停止时传会话 `id`，或「停止全部」
- 日志事件为结构化 `{ id, tag, line }`；UI 支持「全部 / 某一隧道」过滤
- 页面只有一层主滚动；日志内容单独滚动，不会随每行日志推走整个页面
- 日志默认折叠，支持来源和关键字筛选、复制、导出，仅保留当前页面最近 400 行
- 进程存活不代表 Cloudflare 已连通；请用日志中的 `Registered tunnel connection` 确认边缘连接
- 批量启动/停止按每个域名返回结果，同一隧道的多条规则一次应用。固定域名的批量操作只作用于当前列表已选项

## 数据落点

| 数据 | 位置 |
|------|------|
| 命名绑定列表 | SQLite 表 `cloudflared_profiles`（`ai-workbench.db`） |
| 自定义 exe 路径 | `%APPDATA%\com.ai-workbench.app\` 下应用写入的路径文件 |
| Tunnel Token / config 路径 | 随 profile 存本机 DB（明文） |

## 与 Zero Trust 的关系

- **DNS / Public Hostname / 访问策略** 在 Cloudflare 控制台完成
- 本应用不代替控制台创建隧道或改 DNS
- 若 config.yml 已写好 ingress，仍建议在绑定里填写 hostname，便于 UI 展示与复制公网 URL

## 常见问题

- **未安装**：先 winget 或选 exe
- **config.yml 不存在**：检查路径；浏览对话框默认尝试打开 `.cloudflared` 目录
- **已有隧道在跑（同 id）**：先停掉该条再启，或改用另一本地端口 / 另一绑定
- **临时 URL 迟迟不出**：看右侧日志；确认本地服务已监听对应端口
- **临时域名报 HTTP 429 / error code 1015**：Cloudflare 的临时隧道创建接口在限流，尚未分配公网地址。`invalid character 'e'` / `failed to unmarshal` 是 cloudflared 解析这次错误响应时的后续报错，不代表本地服务或 Token 配错。应用按日志显示具体原因，暂停重复提交约 10 分钟（应用本地保护时间；服务端解封常见为数分钟到约一小时，短间隔重试会延长封锁），保留提示、停掉本次临时进程且不自动重试；等待地址期间同样不允许重复创建。更换端口 / HTTP2 无法解除这类创建限流。稍后手动重试，或使用已有固定域名的命名隧道。
- **临时域名报 `failed to parse quick Tunnel ID`**：cloudflared 已收到创建响应，但没有解析出可用的隧道 ID。页面会显示创建失败的具体原因。只有日志明确报 `429` 或 `1015` 时，页面才启用限流等待。
- **访问域名报 1033（Argo Tunnel error）**：Cloudflare 边缘找不到该隧道 ID 的活跃连接 —— 隧道**离线**，与本地服务端口无关（端口没起是 502）。排查顺序：① 应用内看该隧道是否还显示「运行中」（cloudflared 进程崩溃/被杀后卡片会在 5 秒内自动消失，日志面板也会出现「进程已退出」）；② 日志里找 `Registered tunnel connection` —— 没有它说明从未连上边缘，常见于 QUIC（UDP）被限速，把「连接协议」切到 HTTP2 或给 cloudflared 配置代理；③ 确认绑定用的 token / config 与 DNS 指向的是**同一条**隧道（hostname 的 CNAME 指向隧道 A、绑定却用隧道 B 的 token，B 在线也照样 1033）；④ `The last ingress rule must match all URLs` → config.yml 末尾补 `- service: http_status:404`
- **删除绑定**：若该绑定正在运行，确认后会先停止隧道再删除记录，不会留下孤儿 cloudflared 进程
