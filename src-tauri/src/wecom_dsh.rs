//! 企微渠道的 DeepSeek Harness（DSH）引擎。
//!
//! 与天玑引擎并列的第二种「谁来回话」：常驻一个 `dsh --profile acp` 子进程，
//! 通过 stdio 上的 ACP（JSON-RPC 2.0 / 换行分隔）驱动它跑完一轮。
//!
//! 设计要点：
//! - 一个进程常驻，按企微会话键复用 ACP `sessionId`（多轮上下文由 DSH 自己维护）；
//! - 渠道权限档位在启动时通过 `--patch` 覆盖层写死（沙箱 mode + 审批 policy），
//!   不动用户的 `~/.dsh` 配置；档位或工作区变化即重启进程；
//! - DSH 的 `session/request_permission` 交给编排层转成企微审批码；
//! - 文本更新来自 ACP 的「提交点」，不是逐 token 增量，节流交给编排层。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, Mutex};

use crate::dsh_commands;
use crate::wecom_dsh_profile::{self, MirrorReport};

/// ACP 协议版本（`@agentclientprotocol/sdk` 的 `PROTOCOL_VERSION`）。
const PROTOCOL_VERSION: u64 = 1;
/// `initialize` 是进程健康的第一个信号：Node 冷启动 + profile 组装通常 2-5 秒，
/// 首次初始化 profile 可能要装依赖，所以给得比普通 RPC 宽。
const INIT_TIMEOUT: Duration = Duration::from_secs(120);
const SESSION_TIMEOUT: Duration = Duration::from_secs(120);
/// 会话创建失败熔断窗口：同一（工作区 + MCP 配置）在这段时间内只尝试一次
/// `session/new`。DSH 每次失败的创建都会在磁盘留一个空壳会话。
const NEW_SESSION_FAILURE_COOLDOWN: Duration = Duration::from_secs(30);
const STDERR_TAIL_LINES: usize = 24;
/// 与 dsh-im 的中文通道标签一致（`·` 是 U+00B7）。通道来自稳定的引擎命名空间，
/// 不能把复用企微内核的微信会话也归成企业微信。
const CHANNEL_TITLE_LABEL: &str = "企业微信";
const WEIXIN_TITLE_LABEL: &str = "微信";
/// Reverse-doc ACP sessions must not look like WeCom chats in the Harness UI.
const REVERSE_DOC_TITLE_LABEL: &str = "逆向工程";

fn title_label_for_tag(tag: &str) -> &'static str {
    if tag.starts_with("reverse-doc") {
        REVERSE_DOC_TITLE_LABEL
    } else if tag.starts_with("bot-im-weixin-") || tag.starts_with("docgen-im-weixin-") {
        WEIXIN_TITLE_LABEL
    } else {
        CHANNEL_TITLE_LABEL
    }
}

fn is_reverse_doc_tag(tag: &str) -> bool {
    tag.starts_with("reverse-doc")
}

/// 渠道权限档位 → DSH 沙箱 mode + 审批 policy。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Read,
    Workspace,
    Review,
    Full,
}

impl Tier {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "workspace" => Self::Workspace,
            "review" => Self::Review,
            "full" => Self::Full,
            _ => Self::Read,
        }
    }

    /// `review` 没有等价物：DSH 只有「沙箱 + 审批」，没有「先让 AI 审一遍」，
    /// 所以它退化成 workspace（UI 上要写明）。
    fn sandbox_mode(self) -> &'static str {
        match self {
            Self::Read => "read-only",
            Self::Workspace | Self::Review => "workspace-write",
            Self::Full => "danger-full-access",
        }
    }

    fn approval_policy(self) -> &'static str {
        match self {
            Self::Full => "never",
            _ => "ask",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Workspace => "workspace",
            Self::Review => "review",
            Self::Full => "full",
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DshStatus {
    /// stopped | starting | ready | error
    pub state: String,
    pub detail: String,
    /// ACP 进程在 initialize 里自报的版本（`agentInfo.version`，桥接层自己的号）
    pub version: Option<String>,
    /// 本机安装的 `@deepseek-ai/dsh` 包版本（界面优先显示它）
    pub cli_version: Option<String>,
    /// 上一次 profile 镜像的结果（来源 / bundle 数 / 是否联接 / 同步时间）
    pub mirror: Option<MirrorReport>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshModelOption {
    /// ACP 的不透明取值（`["provider","model"]` 的 JSON）
    pub value: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshModelGroup {
    pub group: String,
    #[serde(deserialize_with = "deserialize_catalog_label")]
    pub name: String,
    pub options: Vec<DshModelOption>,
}

/// Older provider configurations can contain UTF-8 Chinese decoded as GBK.
/// Recover only a lossless round trip that contracts into Chinese text. In
/// particular a legitimate single character such as 路 must not become ·.
fn repair_catalog_label(label: &str) -> String {
    let (bytes, _, encode_errors) = encoding_rs::GBK.encode(label);
    if encode_errors {
        return label.to_string();
    }
    let Ok(repaired) = std::str::from_utf8(&bytes) else {
        return label.to_string();
    };
    let chinese = |c: char| ('\u{3400}'..='\u{9fff}').contains(&c);
    if repaired.chars().count() >= label.chars().count() || !repaired.chars().any(chinese) {
        return label.to_string();
    }
    let (roundtrip, _, decode_errors) = encoding_rs::GBK.decode(repaired.as_bytes());
    if decode_errors || roundtrip != label {
        return label.to_string();
    }
    repaired.to_string()
}

fn deserialize_catalog_label<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    let label = <String as serde::Deserialize>::deserialize(deserializer)?;
    Ok(repair_catalog_label(&label))
}

/// 思考强度（`reasoning_effort`）；模型不支持时整栏缺席。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshEffort {
    pub current: String,
    pub options: Vec<DshModelOption>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshModelCatalog {
    pub current: String,
    pub groups: Vec<DshModelGroup>,
    pub effort: Option<DshEffort>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshModelCapabilities {
    pub model: String,
    pub name: String,
    pub status: String,
    pub effort: Option<DshEffort>,
    pub checked_at: String,
}

impl DshModelCatalog {
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(|g| g.options.is_empty())
    }
}

/// 一回合里编排层关心的事件。
pub enum DshEvent {
    /// 完整的 `update` 对象（`sessionUpdate` 在里面）。
    Update(Value),
    /// DSH 请求授权：`rpc_id` 用于回执，`params` 里带 options。
    Permission { rpc_id: u64, params: Value },
    /// `session/prompt` 的应答（或失败）。
    Done(Result<Value, String>),
}

/// 一轮 `session/prompt` 的事件出口；`prompt_id` 用于 Drop 时避免误删后续续写回合。
struct TurnSink {
    prompt_id: u64,
    tx: mpsc::UnboundedSender<DshEvent>,
}

/// JSON-RPC 共享状态：读线程写、回合与请求读。
struct RpcShared {
    pending: StdMutex<HashMap<u64, oneshot::Sender<Result<Value, RpcFailure>>>>,
    /// sessionId → 当前回合的事件通道（一个会话同时只有一个 prompt）。
    turns: StdMutex<HashMap<String, TurnSink>>,
    /// `session/prompt` 的 rpc id → sessionId，用于把应答路由回回合。
    prompt_ids: StdMutex<HashMap<u64, String>>,
    next_id: AtomicU64,
    /// 子进程还活着吗（读线程 EOF 时置 false）。
    alive: AtomicBool,
}

impl RpcShared {
    fn new() -> Self {
        Self {
            pending: StdMutex::new(HashMap::new()),
            turns: StdMutex::new(HashMap::new()),
            prompt_ids: StdMutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            alive: AtomicBool::new(true),
        }
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }
}

struct Runtime {
    child: tokio::process::Child,
    writer: mpsc::UnboundedSender<Value>,
    shared: Arc<RuntimeShared>,
    /// ACP 自报版本
    version: String,
    /// 安装包版本（启动时读 package.json，之后不再变）
    cli_version: String,
}

/// `Arc<RpcShared>` + stderr 尾巴，一起传给读线程。
struct RuntimeShared {
    rpc: Arc<RpcShared>,
    stderr: StdMutex<Vec<String>>,
    /// Host is intentionally tearing down (phase change / job end), not a crash.
    retiring: AtomicBool,
}

impl RuntimeShared {
    fn push_stderr(&self, line: &str) {
        let line = line.trim_end();
        if line.trim().is_empty() {
            return;
        }
        let clipped: String = crate::wecom_sanitize::redact_diagnostic(line)
            .chars()
            .take(400)
            .collect();
        if let Ok(mut lines) = self.stderr.lock() {
            lines.push(clipped);
            let overflow = lines.len().saturating_sub(STDERR_TAIL_LINES);
            if overflow > 0 {
                lines.drain(0..overflow);
            }
        }
    }

    fn stderr_tail(&self) -> String {
        self.stderr
            .lock()
            .map(|lines| lines.join("\n"))
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EngineState {
    Stopped,
    Starting,
    Ready,
    Error,
}

impl EngineState {
    fn label(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Error => "error",
        }
    }
}

/// Successful acquisition metadata only; no prompts, MCP arguments or credentials.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAction {
    pub action: String,
    pub session_id: String,
    pub generation: u64,
}

#[derive(Default)]
struct ActiveSessions {
    generation: u64,
    config_revision: u64,
    validated: HashMap<String, (String, u64, u64)>,
    actions: HashMap<String, SessionAction>,
}

impl ActiveSessions {
    fn matches(&self, key: &str, id: &str) -> bool {
        self.validated
            .get(key)
            .map(|(active, generation, config)| {
                active == id && *generation == self.generation && *config == self.config_revision
            })
            .unwrap_or(false)
    }

    fn clear(&mut self) {
        self.validated.clear();
        self.actions.clear();
    }

    fn started(&mut self) {
        self.generation += 1;
        self.clear();
    }

    fn config_changed(&mut self) {
        self.config_revision += 1;
        self.clear();
    }

    fn forget(&mut self, key: &str) {
        self.validated.remove(key);
        self.actions.remove(key);
    }

    fn record(&mut self, key: &str, id: &str, action: &str) -> SessionAction {
        self.validated.insert(
            key.into(),
            (id.into(), self.generation, self.config_revision),
        );
        let entry = SessionAction {
            action: action.into(),
            session_id: id.into(),
            generation: self.generation,
        };
        self.actions.insert(key.into(), entry.clone());
        entry
    }
}

struct EngineInner {
    state: EngineState,
    detail: String,
    tier: Tier,
    workspace: String,
    docgen_policy: Option<(String, bool)>,
    docgen_evidence: Option<String>,
    docgen_routes: Vec<String>,
    /// 用户在设置页选的模型（ACP 的不透明 value，空 = 用 DSH 的默认路由）
    model: String,
    /// 思考强度（空 = provider 默认）
    effort: String,
    runtime: Option<Runtime>,
    /// 企微会话键（`wecom:dm:u1`）→ ACP sessionId。落盘，重启后还能 resume。
    sessions: HashMap<String, String>,
    active: ActiveSessions,
    /// sessionId → 上一次成功应用的 (model, effort)，避免每轮重复下发
    applied: HashMap<String, (String, String)>,
    /// (model value, effort) 组合被该模型以 `unknown reasoning effort` 拒绝过的记录；
    /// 命中后不再下发该档位，按 Provider 默认跑。模型路由仍 fail-closed。
    unsupported_efforts: HashSet<(String, String)>,
    /// 列模型用的探针会话（不带用户对话，随时可重建）
    probe: Option<String>,
    /// 探针会话对应的模型目录缓存
    catalog: Option<DshModelCatalog>,
    /// 上一次 profile 镜像结果
    mirror: Option<MirrorReport>,
    /// 企微通道配置的 MCP 服务（随 session/new|resume 以 ACP mcpServers 下发；空 = 不带）。
    mcp: Vec<crate::mcp::McpServerSpec>,
    /// ACP `initialize` 宣告的 `promptCapabilities.image`：当前模型是否支持图片输入。
    /// 换模型会重启进程 → 重新握手刷新；没宣告按 false（降级文本）。
    image_prompt: bool,
}

pub struct DshEngine {
    inner: Mutex<EngineInner>,
    /// 同一时刻只允许一个启动流程，避免两条消息各起一个 node。
    start_lock: Mutex<()>,
    /// 会话创建失败熔断：同一（工作区 + MCP 配置）在 30 秒内只尝试一次 `session/new`。
    /// DSH 在 `session/new` 里先落盘会话再校验参数，每次确定性失败都会留一个空壳。
    new_gate: SessionNewGate,
    /// 落盘命名空间：通道用空串（`sessions.json`）；多 bot 时为 `bot-{id}` / `docgen-{id}`。
    tag: String,
}

impl Default for DshEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DshEngine {
    pub fn new() -> Self {
        Self::with_tag("")
    }

    /// 独立命名空间的引擎（`bot-{id}` / `docgen-{id}` 或旧版 `docgen`）。
    pub fn with_tag(tag: impl Into<String>) -> Self {
        let tag = tag.into();
        Self {
            tag: tag.clone(),
            inner: Mutex::new(EngineInner {
                state: EngineState::Stopped,
                detail: String::new(),
                tier: Tier::Read,
                workspace: String::new(),
                docgen_policy: None,
                docgen_evidence: None,
                docgen_routes: Vec::new(),
                model: String::new(),
                effort: String::new(),
                runtime: None,
                sessions: if is_reverse_doc_tag(&tag) {
                    HashMap::new()
                } else {
                    load_sessions(&tag)
                },
                active: ActiveSessions::default(),
                applied: HashMap::new(),
                unsupported_efforts: HashSet::new(),
                probe: None,
                catalog: None,
                mirror: None,
                mcp: Vec::new(),
                image_prompt: false,
            }),
            start_lock: Mutex::new(()),
            new_gate: SessionNewGate::default(),
        }
    }

    /// 写入本档配置。返回 `true` 表示档位/工作区变了，需要重启子进程
    /// （模型 / 思考强度只影响后续回合，不必重启）。
    pub async fn configure(
        &self,
        tier: Tier,
        workspace: String,
        model: String,
        effort: String,
    ) -> bool {
        let _guard = self.start_lock.lock().await;
        let mut g = self.inner.lock().await;
        let workspace_changed = g.workspace != workspace;
        let changed = g.tier != tier || workspace_changed;
        g.tier = tier;
        g.workspace = workspace;
        if g.model != model {
            g.model = model;
            g.applied.clear();
        }
        let mut cleared_effort_to_auto = false;
        if g.effort != effort {
            cleared_effort_to_auto = effort.trim().is_empty() && !g.effort.trim().is_empty();
            g.effort = effort;
            g.applied.clear();
            // Empty effort skips the ACP reasoning_effort RPC, so a resumed session would
            // keep the previous high/medium. Drop persisted mappings so the next acquire
            // opens a fresh ACP session with the provider default.
            if cleared_effort_to_auto {
                g.sessions.clear();
                g.active.clear();
            }
        }
        // Workspace change would make session/resume fail with cwd mismatch; drop mappings
        // so the next acquire opens session/new under the new cwd without a failed resume.
        if workspace_changed {
            g.sessions.clear();
            g.active.clear();
        } else if changed {
            g.active.config_changed();
        }
        drop(g);
        if cleared_effort_to_auto || workspace_changed {
            self.persist_sessions().await;
        }
        if changed {
            // Only retire here. The caller's kick/ensure_ready starts the next process.
            self.teardown().await;
        }
        changed
    }

    /// 文档任务在独立 worktree 中启动：更新用编辑档、质检用只读档，均加宿主工具闸门。
    /// 模型/思考强度保持不变；这一实例与问答通道分开，不给问答提权。
    ///
    /// 文档更新按批调用本函数。**配置没变就直接返回**：每重启一次 DSH 进程，
    /// 下一轮 `session/resume` 都会失败（-32603）并新建会话，在 Harness 历史里
    /// 留一条「未命名」空壳——一批一条，很容易堆成一片。
    pub async fn configure_docgen(&self, workspace: String, doc_dir: String, readonly: bool) {
        self.configure_docgen_scope(workspace, doc_dir, readonly, None)
            .await;
    }

    pub(crate) async fn configure_docgen_scope(
        &self,
        workspace: String,
        doc_dir: String,
        readonly: bool,
        evidence_dir: Option<String>,
    ) {
        let tier = if readonly {
            Tier::Read
        } else {
            Tier::Workspace
        };
        {
            let g = self.inner.lock().await;
            if g.docgen_evidence == evidence_dir
                && docgen_config_unchanged(
                    g.tier,
                    &g.workspace,
                    g.docgen_policy.as_ref(),
                    tier,
                    &workspace,
                    &doc_dir,
                    readonly,
                )
            {
                return;
            }
        }
        self.stop().await;
        let (model, effort) = {
            let g = self.inner.lock().await;
            (g.model.clone(), g.effort.clone())
        };
        self.configure(tier, workspace, model, effort).await;
        let mut g = self.inner.lock().await;
        g.docgen_policy = Some((doc_dir, readonly));
        g.docgen_evidence = evidence_dir;
    }

    pub async fn verify_docgen_guard(&self) -> Result<(), String> {
        let g = self.inner.lock().await;
        let (doc_dir, readonly) = g.docgen_policy.as_ref().ok_or("文档工具闸门未配置")?;
        let ready = engine_dir()
            .ok_or("应用数据目录不可用")?
            .join(docgen_ready_file_name(&self.tag));
        let text =
            std::fs::read_to_string(ready).map_err(|_| "DSH 文档工具闸门未就绪，本轮不调用模型")?;
        let receipt: Value = serde_json::from_str(&text).map_err(|_| "文档工具闸门回执无效")?;
        let mut expected =
            json!({"workspace": g.workspace, "docDir": doc_dir, "readonly": readonly});
        if let Some(evidence) = &g.docgen_evidence {
            expected["evidenceDir"] = json!(evidence);
        }
        expected["mcpTools"] = json!(g.docgen_routes);
        if receipt != expected {
            return Err("文档工具闸门回执与本轮配置不一致".into());
        }
        Ok(())
    }

    /// ACP binds MCP at new/resume time. Retire the old process on effective config
    /// changes so an active session can never silently retain its old MCP clients.
    pub async fn set_mcp(&self, mcp: Vec<crate::mcp::McpServerSpec>) {
        self.bind_mcp(mcp, Vec::new()).await;
    }

    pub(crate) async fn set_docgen_mcp(
        &self,
        workspace: &str,
        git_tools: bool,
        servers: Vec<crate::mcp::McpServerSpec>,
    ) -> Result<(), String> {
        self.set_docgen_mcp_scoped(workspace, git_tools, servers, None)
            .await
    }

    pub(crate) async fn set_docgen_mcp_scoped(
        &self,
        workspace: &str,
        git_tools: bool,
        servers: Vec<crate::mcp::McpServerSpec>,
        research: Option<crate::mcp::McpServerSpec>,
    ) -> Result<(), String> {
        let mut mcp = Vec::new();
        let mut routes = Vec::new();
        if git_tools && !workspace.trim().is_empty() {
            let git = ensure_docgen_git_mcp_spec(workspace)?;
            for tool in [
                "git_log",
                "git_diff",
                "git_show",
                "git_file",
                "git_blame",
                "git_status",
                "git_names",
            ] {
                routes.push(format!("mcp__docgen-git__{tool}"));
            }
            mcp.push(git);
        }
        if let Some(spec) = research {
            let probe = spec.clone();
            let tools = tokio::task::spawn_blocking(move || crate::mcp::docgen_tool_names(&probe))
                .await
                .map_err(|e| e.to_string())??;
            routes.extend(
                tools
                    .iter()
                    .map(|tool| format!("mcp__{}__{tool}", spec.name)),
            );
            mcp.push(spec);
        }
        for spec in servers {
            let name = crate::mcp::sanitize_name(&spec.name);
            if mcp.iter().any(|s| s.name == name) {
                continue;
            }
            let key = crate::mcp::docgen_key(&spec);
            let probe = tokio::task::spawn_blocking(move || crate::mcp::docgen_tool_names(&spec));
            let Ok(Ok(tools)) = probe.await else {
                crate::wecom_log::write("docgen", &format!("MCP {name} 不可用，本轮跳过"));
                continue;
            };
            if tools.is_empty() {
                continue;
            }
            routes.extend(tools.iter().map(|tool| format!("mcp__{name}__{tool}")));
            mcp.push(crate::mcp::McpServerSpec {
                name,
                command: std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .into_owned(),
                args: format!("--docgen-readonly-mcp {key}"),
            });
        }
        self.bind_mcp(mcp, routes).await;
        Ok(())
    }

    async fn bind_mcp(&self, mcp: Vec<crate::mcp::McpServerSpec>, routes: Vec<String>) {
        let _guard = self.start_lock.lock().await;
        let mut g = self.inner.lock().await;
        let changed = acp_mcp_servers(&g.mcp) != acp_mcp_servers(&mcp) || g.docgen_routes != routes;
        g.docgen_routes = routes;
        g.mcp = mcp;
        if changed {
            g.active.config_changed();
        }
        drop(g);
        if changed {
            self.teardown().await;
        }
    }

    pub async fn status(&self) -> DshStatus {
        let g = self.inner.lock().await;
        let version = g.runtime.as_ref().map(|r| r.version.clone());
        let cli_version = g.runtime.as_ref().map(|r| r.cli_version.clone());
        let mirror = g.mirror.clone();
        // 进程死了但状态还停在 Ready：如实报错，下一条消息会自动重启。
        if g.state == EngineState::Ready {
            if let Some(rt) = &g.runtime {
                if !rt.shared.rpc.alive.load(Ordering::SeqCst) {
                    return DshStatus {
                        state: "error".into(),
                        detail: "DSH 进程已退出，下一条消息会自动重启".into(),
                        version,
                        cli_version,
                        mirror,
                    };
                }
            }
        }
        DshStatus {
            state: g.state.label().into(),
            detail: g.detail.clone(),
            version,
            cli_version,
            mirror,
        }
    }

    pub async fn stop(&self) {
        let _guard = self.start_lock.lock().await;
        self.teardown().await;
        let mut g = self.inner.lock().await;
        g.state = EngineState::Stopped;
        g.detail.clear();
    }

    /// 重新镜像 profile（设置页「重新同步」）：只写 acp 目录，不碰 web。
    pub async fn sync_profile(&self) -> Result<MirrorReport, String> {
        let root = wecom_dsh_profile::dsh_profiles_root()
            .ok_or_else(|| "找不到用户目录（USERPROFILE）".to_string())?;
        let report = tokio::task::spawn_blocking(move || wecom_dsh_profile::mirror_profiles(&root))
            .await
            .map_err(|e| format!("同步任务失败：{e}"))??;
        let mut g = self.inner.lock().await;
        g.mirror = Some(report.clone());
        Ok(report)
    }

    /// 列模型：用一条探针会话读 ACP 的 `configOptions`。
    /// `refresh` = 丢掉缓存与旧探针，重新建。
    ///
    /// 探针会话会被 DSH 持久化（`session/close` 只关不删），在 Harness 的会话列表里
    /// 表现为一条「未命名」空壳。所以这里尽量少建会话：先吃内存 / 磁盘缓存，
    /// 真要刷新时先 `session/resume` 上次那条探针，只有 resume 不回来才 `session/new`。
    pub async fn models(&self, refresh: bool) -> Result<DshModelCatalog, String> {
        if !refresh {
            let cached = {
                let g = self.inner.lock().await;
                g.catalog.clone()
            };
            if let Some(catalog) = cached {
                return Ok(catalog);
            }
            // 进程重启后内存缓存已清空（teardown 会丢弃 catalog/probe）：磁盘缓存顶上来，
            // 这样打开设置页不会再白白新建一条探针会话。
            if let Some(cache) = load_catalog_cache(&self.tag) {
                let workspace = self.workspace().await;
                if !cache.catalog.is_empty() && cache.workspace == workspace {
                    let mut g = self.inner.lock().await;
                    if g.catalog.is_none() {
                        g.catalog = Some(cache.catalog.clone());
                        if g.probe.is_none() && !cache.session_id.trim().is_empty() {
                            g.probe = Some(cache.session_id.clone());
                        }
                    }
                    return Ok(cache.catalog);
                }
            }
        }

        let (shared, writer) = self.parts().await?;
        let previous = {
            let mut g = self.inner.lock().await;
            g.catalog = None;
            g.probe.take()
        };
        let workspace = self.workspace().await;

        // 先试复用上次那条探针：resume 成功且带回 configOptions 就不必新建。
        // 工作区变了（cwd 不匹配）就不试了，直接新建。
        let cached_probe = load_catalog_cache(&self.tag)
            .filter(|cache| cache.workspace == workspace)
            .map(|cache| cache.session_id.trim().to_string())
            .filter(|id| !id.is_empty());
        if let Some(probe) = cached_probe.as_deref() {
            if let Ok(result) = rpc_call(
                &shared,
                &writer,
                "session/resume",
                json!({ "sessionId": probe, "cwd": workspace, "mcpServers": [] }),
                SESSION_TIMEOUT,
            )
            .await
            {
                let catalog =
                    parse_config_options(result.get("configOptions").unwrap_or(&Value::Null));
                if !catalog.is_empty() {
                    let session_id = result
                        .get("sessionId")
                        .and_then(|v| v.as_str())
                        .unwrap_or(probe)
                        .to_string();
                    {
                        let mut g = self.inner.lock().await;
                        g.probe = Some(session_id.clone());
                        g.catalog = Some(catalog.clone());
                    }
                    write_catalog_cache(
                        &self.tag,
                        &CatalogCache {
                            session_id: session_id.clone(),
                            workspace,
                            saved_at_ms: chrono::Utc::now().timestamp_millis(),
                            catalog: catalog.clone(),
                        },
                    );
                    // 复用成功：上一个不同的探针仍要关掉（进程侧句柄），历史里那条删不掉。
                    if let Some(old) = previous.filter(|old| old != &session_id) {
                        let _ = rpc_call(
                            &shared,
                            &writer,
                            "session/close",
                            json!({ "sessionId": old }),
                            SESSION_TIMEOUT,
                        )
                        .await;
                    }
                    return Ok(catalog);
                }
            }
        }

        // 旧探针先关掉，免得会话越攒越多。
        if let Some(session) = previous {
            let _ = rpc_call(
                &shared,
                &writer,
                "session/close",
                json!({ "sessionId": session }),
                SESSION_TIMEOUT,
            )
            .await;
        }

        let created = rpc_call(
            &shared,
            &writer,
            "session/new",
            json!({ "cwd": workspace, "mcpServers": [] }),
            SESSION_TIMEOUT,
        )
        .await?;
        let session_id = created
            .get("sessionId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "DSH 没有返回 sessionId".to_string())?
            .to_string();
        let catalog = parse_config_options(created.get("configOptions").unwrap_or(&Value::Null));
        {
            let mut g = self.inner.lock().await;
            g.probe = Some(session_id.clone());
            g.catalog = Some(catalog.clone());
        }
        write_catalog_cache(
            &self.tag,
            &CatalogCache {
                session_id,
                workspace,
                saved_at_ms: chrono::Utc::now().timestamp_millis(),
                catalog: catalog.clone(),
            },
        );
        Ok(catalog)
    }

    /// Only return a catalog cached for this exact probe workspace. No process
    /// or ACP session is created when opening an already-known configuration.
    pub async fn cached_models(&self) -> Option<DshModelCatalog> {
        let workspace = self.workspace().await;
        load_catalog_cache(&self.tag)
            .filter(|cache| cache.workspace == workspace && !cache.catalog.is_empty())
            .map(|cache| cache.catalog)
    }

    /// Uses the catalog's dedicated probe session. It never prompts a model,
    /// passes MCP services, or touches any running account's session mapping.
    pub async fn model_capabilities(
        &self,
        requested: &str,
    ) -> Result<DshModelCapabilities, String> {
        let catalog = self.models(true).await?;
        let model = if requested.trim().is_empty() {
            catalog.current.clone()
        } else {
            resolve_catalog_model(&catalog, requested)?
        };
        let option = catalog
            .groups
            .iter()
            .flat_map(|group| &group.options)
            .find(|option| option.value == model)
            .ok_or_else(|| missing_catalog_model_error(&catalog, &model))?;
        let session = self
            .inner
            .lock()
            .await
            .probe
            .clone()
            .ok_or("DSH 模型探针会话不可用")?;
        let (shared, writer) = self.parts().await?;
        model_capabilities_rpc(&shared, &writer, &session, &model, &option.name).await
    }

    /// Apply the requested configuration; an RPC acknowledgement is not a model-use observation.
    /// Model routing is fail-closed. A reasoning-effort value the model rejects (ACP -32602
    /// `unknown reasoning effort`) is a quality knob, not a correctness one: remember the
    /// (model, effort) pair, fall back to the provider default, and keep the turn running.
    /// Returns the effort that actually took effect (empty = provider default).
    pub async fn apply_selection(&self, session_id: &str) -> Result<(String, String), String> {
        let (requested, mut effort) = {
            let g = self.inner.lock().await;
            (g.model.clone(), g.effort.clone())
        };
        let mut model = if requested.trim().is_empty() {
            // 没指定就挑一个真有凭据的路由：DSH 的默认值可能指向没 key 的 provider
            //（典型是镜像过来的 `agent-default-model`，provider 在 ACP 里不可用）。
            let catalog = self.models(false).await?;
            let available: Vec<String> = catalog
                .groups
                .iter()
                .flat_map(|g| g.options.iter().map(|o| o.value.clone()))
                .collect();
            if available.is_empty() {
                return Err("DSH 里没有可用模型：请在 Harness → 模型页配好模型与密钥/登录".into());
            }
            if available.iter().any(|v| v == &catalog.current) {
                catalog.current
            } else {
                available[0].clone()
            }
        } else {
            let catalog = self.models(false).await?;
            let resolved = match resolve_catalog_model(&catalog, &requested) {
                Ok(value) => value,
                Err(_) => {
                    // Stale disk/memory catalog: refresh once before fail-closed.
                    let fresh = self.models(true).await?;
                    resolve_catalog_model(&fresh, &requested)?
                }
            };
            if resolved != requested.trim() {
                crate::wecom_log::write(
                    "dsh",
                    &format!("DSH 模型标识已按当前目录重映射：{requested} → {resolved}"),
                );
            }
            resolved
        };
        {
            let g = self.inner.lock().await;
            if g.unsupported_efforts
                .contains(&(model.clone(), effort.clone()))
            {
                // 已知该模型不吃这一档：直接用 provider 默认，省一次注定失败的 RPC。
                effort = String::new();
            }
        }
        {
            let g = self.inner.lock().await;
            if let Some((m, e)) = g.applied.get(session_id) {
                if m == &model && e == &effort {
                    return Ok((model, effort));
                }
            }
        }
        let (shared, writer) = self.parts().await?;
        let applied = apply_selection_rpc(&shared, &writer, session_id, &model, &effort).await;
        match applied {
            Ok(()) => {}
            Err(e) if effort_rejected_by_model(&e) && !effort.trim().is_empty() => {
                let mut g = self.inner.lock().await;
                g.unsupported_efforts
                    .insert((model.clone(), effort.clone()));
                g.applied.remove(session_id);
                drop(g);
                // 同一会话模型 RPC 已成功，只补一次「清除到默认」也不必：set 失败时
                // DSH 保留了上一次成功值，这里按 provider 默认语义继续本轮。
                crate::wecom_log::write(
                    "dsh",
                    &format!("reasoning_effort={effort} 被模型拒绝，已回落 provider 默认：{e}"),
                );
                effort = String::new();
            }
            Err(e) if model_rejected_by_catalog(&e) && !requested.trim().is_empty() => {
                // Stale catalog or provider-route rename: refresh once, remap, retry model RPC.
                let catalog = self.models(true).await?;
                let resolved = resolve_catalog_model(&catalog, &requested)?;
                if resolved != model {
                    crate::wecom_log::write(
                        "dsh",
                        &format!("DSH 模型在目录刷新后重映射：{model} → {resolved}（原错误：{e}）"),
                    );
                    model = resolved;
                } else {
                    return Err(missing_catalog_model_error(&catalog, &requested));
                }
                apply_selection_rpc(&shared, &writer, session_id, &model, &effort)
                    .await
                    .map_err(|retry| {
                        if model_rejected_by_catalog(&retry) {
                            missing_catalog_model_error(&catalog, &requested)
                        } else {
                            retry
                        }
                    })?;
            }
            Err(e) => return Err(e),
        }
        let mut g = self.inner.lock().await;
        g.applied
            .insert(session_id.to_string(), (model.clone(), effort.clone()));
        Ok((model, effort))
    }

    /// 立即重启（换引擎/换档位/手动重连时用）；未配置工作区时报错。
    ///
    /// 注意：`start_lock` 不可重入，所以这里不能调 `stop()` / `ensure_ready()`
    /// 那两个带锁的公开方法，只能复用内部实现。
    pub async fn restart(&self) -> Result<(), String> {
        let _guard = self.start_lock.lock().await;
        self.teardown().await;
        self.ensure_ready_locked().await
    }

    /// 确保进程就绪；不满足条件（未装 DSH、工作区为空）时给出可操作文案。
    pub async fn ensure_ready(&self) -> Result<(), String> {
        let _guard = self.start_lock.lock().await;
        self.ensure_ready_locked().await
    }

    /// 已持有 `start_lock` 时的启动流程。
    async fn ensure_ready_locked(&self) -> Result<(), String> {
        let (tier, workspace) = {
            let g = self.inner.lock().await;
            if g.state == EngineState::Ready {
                if let Some(rt) = &g.runtime {
                    if rt.shared.rpc.alive.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                }
            }
            (g.tier, g.workspace.clone())
        };
        if workspace.trim().is_empty() {
            return Err(
                "DSH 引擎需要工作区路径：请在「访问策略 → 工作区路径」填一个绝对路径".into(),
            );
        }
        self.teardown().await;
        self.set_state(EngineState::Starting, "正在启动 DeepSeek Harness…")
            .await;

        match self.start(tier, &workspace).await {
            Ok(_version) => {
                let mut g = self.inner.lock().await;
                g.state = EngineState::Ready;
                g.detail.clear();
                Ok(())
            }
            Err(e) => {
                self.set_state(EngineState::Error, &e).await;
                Err(e)
            }
        }
    }

    /// Forget only this key; serialize with acquisition so a late reply cannot restore it.
    /// A writer lives in a dedicated engine. Rehydrate only its own compatible checkpoint.
    /// The broker port and nonce rotate at startup, so ACP resume always receives the new
    /// transport. Fingerprint the effective grants, never the ephemeral token.
    pub(crate) async fn writer_scope(
        &self,
        writer: &crate::reverse_doc_model::Writer,
        system: &str,
    ) -> Result<String, String> {
        use sha2::{Digest, Sha256};
        let mut g = self.inner.lock().await;
        let Some((dir, readonly)) = &g.docgen_policy else {
            return Err("文档主会话需要独立的写入范围".into());
        };
        if *readonly != writer.brokered {
            return Err("文档主会话的写入权限与运行约定不匹配".into());
        }
        let grants: Vec<_> = g
            .mcp
            .iter()
            .map(|s| {
                let args = if crate::reverse_doc::research::key(s).is_some() {
                    "research"
                } else {
                    &s.args
                };
                json!([s.name, s.command, args])
            })
            .collect();
        let config = json!([
            "writer",
            writer.run,
            writer.version,
            g.workspace,
            dir,
            g.model,
            g.effort,
            g.docgen_routes,
            grants,
            system
        ]);
        let scope = format!("writer-{:x}", Sha256::digest(config.to_string()));
        if let Some(saved) = &writer.checkpoint {
            if saved.scope == scope && !saved.id.is_empty() {
                g.sessions
                    .entry(scope.clone())
                    .or_insert_with(|| saved.id.clone());
            }
        }
        Ok(scope)
    }

    pub async fn reset_channel_session(&self, key: &str) {
        let _guard = self.start_lock.lock().await;
        let mut g = self.inner.lock().await;
        if let Some(id) = g.sessions.remove(key) {
            g.applied.remove(&id);
        }
        g.active.forget(key);
        drop(g);
        self.persist_sessions().await;
    }

    /// Reuse validated live sessions, otherwise resume persisted history once.
    pub async fn acquire_session(&self, key: &str) -> Result<String, String> {
        self.acquire_session_with_action(key)
            .await
            .map(|(id, _)| id)
    }

    /// The action belongs to this acquisition, not a racy global "last action".
    pub async fn acquire_session_with_action(&self, key: &str) -> Result<(String, String), String> {
        self.acquire_session_with_turn_mcp(key, None).await
    }

    pub(crate) async fn acquire_session_with_turn_mcp(&self, key: &str, turn_mcp: Option<&crate::mcp::McpServerSpec>) -> Result<(String, String), String> {
        let _guard = self.start_lock.lock().await;
        let (workspace, existing, validated, mcp_servers) = {
            let g = self.inner.lock().await;
            let existing = g.sessions.get(key).cloned();
            let validated = existing
                .as_ref()
                .map(|id| g.active.matches(key, id))
                .unwrap_or(false);
            (
                g.workspace.clone(),
                existing,
                validated,
                if g.docgen_evidence.is_some() {
                    json!([])
                } else {
                    let mut specs = scoped_skywalking_specs(&g.mcp, &self.tag, key)?;
                    specs.extend(turn_mcp.cloned());
                    acp_mcp_servers(&specs)
                },
            )
        };
        // Even reuse requires a live current runtime, never just a persisted mapping.
        let (shared, writer) = self.parts().await?;
        // 熔断按（工作区 + MCP 配置）指纹生效：配置一改就立刻放行，30 秒后自动失效。
        let fingerprint = session_config_fingerprint(&workspace, &mcp_servers);
        let (id, action) = acquire_rpc_session_gated(
            &shared,
            &writer,
            &workspace,
            mcp_servers,
            existing.as_deref().filter(|_| turn_mcp.is_none()),
            validated && turn_mcp.is_none(),
            Some((&self.new_gate, fingerprint.as_str())),
        )
        .await?;
        // ACP receives this endpoint only on session/new. A scoped session is
        // transient so its endpoint never becomes part of the reuse mapping.
        if turn_mcp.is_some() {
            return Ok((id, action.into()));
        }
        let entry = {
            let mut g = self.inner.lock().await;
            if !shared.rpc.alive.load(Ordering::SeqCst) {
                return Err("DSH 进程已退出，会话恢复结果未应用".into());
            }
            g.sessions.insert(key.to_string(), id.clone());
            g.active.record(key, &id, action)
        };
        if action == "new" {
            self.persist_sessions().await;
        }
        // Reverse-doc ACP is host-owned and short-lived; registering it into
        // workspace.json makes Harness show phantom "stopped" chats next to
        // the interactive web sessions. Skip the workspace whitelist for those tags.
        if !is_reverse_doc_tag(&self.tag) {
            // DSH UI 的「按工作区」分组只认 workspace.json 里的 sessionIds 白名单；
            // ACP 只传 cwd，这里补登记。**每轮都补**：DSH 界面运行中会用内存态覆盖该
            // 文件，命中即返回（AlreadyRegistered 不写日志，免得刷屏）。
            let outcome = crate::dsh_workspace_registry::register_session(&workspace, &id);
            if outcome != crate::dsh_workspace_registry::RegisterOutcome::AlreadyRegistered {
                crate::wecom_log::write(
                    "dsh-workspace",
                    &format!(
                        "session={} outcome={}{}",
                        id,
                        outcome.token(),
                        outcome
                            .detail()
                            .map(|detail| format!(" detail={detail}"))
                            .unwrap_or_default()
                    ),
                );
            }
        }
        // JSON escaping prevents control characters in an opaque session id forging log lines.
        crate::wecom_log::write(
            "dsh-session-action",
            &json!({
                "action": entry.action, "id": entry.session_id, "generation": entry.generation
            })
            .to_string(),
        );
        Ok((id, action.into()))
    }

    pub(crate) async fn close_skill_session(&self, session: String) {
        if let Ok((shared, writer)) = self.parts().await {
            let _ = rpc_call(&shared, &writer, "session/close", json!({"sessionId":session}), Duration::from_secs(5)).await;
        }
    }

    /// A marker belongs to this engine and conversation, never another bot's
    /// otherwise identical OAP config. ACP binds the matching spec per session.
    pub async fn mark_skywalking_turn(&self, key: &str, token: &str) -> Result<(), String> {
        if token.trim().is_empty() {
            return Ok(());
        }
        let specs = self.inner.lock().await.mcp.clone();
        for spec in scoped_skywalking_specs(&specs, &self.tag, key)? {
            if let Some(path) = skywalking_spec_config(&spec) {
                std::fs::write(skywalking_turn_path(&path), token.trim())
                    .map_err(|_| "写入 SkyWalking 会话令牌失败".to_string())?;
            }
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub async fn session_action(&self, key: &str) -> Option<SessionAction> {
        self.inner.lock().await.active.actions.get(key).cloned()
    }

    /// 发起一轮 prompt；返回的 `DshTurn` 负责收流、回审批、取消。
    ///
    /// `prompt_blocks` 是 ACP 的 content block 数组（`text` / `image`）。纯文本回合也走这里
    /// （传一个 `{type:"text"}`）；vision 模型且宣告 image 能力时，编排层会内联 image block，
    /// 这样图片才真正进模型，而不是降级成文本 URL。
    pub async fn prompt(
        &self,
        session_id: &str,
        prompt_blocks: Vec<Value>,
    ) -> Result<DshTurn, String> {
        let (shared, writer) = self.parts().await?;
        Self::send_prompt(&shared, writer, session_id, prompt_blocks)
    }

    fn send_prompt(
        shared: &Arc<RuntimeShared>,
        writer: mpsc::UnboundedSender<Value>,
        session_id: &str,
        prompt_blocks: Vec<Value>,
    ) -> Result<DshTurn, String> {
        let (tx, rx) = mpsc::unbounded_channel();
        let rpc_id = shared.rpc.next_id();
        {
            let mut turns = shared.rpc.turns.lock().map_err(|e| e.to_string())?;
            turns.insert(
                session_id.to_string(),
                TurnSink {
                    prompt_id: rpc_id,
                    tx,
                },
            );
        }
        {
            let mut ids = shared.rpc.prompt_ids.lock().map_err(|e| e.to_string())?;
            ids.insert(rpc_id, session_id.to_string());
        }
        let frame = json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": prompt_blocks,
            }
        });
        if writer.send(frame).is_err() {
            if let Ok(mut ids) = shared.rpc.prompt_ids.lock() {
                ids.remove(&rpc_id);
            }
            if let Ok(mut turns) = shared.rpc.turns.lock() {
                if turns.get(session_id).map(|s| s.prompt_id) == Some(rpc_id) {
                    turns.remove(session_id);
                }
            }
            return Err("DSH 发送通道已关闭".into());
        }
        Ok(DshTurn {
            session_id: session_id.to_string(),
            events: rx,
            responder: DshResponder {
                writer,
                session_id: session_id.to_string(),
            },
            shared: Arc::clone(&shared.rpc),
            prompt_id: rpc_id,
        })
    }

    /// 当前工作区（出站脱敏与提示文案用）。
    pub async fn workspace(&self) -> String {
        self.inner.lock().await.workspace.clone()
    }

    /// 当前模型是否支持图片输入（ACP `promptCapabilities.image`）。
    /// 编排层据此决定把企微图片内联成 image block，还是降级成文本线索。
    pub async fn image_prompt_enabled(&self) -> bool {
        self.inner.lock().await.image_prompt
    }

    async fn parts(&self) -> Result<(Arc<RuntimeShared>, mpsc::UnboundedSender<Value>), String> {
        let g = self.inner.lock().await;
        match &g.runtime {
            Some(rt) if rt.shared.rpc.alive.load(Ordering::SeqCst) => {
                Ok((Arc::clone(&rt.shared), rt.writer.clone()))
            }
            _ => Err("DSH 引擎尚未就绪".into()),
        }
    }

    async fn set_state(&self, state: EngineState, detail: &str) {
        let mut g = self.inner.lock().await;
        g.state = state;
        g.detail = detail.to_string();
    }

    async fn teardown(&self) {
        let runtime = {
            let mut g = self.inner.lock().await;
            // 进程换了，探针会话、模型缓存、已下发的选择全部作废。
            g.probe = None;
            g.catalog = None;
            g.applied.clear();
            g.active.clear();
            g.image_prompt = false;
            g.state = EngineState::Stopped;
            g.runtime.take()
        };
        if let Some(mut rt) = runtime {
            rt.shared.retiring.store(true, Ordering::SeqCst);
            rt.shared.rpc.alive.store(false, Ordering::SeqCst);
            let _ = rt.child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), rt.child.wait()).await;
        }
    }

    /// 生成 patch、起进程、接上三条管道、握手。
    async fn start(&self, tier: Tier, workspace: &str) -> Result<String, String> {
        let workspace = workspace.to_string();
        let tag = self.tag.clone();
        let (policy, evidence, routes) = {
            let g = self.inner.lock().await;
            (
                g.docgen_policy.clone(),
                g.docgen_evidence.clone(),
                g.docgen_routes.clone(),
            )
        };
        let prepared = tokio::task::spawn_blocking(move || {
            prepare_launch(
                &tag,
                tier,
                &workspace,
                policy.as_ref(),
                evidence.as_deref(),
                &routes,
            )
        })
        .await
        .map_err(|e| format!("启动准备失败：{e}"))??;

        let mut cmd = tokio::process::Command::new(&prepared.program);
        cmd.args(&prepared.args)
            .current_dir(&prepared.workspace)
            .env("PATH", &prepared.path_value)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        {
            // tokio 的 Command 自带 creation_flags（Windows），不需要扩展 trait。
            cmd.creation_flags(0x0800_0000);
        }

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "启动 DSH 失败：找不到 Node.js / dsh，请先在「Harness」页安装 DeepSeek Harness"
                    .to_string()
            } else {
                format!("启动 DSH 失败：{e}")
            }
        })?;

        let stdin = child.stdin.take().ok_or("DSH 进程没有 stdin")?;
        let stdout = child.stdout.take().ok_or("DSH 进程没有 stdout")?;
        let stderr = child.stderr.take().ok_or("DSH 进程没有 stderr")?;

        let shared = Arc::new(RuntimeShared {
            rpc: Arc::new(RpcShared::new()),
            stderr: StdMutex::new(Vec::new()),
            retiring: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::unbounded_channel::<Value>();

        spawn_writer(stdin, rx);
        spawn_stdout_reader(stdout, Arc::clone(&shared), tx.clone());
        spawn_stderr_reader(stderr, Arc::clone(&shared));

        // 握手：dsh 的 initialize 不校验入参，但它是「进程真的活了」的第一个回包。
        let init = rpc_call(
            &shared,
            &tx,
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false } },
                "clientInfo": { "name": "ai-workbench-wecom", "version": env!("CARGO_PKG_VERSION") },
            }),
            INIT_TIMEOUT,
        )
        .await;
        let init = match init {
            Ok(value) => value,
            Err(e) => {
                // 握手失败要收掉子进程，否则会留一个没人管的 node。
                let tail = shared.stderr_tail();
                let _ = child.start_kill();
                let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
                return Err(if tail.is_empty() {
                    e
                } else {
                    format!("{e}\n{tail}")
                });
            }
        };

        let version = init
            .get("agentInfo")
            .and_then(|v| v.get("version"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        // ACP 宣告的 promptCapabilities.image：决定能否把企微图片内联成 image block。
        // 它反映「当前配置的模型」是否支持图片输入（dsh-acp 在 initialize 时按模型算）。
        let image_prompt = init
            .get("agentCapabilities")
            .and_then(|c| c.get("promptCapabilities"))
            .and_then(|p| p.get("image"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let mut g = self.inner.lock().await;
        g.active.started();
        g.runtime = Some(Runtime {
            child,
            writer: tx,
            shared,
            version: version.clone(),
            cli_version: prepared.cli_version.clone(),
        });
        g.mirror = prepared.mirror;
        g.image_prompt = image_prompt;
        Ok(version)
    }

    /// 应用退出时同步收掉子进程（`RunEvent::Exit` 的闭包里不能 await）。
    /// 正常路径走 `stop()`；这里只是防止留下一只没人管的 node。
    pub fn kill_now(&self) {
        if let Ok(mut g) = self.inner.try_lock() {
            g.active.clear();
            g.applied.clear();
            if let Some(mut rt) = g.runtime.take() {
                rt.shared.retiring.store(true, Ordering::SeqCst);
                rt.shared.rpc.alive.store(false, Ordering::SeqCst);
                let _ = rt.child.start_kill();
            }
        }
    }

    async fn persist_sessions(&self) {
        // Reverse-doc checkpoints belong to the job in SQLite, never a shared IM namespace.
        if is_reverse_doc_tag(&self.tag) {
            return;
        }
        let map = {
            let g = self.inner.lock().await;
            g.sessions.clone()
        };
        let tag = self.tag.clone();
        let _ = tokio::task::spawn_blocking(move || write_sessions(&tag, &map)).await;
    }
}

fn acp_mcp_servers(mcp: &[crate::mcp::McpServerSpec]) -> Value {
    Value::Array(
        mcp.iter()
            .filter(|s| !s.name.trim().is_empty() && !s.command.trim().is_empty())
            .map(|s| {
                json!({
                    "name": s.name.trim(), "command": s.command.trim(),
                    "args": crate::mcp::split_args(&s.args), "env": []
                })
            })
            .collect(),
    )
}

/// Shared production/mock seam. Resume only falls through to `session/new` when the
/// peer marks the session missing/expired, or returns an opaque ACP Internal error
/// (common after process restart when the on-disk id is already dead). Auth /
/// already_active / ambiguous combo messages stay fail-closed so we do not silently
/// drop history while another turn still owns the session.
async fn acquire_rpc_session(
    shared: &Arc<RuntimeShared>,
    writer: &mpsc::UnboundedSender<Value>,
    workspace: &str,
    mcp_servers: Value,
    existing: Option<&str>,
    validated: bool,
) -> Result<(String, &'static str), String> {
    acquire_rpc_session_gated(
        shared,
        writer,
        workspace,
        mcp_servers,
        existing,
        validated,
        None,
    )
    .await
}

/// `gate` =（熔断状态, 当前配置指纹）。`session/new` 前的确定性配置错误会被记住，
/// 30 秒内同一配置不再重试——每次失败的 `session/new` 都会在 DSH 侧留一个空壳会话。
async fn acquire_rpc_session_gated(
    shared: &Arc<RuntimeShared>,
    writer: &mpsc::UnboundedSender<Value>,
    workspace: &str,
    mcp_servers: Value,
    existing: Option<&str>,
    validated: bool,
    gate: Option<(&SessionNewGate, &str)>,
) -> Result<(String, &'static str), String> {
    if let Some(id) = existing {
        if validated {
            return Ok((id.into(), "reuse"));
        }
        let params = json!({ "sessionId": id, "cwd": workspace, "mcpServers": mcp_servers });
        match rpc_call_typed(shared, writer, "session/resume", params, SESSION_TIMEOUT).await {
            Ok(result) => {
                if !result.is_object() {
                    return Err("DSH resume 返回格式错误，保留原历史映射".into());
                }
                // ACP resume may omit sessionId; if supplied it must be the requested identity.
                if let Some(returned) = result.get("sessionId") {
                    if returned.as_str() != Some(id) {
                        return Err("DSH resume 返回了不同的 sessionId，保留原历史映射".into());
                    }
                }
                return Ok((id.into(), "resume"));
            }
            Err(error) if error.resume_can_recreate() => {
                crate::wecom_log::write(
                    "dsh-session-action",
                    &format!("resume→new reason={}", error.text()),
                );
            }
            Err(error) => return Err(format!("session/resume 失败：{}", error.text())),
        }
    }
    if let Some((gate, fingerprint)) = gate {
        if let Some(message) = gate.blocked(fingerprint) {
            crate::wecom_log::write(
                "dsh-session-action",
                "new-blocked reason=deterministic_config",
            );
            return Err(format!(
                "DSH 会话创建已熔断（同一配置 30 秒内不重复尝试，避免在 DSH 侧堆积空会话）：{message}"
            ));
        }
    }
    let created = match rpc_call_typed(
        shared,
        writer,
        "session/new",
        json!({ "cwd": workspace, "mcpServers": mcp_servers }),
        SESSION_TIMEOUT,
    )
    .await
    {
        Ok(value) => value,
        Err(error) => {
            if let Some((gate, fingerprint)) = gate {
                if classify_new_session_failure(&error) == NewSessionFailure::DeterministicConfig {
                    gate.record(fingerprint, &error.text());
                }
            }
            return Err(format!("session/new 失败：{}", error.text()));
        }
    };
    if let Some((gate, _)) = gate {
        gate.clear();
    }
    let id = created
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "DSH 没有返回 sessionId".to_string())?;
    Ok((id.into(), "new"))
}

/// 会话创建失败的 30 秒熔断状态：同一（工作区 + MCP 配置）指纹只记住最近一次
/// 确定性失败，30 秒后或配置变化自动失效。
#[derive(Default)]
pub(crate) struct SessionNewGate {
    state: StdMutex<Option<NewSessionFailureMemo>>,
}

struct NewSessionFailureMemo {
    fingerprint: String,
    message: String,
    at: std::time::Instant,
}

impl SessionNewGate {
    fn blocked(&self, fingerprint: &str) -> Option<String> {
        let mut state = match self.state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(memo) = state.as_ref() else {
            return None;
        };
        if memo.fingerprint != fingerprint {
            // 配置变了：旧失败不能代表这次输入。
            return None;
        }
        if memo.at.elapsed() < NEW_SESSION_FAILURE_COOLDOWN {
            return Some(memo.message.clone());
        }
        *state = None;
        None
    }

    fn record(&self, fingerprint: &str, message: &str) {
        let mut state = match self.state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        *state = Some(NewSessionFailureMemo {
            fingerprint: fingerprint.to_string(),
            message: message.to_string(),
            at: std::time::Instant::now(),
        });
    }

    fn clear(&self) {
        let mut state = match self.state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        *state = None;
    }
}

/// 确定性配置错误才熔断；`cwd does not match` 属于"旧映射该重建"的正常分支。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewSessionFailure {
    /// 参数级错误（-32602 且指向 mcpServers / invalid params）：同一配置重试必然再失败。
    DeterministicConfig,
    /// 进程/传输层瞬时错误：不熔断，下一条消息可以再试。
    TransientInternal,
    Other,
}

fn classify_new_session_failure(error: &RpcFailure) -> NewSessionFailure {
    let RpcFailure::Remote(err) = error else {
        return NewSessionFailure::TransientInternal;
    };
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let code = err.get("code").and_then(Value::as_i64);
    // 旧映射指向别的工作区：session/new 是正确后续，不能熔断。
    if message.contains("cwd does not match") {
        return NewSessionFailure::Other;
    }
    if code == Some(-32602)
        && (message.contains("invalid params")
            || message.contains("mcpservers")
            || message.contains("additionaldirectories"))
    {
        return NewSessionFailure::DeterministicConfig;
    }
    if code == Some(-32603) || message.contains("internal error") {
        return NewSessionFailure::TransientInternal;
    }
    NewSessionFailure::Other
}

/// 熔断指纹：工作区 + 序列化后的 MCP 配置。配置一变化（如修好 MCP 参数），
/// 指纹随之变化，立即放行新的 session/new。
fn session_config_fingerprint(workspace: &str, mcp_servers: &Value) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(workspace.as_bytes());
    hasher.update(b"\0");
    hasher.update(mcp_servers.to_string().as_bytes());
    hasher.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Debug)]
enum RpcFailure {
    Remote(Value),
    Transport(String),
}

impl RpcFailure {
    fn text(&self) -> String {
        match self {
            Self::Remote(error) => rpc_error_text(error),
            Self::Transport(error) => error.clone(),
        }
    }

    fn session_unavailable(&self) -> bool {
        let Self::Remote(error) = self else {
            return false;
        };
        // Numeric JSON-RPC Internal/InvalidParams codes and human messages are not
        // session-lifetime evidence. Unknown server versions fail closed.
        match error.pointer("/data/code").and_then(Value::as_str) {
            Some("session_not_found" | "session_expired") => true,
            Some("not_found" | "expired") => {
                // A bare `expired` could mean an auth token or an MCP resource.
                error.pointer("/data/resource").and_then(Value::as_str) == Some("session")
            }
            _ => false,
        }
    }

    /// Whether resume may discard the old mapping and open `session/new` this turn.
    fn resume_can_recreate(&self) -> bool {
        if self.session_unavailable() {
            return true;
        }
        let Self::Remote(error) = self else {
            return false;
        };
        // Structured data.code that did not qualify as session_unavailable → fail closed
        // (already_active / auth / bare not_found without resource=session, etc.).
        if error
            .pointer("/data/code")
            .and_then(Value::as_str)
            .is_some()
        {
            return false;
        }
        let msg = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        // Ambiguous combo / concurrent ownership / auth — do not guess.
        if msg.contains("already_active")
            || msg.contains("already active")
            || msg.contains("not found, expired or already")
            || msg.contains("unauthenticated")
            || msg.contains("auth failed")
            || msg.contains("unauthorized")
        {
            return false;
        }
        let code = error.get("code").and_then(Value::as_i64);
        // Workspace changed while sessions.json still points at an old ACP session.
        // Old history is for the wrong tree — safe to open session/new with current cwd.
        if code == Some(-32602) && msg.contains("cwd does not match") {
            return true;
        }
        // Opaque Internal error after process restart: on-disk id is typically dead.
        // Require the ACP message (empty message alone is too weak without structure).
        // Skip "Internal error: turn failed: …" — that belongs to prompt, not resume lifetime.
        code == Some(-32603) && msg.starts_with("internal error") && !msg.contains("turn failed")
    }
}

/// 可克隆的回执句柄：审批等待任务在回合主循环之外应答 ACP。
#[derive(Clone)]
pub struct DshResponder {
    writer: mpsc::UnboundedSender<Value>,
    session_id: String,
}

impl DshResponder {
    /// 取消当前回合（DSH 侧停止根活动）。
    pub fn cancel(&self) {
        let _ = self.writer.send(json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": { "sessionId": self.session_id },
        }));
    }

    /// 回执一次授权：`Some(optionId)` = 选它，`None` = cancelled。
    pub fn answer_permission(&self, rpc_id: u64, option_id: Option<&str>) {
        let result = match option_id {
            Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
            None => json!({ "outcome": { "outcome": "cancelled" } }),
        };
        let _ = self.writer.send(json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "result": result,
        }));
    }
}

/// 一回合：收 update / 审批 / 应答，并负责把会话从共享表里摘掉。
pub struct DshTurn {
    pub session_id: String,
    pub events: mpsc::UnboundedReceiver<DshEvent>,
    responder: DshResponder,
    shared: Arc<RpcShared>,
    prompt_id: u64,
}

impl DshTurn {
    pub async fn next(&mut self) -> Option<DshEvent> {
        self.events.recv().await
    }

    pub fn responder(&self) -> DshResponder {
        self.responder.clone()
    }

    /// 取消当前回合（DSH 侧停止根活动）。
    pub fn cancel(&self) {
        self.responder.cancel();
    }

    /// 回执一次授权：`Some(optionId)` = 选它，`None` = cancelled。
    #[allow(dead_code)]
    pub fn answer_permission(&self, rpc_id: u64, option_id: Option<&str>) {
        self.responder.answer_permission(rpc_id, option_id);
    }

    fn cleanup(&self) {
        if let Ok(mut ids) = self.shared.prompt_ids.lock() {
            ids.remove(&self.prompt_id);
        }
        // 仅摘掉本轮 sink：日志补查续写会先 insert 新 prompt，再 drop 旧 DshTurn，
        // 无条件 remove(session_id) 会误关新回合通道 →「响应意外结束」。
        if let Ok(mut turns) = self.shared.turns.lock() {
            if turns.get(&self.session_id).map(|s| s.prompt_id) == Some(self.prompt_id) {
                turns.remove(&self.session_id);
            }
        }
    }
}

impl Drop for DshTurn {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// 从 `session/request_permission` 的 params 里挑出「允许一次 / 拒绝」的选项 id。
/// dsh 固定发 `allow-once` / `reject-once`，这里按 kind 兜底，别写死字符串。
pub fn permission_options(params: &Value) -> (Option<String>, Option<String>) {
    let mut allow = None;
    let mut reject = None;
    if let Some(options) = params.get("options").and_then(|v| v.as_array()) {
        for opt in options {
            let kind = opt.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            let id = opt
                .get("optionId")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            match kind {
                "allow_once" | "allow_always" if allow.is_none() => allow = id,
                "reject_once" | "reject_always" if reject.is_none() => reject = id,
                _ => {}
            }
        }
    }
    (allow, reject)
}

/// 审批提示里的一句话摘要：dsh 的 ACP 请求只带 `toolCallId`、不带 title，
/// 所以标题缺失时回落到调用方给的「最近一步」，两者都没有才给中性描述。
///
/// 返回值只有动作描述：提示行是 `🔐 <摘要>`，不加引擎名，也不加
/// 「需要你确认」这类前缀。
pub fn permission_summary(params: &Value, recent: &str) -> String {
    if let Some(title) = params
        .get("toolCall")
        .and_then(|t| t.get("title"))
        .and_then(|v| v.as_str())
        .map(one_line)
        .map(|t| strip_engine_prefix(&t))
        .filter(|s| !s.is_empty())
    {
        return title;
    }
    let recent = one_line(recent);
    if !recent.is_empty() && recent != "正在思考" {
        return format!("最近一步「{}」需要授权", truncate_chars(&recent, 60));
    }
    "一个操作需要授权（DSH 未说明具体动作）".to_string()
}

/// dsh 自带的权限请求标题有时是「DeepSeek Harness 需要你确认：…」这种整句
/// （前缀还可能重复出现）。企微提示行已经有 🔐 和「回复 N 同意/拒绝」的操作
/// 说明，这里把引擎名与前缀剥掉，只留动作本身；剥完为空则交给调用方兜底。
fn strip_engine_prefix(title: &str) -> String {
    let mut out = title.to_string();
    for pat in [
        "DeepSeek Harness 需要你确认：",
        "DeepSeek Harness 需要你确认:",
        "DeepSeek Harness 需要你确认",
        "DeepSeek Harness",
    ] {
        out = out.replace(pat, "");
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 折叠空白：审批提示是单条聊天消息，摘要里的换行会打断提示结构。
fn one_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max).collect();
    format!("{head}…")
}

/// 把企微下载到的字节内联成一个 ACP image content block（`{type,mimeType,data}`）。
/// dsh-acp 只认 png/jpeg/webp/gif，其余回退 jpeg（企微图片实际都是这四种之一）。
pub fn acp_image_block(media_type: &str, data_base64: &str) -> Value {
    json!({
        "type": "image",
        "mimeType": crate::wecom_media::normalize_image_media_type(media_type),
        "data": data_base64,
    })
}

/// ACP 文本 content block。
pub fn acp_text_block(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

struct PreparedLaunch {
    program: PathBuf,
    args: Vec<String>,
    workspace: PathBuf,
    path_value: String,
    mirror: Option<MirrorReport>,
    /// 安装包版本（`@deepseek-ai/dsh` 的 version）
    cli_version: String,
}

/// 阻塞部分：解析 CLI、清陈旧凭证锁、写 patch、校验工作区。
fn prepare_launch(
    tag: &str,
    tier: Tier,
    workspace: &str,
    docgen: Option<&(String, bool)>,
    evidence: Option<&str>,
    routes: &[String],
) -> Result<PreparedLaunch, String> {
    let workspace = PathBuf::from(workspace.trim());
    if !workspace.is_absolute() {
        return Err("DSH 工作区必须是绝对路径".into());
    }
    if !workspace.is_dir() {
        return Err(format!("DSH 工作区不存在：{}", workspace.display()));
    }
    let path_value = dsh_commands::dsh_path_value();
    let version = dsh_commands::dsh_installed_version().ok_or_else(|| {
        "未检测到 DeepSeek Harness：请在「Harness」页安装后再启用 DSH 引擎".to_string()
    })?;
    // ACP 档用托管凭证库；上一次异常退出留下的空锁会让 DSH 等到超时。
    dsh_commands::dsh_clear_stale_lock();
    // 先镜像 DSH 的组合：没有这一步，acp 档只有 deepseek-official，跑起来就是
    // 「no API key for provider route」。
    let mirror = wecom_dsh_profile::dsh_profiles_root()
        .ok_or_else(|| "找不到用户目录（USERPROFILE）".to_string())
        .and_then(|root| wecom_dsh_profile::mirror_profiles(&root))
        .map_err(|e| format!("镜像 DSH 配置失败：{e}"))?;
    if let Some(warn) = &mirror.warning {
        eprintln!("[wecom-dsh] profile 镜像提示：{warn}");
    }
    let cli = dsh_commands::dsh_cli(&path_value)?;
    let patch = write_permission_patch(tag, tier, &workspace)?;
    // 会话标题前缀：ACP 面没有改名接口，只能由自带插件在 DSH 写完 session/title 后
    // 再补一条同源标题。企微、微信、逆向工程按实际引擎来源区分标签。
    // 这是纯展示增强，写不进去只降级为「没有前缀」，不能连累引擎启动。
    if let Err(err) = install_channel_title_prefix(&patch, tag, title_label_for_tag(tag)) {
        eprintln!("[wecom-dsh] 会话标题前缀未启用：{err}");
    }
    if let Some((doc_dir, readonly)) = docgen {
        let ready = patch.with_file_name(docgen_ready_file_name(tag));
        if ready.exists() {
            std::fs::remove_file(&ready).map_err(|e| e.to_string())?;
        }
        let guard = patch.with_file_name(format!("docgen-guard-{tag}.mjs"));
        std::fs::write(&guard, include_str!("docgen_guard.mjs")).map_err(|e| e.to_string())?;
        let extra = docgen_patch_yaml(
            &guard, &ready, &workspace, doc_dir, *readonly, evidence, routes,
        )?;
        append_patch_rows(&patch, &extra)?;
    }

    let mut args = cli.args;
    args.push("--profile".into());
    args.push("acp".into());
    args.push("--patch".into());
    args.push(patch.to_string_lossy().to_string());
    eprintln!(
        "[wecom-dsh] 启动 dsh {version}：{} ({} {} · 镜像 {} 个 bundle)",
        cli.command_line,
        tier.label(),
        workspace.display(),
        mirror.bundles
    );
    Ok(PreparedLaunch {
        program: cli.program,
        args,
        workspace,
        path_value,
        mirror: Some(mirror),
        cli_version: version,
    })
}

/// 把 ACP 的 `configOptions` 解析成「按 provider 分组的模型 + 顺便带出思考强度」。
pub fn parse_config_options(options: &Value) -> DshModelCatalog {
    let mut catalog = DshModelCatalog {
        current: String::new(),
        groups: Vec::new(),
        effort: None,
    };
    let Some(list) = options.as_array() else {
        return catalog;
    };
    for option in list {
        match option.get("id").and_then(|v| v.as_str()).unwrap_or("") {
            "model" => {
                catalog.current = option
                    .get("currentValue")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let Some(groups) = option.get("options").and_then(|v| v.as_array()) else {
                    continue;
                };
                for group in groups {
                    let group_id = group
                        .get("group")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let group_name = group
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(group_id.as_str())
                        .to_string();
                    let group_name = repair_catalog_label(&group_name);
                    let entries = group
                        .get("options")
                        .and_then(|v| v.as_array())
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|item| {
                                    Some(DshModelOption {
                                        value: item.get("value")?.as_str()?.to_string(),
                                        name: item
                                            .get("name")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_string(),
                                        description: item
                                            .get("description")
                                            .and_then(|v| v.as_str())
                                            .map(str::to_string),
                                    })
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    catalog.groups.push(DshModelGroup {
                        group: group_id,
                        name: group_name,
                        options: entries,
                    });
                }
            }
            "reasoning_effort" => {
                let entries = option
                    .get("options")
                    .and_then(|v| v.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| {
                                Some(DshModelOption {
                                    value: item.get("value")?.as_str()?.to_string(),
                                    name: item
                                        .get("name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                    description: item
                                        .get("description")
                                        .and_then(|v| v.as_str())
                                        .map(str::to_string),
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                catalog.effort = Some(DshEffort {
                    current: option
                        .get("currentValue")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    options: entries,
                });
            }
            _ => {}
        }
    }
    catalog
}

/// Parse ACP model option values shaped like `["provider","model"]`.
fn parse_model_tuple(value: &str) -> Option<(String, String)> {
    let parsed: serde_json::Value = serde_json::from_str(value.trim()).ok()?;
    let parts = parsed.as_array()?;
    if parts.len() != 2 {
        return None;
    }
    let provider = parts[0].as_str()?.trim();
    let model = parts[1].as_str()?.trim();
    if provider.is_empty() || model.is_empty() {
        return None;
    }
    Some((provider.to_owned(), model.to_owned()))
}

fn provider_related(left: &str, right: &str) -> bool {
    let left = left.to_ascii_lowercase();
    let right = right.to_ascii_lowercase();
    !left.is_empty()
        && !right.is_empty()
        && (left == right || left.starts_with(&right) || right.starts_with(&left))
}

fn provider_matches(
    requested: &str,
    option_provider: &str,
    group_id: &str,
    group_name: &str,
) -> bool {
    provider_related(requested, option_provider)
        || provider_related(requested, group_id)
        || group_name
            .to_ascii_lowercase()
            .starts_with(&requested.to_ascii_lowercase())
}

fn catalog_model_labels(catalog: &DshModelCatalog) -> Vec<String> {
    catalog
        .groups
        .iter()
        .flat_map(|group| {
            group.options.iter().map(|option| {
                if option.name.trim().is_empty() {
                    option.value.clone()
                } else {
                    format!("{}（{}）", option.name, group.name)
                }
            })
        })
        .collect()
}

fn missing_catalog_model_error(catalog: &DshModelCatalog, requested: &str) -> String {
    let labels = catalog_model_labels(catalog);
    if labels.is_empty() {
        format!(
            "所选模型不在 DSH 可用目录中，请刷新或重新选择（当前目录为空）。请求值：{requested}"
        )
    } else {
        let preview: Vec<_> = labels.into_iter().take(8).collect();
        format!(
            "所选模型不在 DSH 可用目录中，请刷新或重新选择。请求值：{requested}；当前可用：{}",
            preview.join("、")
        )
    }
}

fn ambiguous_catalog_model_error(requested: &str, candidates: &[(String, String)]) -> String {
    let preview: Vec<_> = candidates
        .iter()
        .take(8)
        .map(|(value, name)| {
            if name.trim().is_empty() {
                value.clone()
            } else {
                format!("{name} → {value}")
            }
        })
        .collect();
    format!(
        "所选模型在 DSH 目录中有多条匹配，请刷新后从列表明确选择一条线路。请求值：{requested}；候选：{}",
        preview.join("、")
    )
}

/// Map a saved / requested DSH model id onto the live ACP catalog.
/// Exact `option.value` wins; otherwise a unique `[provider, model]` remap is allowed
/// when the provider key drifted (e.g. `sub2api` ↔ `sub2`) but the model id is unique.
pub fn resolve_catalog_model(catalog: &DshModelCatalog, requested: &str) -> Result<String, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("未指定 DSH 模型".into());
    }
    if catalog
        .groups
        .iter()
        .flat_map(|group| group.options.iter())
        .any(|option| option.value == requested)
    {
        return Ok(requested.to_owned());
    }
    let Some((provider, model_id)) = parse_model_tuple(requested) else {
        return Err(missing_catalog_model_error(catalog, requested));
    };

    let mut related = Vec::new();
    let mut same_model = Vec::new();
    for group in &catalog.groups {
        for option in &group.options {
            let Some((option_provider, option_model)) = parse_model_tuple(&option.value) else {
                continue;
            };
            if option_model != model_id {
                continue;
            }
            let label = if option.name.trim().is_empty() {
                option.value.clone()
            } else {
                format!("{}（{}）", option.name, group.name)
            };
            same_model.push((option.value.clone(), label.clone()));
            if provider_matches(&provider, &option_provider, &group.group, &group.name) {
                related.push((option.value.clone(), label));
            }
        }
    }
    related.sort_by(|a, b| a.0.cmp(&b.0));
    related.dedup_by(|a, b| a.0 == b.0);
    same_model.sort_by(|a, b| a.0.cmp(&b.0));
    same_model.dedup_by(|a, b| a.0 == b.0);

    match related.len() {
        1 => Ok(related[0].0.clone()),
        n if n > 1 => Err(ambiguous_catalog_model_error(requested, &related)),
        _ => match same_model.len() {
            1 => Ok(same_model[0].0.clone()),
            n if n > 1 => Err(ambiguous_catalog_model_error(requested, &same_model)),
            _ => Err(missing_catalog_model_error(catalog, requested)),
        },
    }
}

fn model_rejected_by_catalog(error: &str) -> bool {
    if !error.contains("应用模型失败") {
        return false;
    }
    let lower = error.to_lowercase();
    (lower.contains("unknown model") || lower.contains("unknown model option"))
        && (lower.contains("-32602") || lower.contains("invalid params"))
}

/// 把 DSH 的原始报错翻成可操作的话（缺 key / 未登录 / maxTokens / 会话恢复是最常见的几类）。
/// Transient provider / network failures worth retrying with backoff.
/// Permanent -32603 cases (missing key, maxTokens, session) stay false.
pub fn is_transient_turn_error(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    if lower.contains("no api key")
        || lower.contains("missing_credential")
        || lower.contains("account_sign_in_required")
        || lower.contains("max_completion_tokens")
        || (lower.contains("max_tokens") && lower.contains("too large"))
        || lower.contains("session/resume")
        || lower.contains("resume 失败")
        || lower.contains("resume失败")
        || lower.contains("宿主回收")
        || (lower.contains("本轮结束") && lower.contains("文档任务引擎"))
    {
        return false;
    }
    lower.contains("concurrency limit")
        || (lower.contains("并发")
            && (lower.contains("限流") || lower.contains("上限") || lower.contains("请稍后")))
        || lower.contains("模型服务并发受限")
        || lower.contains("模型服务限流")
        || (lower.contains("429")
            && (lower.contains("rate") || lower.contains("too many") || lower.contains("限流")))
        || lower.contains("connection error")
        || lower.contains("connection reset")
        || lower.contains("econnreset")
        || lower.contains("econnrefused")
        || lower.contains("etimedout")
        || lower.contains("socket hang up")
        || lower.contains("network error")
        || lower.contains("模型服务连接中断")
        || lower.contains("503")
        || lower.contains("502")
}

pub fn friendly_turn_error(raw: &str) -> String {
    let lower = raw.to_lowercase();
    // Already rewritten by a previous pass — keep stable for retries / UI.
    if raw.starts_with("DSH 里这个模型没有可用的密钥")
        || raw.starts_with("当前模型的输出上限")
        || raw.starts_with("模型服务并发受限")
        || raw.starts_with("模型服务连接中断")
        || raw.starts_with("模型服务限流")
        || raw.starts_with("上一轮还在处理")
        || raw.starts_with("DSH 会话鉴权失败")
        || raw.starts_with("DSH 会话已失效")
        || raw.starts_with("文档任务引擎已由宿主回收")
        || raw.starts_with("所选模型不在 DSH 可用目录中")
        || raw.starts_with("所选模型在 DSH 目录中有多条匹配")
    {
        return raw.to_string();
    }
    if model_rejected_by_catalog(raw)
        || (lower.contains("unknown model option") && lower.contains("-32602"))
    {
        return format!("所选模型不在 DSH 可用目录中，请刷新或重新选择。（原始错误：{raw}）");
    }
    if lower.contains("宿主回收") || (lower.contains("文档任务引擎") && lower.contains("本轮结束"))
    {
        return "文档任务引擎已由宿主回收，本轮结束".into();
    }
    if lower.contains("no api key")
        || lower.contains("missing_credential")
        || lower.contains("account_sign_in_required")
    {
        return format!(
            "DSH 里这个模型没有可用的密钥或登录：请在 Harness → 模型页给对应 provider 配好 key / 登录，或在上面的「DSH 模型」里换一个有凭据的模型。（原始错误：{raw}）"
        );
    }
    if lower.contains("max_completion_tokens")
        || (lower.contains("max_tokens") && lower.contains("too large"))
        || (lower.contains("param incorrect") && lower.contains("token"))
    {
        return format!(
            "当前模型的输出上限（maxTokens）设得过大，接口已拒绝。请到 DSH → 模型页把该模型的最长输出调到 ≤131072（建议 8192–32768），再到本页点「重新同步」并重连通道；新版本镜像也会自动钳制过大值。（原始错误：{raw}）"
        );
    }
    if lower.contains("concurrency limit")
        || (lower.contains("concurrency") && lower.contains("limit"))
    {
        return format!(
            "模型服务并发受限：当前账号同时进行的请求过多，请稍后重试，或换一个 provider / 降低其它窗口的并发。（原始错误：{raw}）"
        );
    }
    // 上游（模型服务商 / 中转站）连不上：DSH 只会回一句 Connection error
    if lower.contains("connection error")
        || lower.contains("connection reset")
        || lower.contains("econnreset")
        || lower.contains("econnrefused")
        || lower.contains("etimedout")
        || lower.contains("socket hang up")
        || lower.contains("network error")
    {
        return format!(
            "模型服务连接中断（DSH 报 Connection error）：多半是中转站/代理断流或网络超时，不是本地配置问题。先去「回答设置」换一个模型或 provider 试同样的问题，能通就说明原来那条通道有问题。本轮采集点没有推进，修好后点「立即更新」或等下一次定时，会把同一批变更重新跑一遍。（原始错误：{raw}）"
        );
    }
    if lower.contains("429") && (lower.contains("rate") || lower.contains("too many")) {
        return format!(
            "模型服务限流（429）：这一轮调用被拒。等几分钟再试，或换一个 provider / 调低并发。（原始错误：{raw}）"
        );
    }
    if lower.contains("session/resume")
        || lower.contains("resume 失败")
        || lower.contains("resume失败")
    {
        if lower.contains("already_active") || lower.contains("already active") {
            return format!(
                "上一轮还在处理，请稍后再问，或发「停止」后重试；仍卡住可发「新对话」。"
            );
        }
        if lower.contains("unauthenticated")
            || lower.contains("auth failed")
            || lower.contains("unauthorized")
        {
            return format!(
                "DSH 会话鉴权失败：请检查 Harness 登录/密钥，或在设置里重启企微通道；也可发「新对话」再试。"
            );
        }
        return format!(
            "DSH 会话已失效。请发「新对话」后再问；仍不行请到设置 → IM机器人 → 企业微信重启通道。"
        );
    }
    raw.to_string()
}

pub(crate) fn engine_dir() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from)?;
    let dir = base.join("com.ai-workbench.app").join("wecom-dsh");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// 内置 SkyWalking MCP：OAP 已配置时返回随会话下发的 MCP server spec，未配置返回 None。
///
/// 配置 JSON 写到应用数据目录，以当前程序的 `--skywalking-mcp` 模式启动。
/// `wecom-dsh\mcp\`。配置内容哈希进文件名：地址 / 鉴权 header / 时区任一变化都会
/// 改变 spec 的 args，`set_mcp` 的比较随之触发退役，活动会话不会沿用旧配置。
/// 写入失败只让本轮日志能力缺失，不阻断通道 apply。
pub(crate) fn ensure_skywalking_mcp_spec(
    addr: &str,
    header: &str,
    tz_offset_minutes: Option<i32>,
) -> Result<Option<crate::mcp::McpServerSpec>, String> {
    let addr = addr.trim();
    if addr.is_empty() {
        return Ok(None);
    }
    let executable = std::env::current_exe().map_err(|_| "无法定位 SkyWalking MCP 程序")?;
    let dir = engine_dir().ok_or("找不到应用数据目录")?.join("mcp");
    ensure_skywalking_mcp_spec_in(&dir, &executable, addr, header, tz_offset_minutes)
}

/// Profile-bound enterprise business API. Remote writes are available only for
/// Full; the server itself checks the sealed permission on every invocation.
pub(crate) fn ensure_business_mcp_spec(
    corp_id: &str,
    corp_secret: &str,
    permission: &str,
) -> Result<Option<crate::mcp::McpServerSpec>, String> {
    let executable = std::env::current_exe().map_err(|_| "无法定位企微业务 MCP 程序")?;
    let directory = engine_dir().ok_or("找不到应用数据目录")?.join("mcp");
    crate::im_business_mcp::ensure_spec(&directory, &executable, corp_id, corp_secret, permission)
}

/// 内置只读 git MCP：让 DSH 文档任务自己查完整 diff / 历史 / blame，
/// 而不是由宿主把 git 输出拼进提示词。脚本随二进制内嵌，写到应用数据目录，
/// 用绝对 `node.exe` 启动（ACP 要求 command 是绝对路径）。
pub(crate) fn ensure_docgen_git_mcp_spec(
    workspace: &str,
) -> Result<crate::mcp::McpServerSpec, String> {
    let node = crate::dsh_commands::node_exe(&crate::dsh_commands::dsh_path_value())
        .ok_or("未找到 node.exe：DSH 依赖的 Node 运行时不可用")?;
    let dir = engine_dir().ok_or("找不到应用数据目录")?.join("mcp");
    ensure_docgen_git_mcp_spec_in(&dir, &node, workspace)
}

fn ensure_docgen_git_mcp_spec_in(
    dir: &std::path::Path,
    node_exe: &std::path::Path,
    workspace: &str,
) -> Result<crate::mcp::McpServerSpec, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建 mcp 目录失败：{e}"))?;
    // Concurrent readers can start while another reader is importing the script.
    use sha2::{Digest, Sha256};
    let source = include_str!("docgen_git_mcp.mjs");
    let hash = Sha256::digest(source.as_bytes());
    let script = dir.join(format!("docgen-git-{hash:x}.mjs"));
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    if std::fs::read_to_string(&script).as_deref().ok() != Some(source) {
        std::fs::write(&script, source).map_err(|e| format!("写入文档 git MCP 脚本失败：{e}"))?;
    }
    Ok(crate::mcp::McpServerSpec {
        name: "docgen-git".into(),
        command: node_exe.to_string_lossy().to_string(),
        args: format!("\"{}\" \"{}\"", script.display(), workspace.trim()),
    })
}

/// SkyWalking MCP 的配置文件名由 `{addr, header, tzOffsetMinutes}` 的内容哈希决定：
/// 地址 / 鉴权 / 时区任一变化都换名，`set_mcp` 的比较随之触发退役。
/// 「回合令牌」与配置同目录同前缀（`<配置>.turn`），`mark_skywalking_turn` 也走这里，
/// 两侧文件名必须一致，否则令牌会写到 MCP 读不到的位置。
fn skywalking_config_path(
    dir: &std::path::Path,
    addr: &str,
    header: &str,
    tz_offset_minutes: Option<i32>,
) -> Result<(std::path::PathBuf, Vec<u8>), String> {
    use sha2::Digest;
    let config = serde_json::json!({
        "addr": addr.trim(),
        "header": header.trim(),
        "tzOffsetMinutes": tz_offset_minutes,
    });
    let body = serde_json::to_vec(&config).map_err(|e| e.to_string())?;
    let digest = sha2::Sha256::digest(&body);
    let tag: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    Ok((dir.join(format!("skywalking-mcp-{tag}.json")), body))
}

/// 回合令牌路径：与配置 JSON 同目录、同前缀。
fn skywalking_turn_path(config_path: &std::path::Path) -> std::path::PathBuf {
    let mut name = config_path.as_os_str().to_os_string();
    name.push(".turn");
    std::path::PathBuf::from(name)
}

fn ensure_skywalking_mcp_spec_in(
    dir: &std::path::Path,
    executable: &std::path::Path,
    addr: &str,
    header: &str,
    tz_offset_minutes: Option<i32>,
) -> Result<Option<crate::mcp::McpServerSpec>, String> {
    let addr = addr.trim();
    if addr.is_empty() {
        return Ok(None);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("创建 mcp 目录失败：{e}"))?;
    let (config_path, body) = skywalking_config_path(dir, addr, header, tz_offset_minutes)?;
    // The filename fingerprints plaintext content; the file itself protects secrets.
    let mut config: Value = serde_json::from_slice(&body).map_err(|_| "SkyWalking 配置无效")?;
    config["header"] = json!(crate::secret_protect::protect_secret(header.trim())?);
    if !config_path.exists() {
        std::fs::write(&config_path, config.to_string())
            .map_err(|e| format!("写入 SkyWalking MCP 配置失败：{e}"))?;
    }
    // Other accounts may still own their config. Never delete another active
    // endpoint's file merely because this account was reconfigured.
    Ok(Some(crate::mcp::McpServerSpec {
        name: "skywalking".into(),
        command: executable.to_string_lossy().to_string(),
        args: format!("--skywalking-mcp \"{}\"", config_path.display()),
    }))
}

fn skywalking_spec_config(spec: &crate::mcp::McpServerSpec) -> Option<std::path::PathBuf> {
    let args = crate::mcp::split_args(&spec.args);
    (spec.name == "skywalking"
        && args.first().is_some_and(|arg| arg == "--skywalking-mcp")
        && args.len() == 2)
        .then(|| std::path::PathBuf::from(&args[1]))
}

fn scoped_skywalking_specs(
    specs: &[crate::mcp::McpServerSpec],
    engine: &str,
    key: &str,
) -> Result<Vec<crate::mcp::McpServerSpec>, String> {
    use sha2::{Digest, Sha256};
    specs
        .iter()
        .map(|spec| {
            let Some(config) = skywalking_spec_config(spec) else {
                return Ok(spec.clone());
            };
            let parent = config.parent().ok_or("SkyWalking 配置路径无效")?;
            let body = std::fs::read(&config).map_err(|_| "SkyWalking 配置读取失败")?;
            let hash = Sha256::digest(
                serde_json::to_vec(&(engine, key, config.file_name()))
                    .map_err(|e| e.to_string())?,
            );
            let path = parent
                .join("sessions")
                .join(format!("skywalking-{:x}.json", hash));
            std::fs::create_dir_all(path.parent().unwrap())
                .map_err(|_| "创建 SkyWalking 会话目录失败")?;
            if !path.exists() {
                std::fs::write(&path, body).map_err(|_| "写入 SkyWalking 会话配置失败")?;
            }
            Ok(crate::mcp::McpServerSpec {
                name: spec.name.clone(),
                command: spec.command.clone(),
                args: format!("--skywalking-mcp \"{}\"", path.display()),
            })
        })
        .collect()
}

/// 每次启动重写：`--patch` 是「追加覆盖」，但单个条目是整体赋值（config 不深合并），
/// 所以这里把该写的 config 写全。`permission` 预设整行关掉：ACP 面没有模式切换，
/// 留着只会让 `settings.permission.defaultPreset` 反过来覆盖我们钉死的档位。
fn write_permission_patch(
    tag: &str,
    tier: Tier,
    workspace: &std::path::Path,
) -> Result<PathBuf, String> {
    let dir = engine_dir().ok_or_else(|| "找不到应用数据目录".to_string())?;
    let path = dir.join(patch_file_name(tag));
    let body = permission_patch_yaml(tier, &workspace.to_string_lossy());
    std::fs::write(&path, body).map_err(|e| format!("写入 DSH 覆盖层失败：{e}"))?;
    Ok(path)
}

/// 覆盖层内容（单独拆出来便于单测）：关掉权限预设整行，钉死沙箱 mode 与审批 policy。
fn permission_patch_yaml(tier: Tier, workspace: &str) -> String {
    let ws = workspace.replace('\\', "\\\\");
    format!(
        "# ai-workbench 生成：企微渠道的 DSH 启动覆盖层，每次启动重写，勿手改。\n\
# 渠道权限 = {tier}\n\
- id: permission\n  disabled: true\n\
- id: sandbox-policy\n  config:\n    mode: {mode}\n    workspaceRoot: \"{ws}\"\n\
- id: approval\n  config:\n    policy: {policy}\n",
        tier = tier.label(),
        mode = tier.sandbox_mode(),
        policy = tier.approval_policy(),
    )
}

fn docgen_ready_file_name(tag: &str) -> String {
    format!("docgen-guard-ready-{tag}.json")
}

fn docgen_patch_yaml(
    guard: &std::path::Path,
    ready: &std::path::Path,
    workspace: &std::path::Path,
    doc_dir: &str,
    readonly: bool,
    evidence: Option<&str>,
    routes: &[String],
) -> Result<String, String> {
    // 取消命令/子代理/工作流等入口；guard 对实际派发再次按白名单拒绝。
    let mut rows: Vec<serde_json::Value> = [
        "tool-bash",
        "tool-pwsh",
        "tool-jobs",
        "tool-subagent",
        "tool-subagent-fork",
        "tool-subagent-control",
        "tool-workflow",
        "tool-skill",
        "tool-web",
        "tool-working-directory",
    ]
    .iter()
    .map(|id| json!({"id": id, "disabled": true}))
    .collect();
    let mut config = json!({"workspace": workspace.to_string_lossy(), "docDir": doc_dir, "readonly": readonly,
        "mcpTools": routes, "readyFile": ready.to_string_lossy()});
    if let Some(evidence) = evidence {
        rows.extend(
            [
                "agent-instructions",
                "skill-filesystem",
                "tool-executor-ptc",
                "mcp-resources",
            ]
            .iter()
            .map(|id| json!({"id": id, "disabled": true})),
        );
        config["evidenceDir"] = json!(evidence);
    }
    rows.push(json!({"insert": [{
        "id": "ai-workbench-docgen-guard",
        "name": guard.to_string_lossy(),
        "config": config
    }]}));
    serde_yaml::to_string(&rows)
        .map(|s| format!("\n{}", s.trim_start_matches("---\n")))
        .map_err(|e| e.to_string())
}

/// 落盘插件并把 insert 行追加进覆盖层。失败由调用方降级成「没有前缀」，不阻断启动。
fn install_channel_title_prefix(
    patch: &std::path::Path,
    tag: &str,
    label: &str,
) -> Result<(), String> {
    let plugin = patch.with_file_name(channel_title_prefix_file_name(tag));
    std::fs::write(&plugin, include_str!("channel_title_prefix.mjs"))
        .map_err(|e| format!("写入会话标题前缀插件失败：{e}"))?;
    append_patch_rows(patch, &channel_title_prefix_patch_yaml(&plugin, label)?)
}

/// 标题前缀插件文件名：`tag` 为空时按通道引擎命名。带 tag 是为了让通道引擎与
/// docgen 引擎各自拉起 DSH 时不会同写一个文件（读到半截内容插件就加载失败）。
fn channel_title_prefix_file_name(tag: &str) -> String {
    if tag.is_empty() {
        "channel-title-prefix.mjs".into()
    } else {
        format!("channel-title-prefix-{tag}.mjs")
    }
}

/// 覆盖层行：把标题前缀插件 insert 进 profile 根。`name` 用绝对路径即可，
/// DSH 的 loader 直接 import（与 docgen guard 同一条路），不需要 `file://`。
/// 走 serde_yaml 而不是手拼字符串：Windows 反斜杠路径不会被写坏。
fn channel_title_prefix_patch_yaml(
    plugin: &std::path::Path,
    label: &str,
) -> Result<String, String> {
    let mut config = json!({ "label": label });
    // Only this known legacy channel mapping is migrated. Other title content
    // and other engines' labels must not be guessed or rewritten.
    if label == WEIXIN_TITLE_LABEL {
        config["legacyLabels"] = json!([CHANNEL_TITLE_LABEL]);
    }
    let rows = vec![json!({"insert": [{
        "id": "ai-workbench-channel-title-prefix",
        "name": plugin.to_string_lossy(),
        "config": config,
    }]})];
    serde_yaml::to_string(&rows)
        .map(|s| format!("\n{}", s.trim_start_matches("---\n")))
        .map_err(|e| e.to_string())
}

/// 往覆盖层尾部追加行：`--patch` 是「追加覆盖」，多次追加按文件顺序生效。
fn append_patch_rows(patch: &std::path::Path, extra: &str) -> Result<(), String> {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(patch)
        .and_then(|mut f| f.write_all(extra.as_bytes()))
        .map_err(|e| format!("追加 DSH 覆盖层失败：{e}"))
}

/// 会话映射与权限覆盖层的落盘文件名：`tag` 为空时保持旧名字（通道引擎）。
fn patch_file_name(tag: &str) -> String {
    if tag.is_empty() {
        "permission.patch.yml".into()
    } else {
        format!("permission-{tag}.patch.yml")
    }
}

fn sessions_file_name(tag: &str) -> String {
    if tag.is_empty() {
        "sessions.json".into()
    } else {
        format!("sessions-{tag}.json")
    }
}

fn sessions_path(tag: &str) -> Option<PathBuf> {
    engine_dir().map(|dir| dir.join(sessions_file_name(tag)))
}

fn load_sessions(tag: &str) -> HashMap<String, String> {
    let Some(path) = sessions_path(tag) else {
        return HashMap::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn write_sessions(tag: &str, map: &HashMap<String, String>) {
    let Some(path) = sessions_path(tag) else {
        return;
    };
    if let Ok(text) = serde_json::to_string_pretty(map) {
        let _ = std::fs::write(path, text);
    }
}

/// 模型目录的磁盘缓存：进程重启后不必再 `session/new` 一条探针。
///
/// DSH 会把每条 ACP 会话持久化并在 Harness 的会话列表里显示；探针会话没有消息、
/// 也没有标题，就是一条「未命名」空壳，`session/close` 只关不删。所以这里把
/// （探针 id + 目录）落盘：`models()` 先吃缓存，需要刷新时先 `session/resume`
/// 上次那条探针，只有 resume 不回来才新建。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogCache {
    /// 探针会话 id（DSH 侧）。
    #[serde(default)]
    session_id: String,
    /// 写缓存时的工作区：cwd 变了的旧探针 resume 会失败，直接新建。
    #[serde(default)]
    workspace: String,
    #[serde(default)]
    saved_at_ms: i64,
    catalog: DshModelCatalog,
}

/// `configure_docgen` 的幂等判断：目标档位 / 工作区 / 文档策略与当前完全一致。
fn docgen_config_unchanged(
    current_tier: Tier,
    current_workspace: &str,
    current_policy: Option<&(String, bool)>,
    tier: Tier,
    workspace: &str,
    doc_dir: &str,
    readonly: bool,
) -> bool {
    current_tier == tier
        && current_workspace == workspace
        && current_policy
            .map(|(dir, ro)| dir == doc_dir && *ro == readonly)
            .unwrap_or(false)
}

fn catalog_file_name(tag: &str) -> String {
    if tag.trim().is_empty() {
        "catalog.json".to_string()
    } else {
        format!("catalog-{tag}.json")
    }
}

fn catalog_cache_path(tag: &str) -> Option<PathBuf> {
    engine_dir().map(|dir| dir.join(catalog_file_name(tag)))
}

fn load_catalog_cache(tag: &str) -> Option<CatalogCache> {
    let path = catalog_cache_path(tag)?;
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_catalog_cache(tag: &str, cache: &CatalogCache) {
    let Some(path) = catalog_cache_path(tag) else {
        return;
    };
    if let Ok(text) = serde_json::to_string_pretty(cache) {
        let _ = std::fs::write(path, text);
    }
}

fn spawn_writer(mut stdin: tokio::process::ChildStdin, mut rx: mpsc::UnboundedReceiver<Value>) {
    tauri::async_runtime::spawn(async move {
        while let Some(frame) = rx.recv().await {
            let mut line = frame.to_string();
            line.push('\n');
            if stdin.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if stdin.flush().await.is_err() {
                break;
            }
        }
    });
}

fn spawn_stdout_reader(
    stdout: tokio::process::ChildStdout,
    shared: Arc<RuntimeShared>,
    writer: mpsc::UnboundedSender<Value>,
) {
    tauri::async_runtime::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        loop {
            match lines.next_line().await {
                Ok(Some(line)) => handle_frame(&line, &shared, &writer),
                Ok(None) => break,
                Err(e) => {
                    shared.push_stderr(&format!("读取 DSH 输出失败：{e}"));
                    break;
                }
            }
        }
        shared.rpc.alive.store(false, Ordering::SeqCst);
        // 进程没了：把在跑的回合立即收束，否则只能等看门狗。
        // 宿主主动回收（切质检 / 任务结束）与崩溃/重启用不同文案，避免 Harness 像「异常中止」。
        let message = if shared.retiring.load(Ordering::SeqCst) {
            "文档任务引擎已由宿主回收，本轮结束"
        } else {
            "DSH 进程已退出（可能被重启），本轮已中断"
        };
        let sessions: Vec<String> = shared
            .rpc
            .turns
            .lock()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default();
        for session in sessions {
            route(
                &shared.rpc.turns,
                &session,
                DshEvent::Done(Err(message.into())),
            );
        }
    });
}

fn spawn_stderr_reader(stderr: tokio::process::ChildStderr, shared: Arc<RuntimeShared>) {
    tauri::async_runtime::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            shared.push_stderr(&line);
        }
    });
}

/// 一帧一行。分四类：请求应答、prompt 应答、会话通知、服务端请求。
fn handle_frame(line: &str, shared: &Arc<RuntimeShared>, writer: &mpsc::UnboundedSender<Value>) {
    let text = line.trim();
    if text.is_empty() {
        return;
    }
    let frame: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            shared.push_stderr(&format!("DSH 输出无法解析：{e}"));
            return;
        }
    };
    let method = frame.get("method").and_then(|v| v.as_str());
    let id = frame.get("id").and_then(|v| v.as_u64());

    // 请求应答（initialize / session new|resume|close …）
    if method.is_none() {
        if let Some(id) = id {
            // 先看是不是某一轮 prompt 的应答
            let prompt_session = shared
                .rpc
                .prompt_ids
                .lock()
                .ok()
                .and_then(|mut ids| ids.remove(&id));
            if let Some(session) = prompt_session {
                let result = match frame.get("error") {
                    Some(err) => Err(rpc_error_text(err)),
                    None => Ok(frame.get("result").cloned().unwrap_or(Value::Null)),
                };
                route(&shared.rpc.turns, &session, DshEvent::Done(result));
                return;
            }
            let waiter = shared
                .rpc
                .pending
                .lock()
                .ok()
                .and_then(|mut map| map.remove(&id));
            if let Some(tx) = waiter {
                let value = match frame.get("error") {
                    Some(err) => Err(RpcFailure::Remote(err.clone())),
                    None => Ok(frame.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = tx.send(value);
            }
        }
        return;
    }

    match method.unwrap_or("") {
        "session/update" => {
            let params = frame.get("params").cloned().unwrap_or(Value::Null);
            let Some(session) = params.get("sessionId").and_then(|v| v.as_str()) else {
                return;
            };
            let update = params.get("update").cloned().unwrap_or(Value::Null);
            route(&shared.rpc.turns, session, DshEvent::Update(update));
        }
        "session/request_permission" => {
            let params = frame.get("params").cloned().unwrap_or(Value::Null);
            let session = params
                .get("sessionId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let routed = id.map(|rpc_id| {
                route(
                    &shared.rpc.turns,
                    &session,
                    DshEvent::Permission { rpc_id, params },
                )
            });
            if routed != Some(true) {
                // 没有回合在等：按 fail-closed 回 cancelled，别让 DSH 挂住。
                if let Some(id) = id {
                    let _ = writer.send(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "outcome": { "outcome": "cancelled" } },
                    }));
                }
            }
        }
        _ => {}
    }
}

fn route(turns: &StdMutex<HashMap<String, TurnSink>>, session: &str, event: DshEvent) -> bool {
    if let Ok(map) = turns.lock() {
        if let Some(sink) = map.get(session) {
            return sink.tx.send(event).is_ok();
        }
    }
    false
}

fn rpc_error_text(err: &Value) -> String {
    let message = err
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("未知错误");
    match err.get("code").and_then(|v| v.as_i64()) {
        Some(code) => format!("{message}（code {code}）"),
        None => message.to_string(),
    }
}

/// ACP validates `reasoning_effort` per model: `Invalid params: unknown reasoning effort
/// for <model>: <value>` (-32602). Only the effort-RPC failure carrying that shape means
/// "this model does not take this level"; the model-RPC failure with the same provider
/// text is a routing error and stays fail-closed (distinguished by the host prefix).
fn effort_rejected_by_model(error: &str) -> bool {
    if !error.contains("应用思考强度失败") {
        return false;
    }
    let lower = error.to_lowercase();
    lower.contains("reasoning effort") && (lower.contains("unknown") || lower.contains("-32602"))
}

/// Public turn entry awaits these acknowledgements before submitting any prompt.
async fn apply_selection_rpc(
    shared: &Arc<RuntimeShared>,
    writer: &mpsc::UnboundedSender<Value>,
    session_id: &str,
    model: &str,
    effort: &str,
) -> Result<(), String> {
    if !model.trim().is_empty() {
        rpc_call(
            shared,
            writer,
            "session/set_config_option",
            json!({"sessionId":session_id,"configId":"model","value":model}),
            SESSION_TIMEOUT,
        )
        .await
        .map_err(|e| format!("应用模型失败，本轮未提交模型任务：{e}"))?;
    }
    if !effort.trim().is_empty() {
        rpc_call(
            shared,
            writer,
            "session/set_config_option",
            json!({"sessionId":session_id,"configId":"reasoning_effort","value":effort}),
            SESSION_TIMEOUT,
        )
        .await
        .map_err(|e| format!("应用思考强度失败，本轮未提交模型任务：{e}"))?;
    }
    Ok(())
}

async fn model_capabilities_rpc(
    shared: &Arc<RuntimeShared>,
    writer: &mpsc::UnboundedSender<Value>,
    session_id: &str,
    model: &str,
    name: &str,
) -> Result<DshModelCapabilities, String> {
    let response = rpc_call(
        shared,
        writer,
        "session/set_config_option",
        json!({"sessionId":session_id,"configId":"model","value":model}),
        SESSION_TIMEOUT,
    )
    .await
    .map_err(|error| format!("读取所选模型能力失败：{error}"))?;
    let config = response
        .get("configOptions")
        .filter(|options| options.is_array());
    let parsed = parse_config_options(config.unwrap_or(&Value::Null));
    if !parsed.current.is_empty() && parsed.current != model {
        return Err("DSH 返回的模型与请求不一致，未采用思考档位".into());
    }
    let status = match config {
        None => "unknown",
        Some(_)
            if parsed
                .effort
                .as_ref()
                .is_some_and(|effort| !effort.options.is_empty()) =>
        {
            "supported"
        }
        Some(_) => "unsupported",
    };
    Ok(DshModelCapabilities {
        model: model.into(),
        name: name.into(),
        status: status.into(),
        effort: parsed.effort,
        checked_at: chrono::Utc::now().to_rfc3339(),
    })
}

async fn rpc_call(
    shared: &Arc<RuntimeShared>,
    writer: &mpsc::UnboundedSender<Value>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    rpc_call_typed(shared, writer, method, params, timeout)
        .await
        .map_err(|error| format!("{method} 失败：{}", error.text()))
}

async fn rpc_call_typed(
    shared: &Arc<RuntimeShared>,
    writer: &mpsc::UnboundedSender<Value>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, RpcFailure> {
    let id = shared.rpc.next_id();
    let (tx, rx) = oneshot::channel();
    {
        let mut map = shared
            .rpc
            .pending
            .lock()
            .map_err(|e| RpcFailure::Transport(format!("锁失败：{e}")))?;
        map.insert(id, tx);
    }
    // Outer turn/configuration deadlines can drop this future before its own timeout.
    // Always remove the pending sender; a late ACP reply then has no waiter to revive.
    struct PendingGuard<'a> {
        shared: &'a RuntimeShared,
        id: u64,
    }
    impl Drop for PendingGuard<'_> {
        fn drop(&mut self) {
            if let Ok(mut pending) = self.shared.rpc.pending.lock() {
                pending.remove(&self.id);
            }
        }
    }
    let _pending_guard = PendingGuard { shared, id };
    let frame = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    if writer.send(frame).is_err() {
        if let Ok(mut map) = shared.rpc.pending.lock() {
            map.remove(&id);
        }
        return Err(RpcFailure::Transport("DSH 发送通道已关闭".into()));
    }
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(RpcFailure::Transport(format!("{method} 响应通道已关闭"))),
        Err(_) => {
            if let Ok(mut map) = shared.rpc.pending.lock() {
                map.remove(&id);
            }
            Err(RpcFailure::Transport(format!(
                "{method} 超时（{timeout:?}）"
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weixin_session_title_uses_its_channel_without_changing_namespace() {
        assert_eq!(title_label_for_tag("bot-im-weixin-abc123"), "微信");
        assert_eq!(title_label_for_tag("docgen-im-weixin-abc123"), "微信");
        assert_eq!(title_label_for_tag("bot-weixin-example"), "企业微信");
        assert_eq!(title_label_for_tag("bot-real-wecom"), "企业微信");
        assert_eq!(title_label_for_tag("reverse-doc-workspace"), "逆向工程");
        assert_eq!(
            sessions_file_name("bot-im-weixin-abc123"),
            "sessions-bot-im-weixin-abc123.json"
        );
        let patch = channel_title_prefix_patch_yaml(
            std::path::Path::new(r"D:\data\prefix.mjs"),
            WEIXIN_TITLE_LABEL,
        )
        .unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&patch).unwrap();
        assert_eq!(
            parsed[0]["insert"][0]["config"]["label"].as_str(),
            Some("微信")
        );
        assert_eq!(
            parsed[0]["insert"][0]["config"]["legacyLabels"][0].as_str(),
            Some("企业微信")
        );
    }

    #[test]
    fn catalog_labels_recover_reversible_gbk_mojibake_without_changing_ids() {
        let catalog = parse_config_options(
            &json!([{"id":"model","currentValue":"opaque-id","options":[{"group":"sub2","name":"sub2api-涓婃捣","options":[{"value":"opaque-id","name":"模型 · 上海"}]},{"group":"sub2api","name":"sub2api-姝︽眽","options":[]}]}]),
        );
        assert_eq!(catalog.groups[0].name, "sub2api-上海");
        assert_eq!(catalog.groups[1].name, "sub2api-武汉");
        assert_eq!(catalog.groups[0].group, "sub2");
        assert_eq!(catalog.groups[0].options[0].value, "opaque-id");
        assert_eq!(catalog.groups[0].options[0].name, "模型 · 上海");
        let mut cached = serde_json::to_value(&catalog).unwrap();
        cached["groups"][0]["name"] = json!("sub2api-涓婃捣");
        let restored: DshModelCatalog = serde_json::from_value(cached).unwrap();
        assert_eq!(restored.groups[0].name, "sub2api-上海");
        for name in [
            "上海",
            "武汉",
            "道路",
            "OR 路 openrouter/free",
            "正常中文名称",
            "Trae Global",
            "GLM · WorkBuddy",
            "🧪 测试",
        ] {
            assert_eq!(repair_catalog_label(name), name);
        }
    }

    #[test]
    fn catalog_cache_roundtrips_and_uses_per_tag_files() {
        let cache = CatalogCache {
            session_id: "s-1".into(),
            workspace: "D:/repo".into(),
            saved_at_ms: 42,
            catalog: DshModelCatalog {
                current: "deepseek-v3".into(),
                groups: vec![DshModelGroup {
                    group: "deepseek".into(),
                    name: "DeepSeek".into(),
                    options: vec![DshModelOption {
                        value: "[\"deepseek\",\"v3\"]".into(),
                        name: "v3".into(),
                        description: None,
                    }],
                }],
                effort: Some(DshEffort {
                    current: "high".into(),
                    options: vec![DshModelOption {
                        value: "high".into(),
                        name: "High".into(),
                        description: Some("更深思考".into()),
                    }],
                }),
            },
        };
        let text = serde_json::to_string(&cache).unwrap();
        let back: CatalogCache = serde_json::from_str(&text).unwrap();
        assert_eq!(back.session_id, "s-1");
        assert_eq!(back.workspace, "D:/repo");
        assert_eq!(back.catalog.current, "deepseek-v3");
        assert_eq!(back.catalog.groups[0].options[0].name, "v3");
        assert_eq!(
            back.catalog.effort.and_then(|e| Some(e.current)),
            Some("high".into())
        );
        // 每个引擎（tag）一条缓存：通道空 tag、文档 bot-*/docgen-* 各自独立。
        assert_eq!(catalog_file_name(""), "catalog.json");
        assert_eq!(catalog_file_name("docgen-abc"), "catalog-docgen-abc.json");
    }

    #[test]
    fn docgen_configure_is_idempotent_only_when_nothing_changed() {
        let policy = ("doc".to_string(), false);
        assert!(docgen_config_unchanged(
            Tier::Workspace,
            "D:/repo",
            Some(&policy),
            Tier::Workspace,
            "D:/repo",
            "doc",
            false
        ));
        // 只读档（质检）与编辑档（更新）是不同的进程配置，必须重启。
        assert!(!docgen_config_unchanged(
            Tier::Workspace,
            "D:/repo",
            Some(&policy),
            Tier::Read,
            "D:/repo",
            "doc",
            true
        ));
        // 工作区变了、文档目录变了、策略还没设过：都要重启。
        assert!(!docgen_config_unchanged(
            Tier::Workspace,
            "D:/repo",
            Some(&policy),
            Tier::Workspace,
            "D:/other",
            "doc",
            false
        ));
        assert!(!docgen_config_unchanged(
            Tier::Workspace,
            "D:/repo",
            Some(&policy),
            Tier::Workspace,
            "D:/repo",
            "docs",
            false
        ));
        assert!(!docgen_config_unchanged(
            Tier::Workspace,
            "D:/repo",
            None,
            Tier::Workspace,
            "D:/repo",
            "doc",
            false
        ));
    }

    fn mock_rpc(
        replies: Vec<Value>,
    ) -> (
        Arc<RuntimeShared>,
        mpsc::UnboundedSender<Value>,
        Arc<StdMutex<Vec<Value>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let shared = Arc::new(RuntimeShared {
            rpc: Arc::new(RpcShared::new()),
            stderr: StdMutex::new(Vec::new()),
            retiring: AtomicBool::new(false),
        });
        let (writer, mut rx) = mpsc::unbounded_channel::<Value>();
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let captured = Arc::clone(&calls);
        let peer = Arc::clone(&shared);
        let response_writer = writer.clone();
        let task = tokio::spawn(async move {
            for reply in replies {
                let frame = rx.recv().await.expect("expected request");
                captured.lock().unwrap().push(frame.clone());
                let mut response = reply;
                response["jsonrpc"] = json!("2.0");
                response["id"] = frame["id"].clone();
                handle_frame(&response.to_string(), &peer, &response_writer);
            }
            // Drain extra calls and make them fail promptly instead of hanging a test.
            while let Some(frame) = rx.recv().await {
                captured.lock().unwrap().push(frame.clone());
                handle_frame(&json!({"id": frame["id"], "error": {"code": -32603, "message": "unexpected request"}}).to_string(), &peer, &response_writer);
            }
        });
        (shared, writer, calls, task)
    }

    async fn acquire_fixture(
        active: &mut ActiveSessions,
        sessions: &mut HashMap<String, String>,
        key: &str,
        shared: &Arc<RuntimeShared>,
        writer: &mpsc::UnboundedSender<Value>,
        mcp: Value,
    ) -> Result<(String, &'static str), String> {
        let existing = sessions.get(key).cloned();
        let validated = existing
            .as_ref()
            .map(|id| active.matches(key, id))
            .unwrap_or(false);
        let (id, action) = acquire_rpc_session(
            shared,
            writer,
            "D:/fixture",
            mcp,
            existing.as_deref(),
            validated,
        )
        .await?;
        sessions.insert(key.into(), id.clone());
        active.record(key, &id, action);
        Ok((id, action))
    }

    #[tokio::test]
    async fn reverse_doc_two_repairs_share_one_writer_and_only_send_feedback() {
        use crate::reverse_doc_model::{SceneBrief, Writer, WriterCheckpoint};
        let engine = DshEngine::with_tag("reverse-doc-test");
        engine
            .configure_docgen_scope("D:/fixture".into(), "doc".into(), false, None)
            .await;
        let mut job = Writer::new("run-a", &SceneBrief::default(), None, false);
        let scope = engine.writer_scope(&job, "system").await.unwrap();
        let (shared, writer, calls, task) = mock_rpc(vec![
            json!({"result":{"sessionId":"main"}}),
            json!({"result":{}}),
            json!({"result":{}}),
            json!({"result":{}}),
        ]);
        let mut active = ActiveSessions::default();
        active.started();
        let mut sessions = HashMap::new();
        for round in 0..3 {
            *job.feedback.lock().unwrap() = format!("repair {round}");
            let key = engine.writer_scope(&job, "system").await.unwrap();
            let (id, action) = acquire_fixture(
                &mut active,
                &mut sessions,
                &key,
                &shared,
                &writer,
                json!([]),
            )
            .await
            .unwrap();
            let text = crate::wecom_docgen::docgen_prompt(Some(&job), action, "system", "initial");
            let mut turn =
                DshEngine::send_prompt(&shared, writer.clone(), &id, vec![acp_text_block(&text)])
                    .unwrap();
            assert!(matches!(turn.next().await, Some(DshEvent::Done(Ok(_)))));
        }
        task.abort();
        let frames = calls.lock().unwrap().clone();
        assert_eq!(frames.len(), 4);
        assert_eq!(frames[0]["method"], "session/new");
        for (i, frame) in frames[1..].iter().enumerate() {
            assert_eq!(frame["method"], "session/prompt");
            assert_eq!(frame["params"]["sessionId"], "main");
            let prompt = frame["params"]["prompt"][0]["text"].as_str().unwrap();
            if i == 0 {
                assert!(prompt.contains("initial"));
            } else {
                assert_eq!(prompt, format!("repair {i}"));
            }
        }
        job.checkpoint = Some(WriterCheckpoint {
            scope: scope.clone(),
            id: "main".into(),
        });
        engine.writer_scope(&job, "system").await.unwrap();
        assert_eq!(engine.inner.lock().await.sessions[&scope], "main");
        assert_ne!(engine.writer_scope(&job, "changed").await.unwrap(), scope);
        job.run = "run-b".into();
        assert_ne!(engine.writer_scope(&job, "system").await.unwrap(), scope);
        engine
            .configure_docgen_scope("D:/fixture".into(), "doc".into(), true, None)
            .await;
        assert!(engine.writer_scope(&job, "system").await.is_err());
    }

    #[tokio::test]
    async fn multi_turn_reuses_without_resume_and_restart_resumes_once() {
        let (shared, writer, calls, task) = mock_rpc(vec![
            json!({"result":{"sessionId":"s1"}}),
            json!({"result":{}}),
        ]);
        let mut active = ActiveSessions::default();
        let mut sessions = HashMap::new();
        active.started();
        for expected in ["new", "reuse", "reuse"] {
            assert_eq!(
                acquire_fixture(
                    &mut active,
                    &mut sessions,
                    "dm",
                    &shared,
                    &writer,
                    json!([])
                )
                .await
                .unwrap()
                .1,
                expected
            );
        }
        active.clear(); // teardown preserves persisted mapping
        active.started();
        for expected in ["resume", "reuse", "reuse"] {
            assert_eq!(
                acquire_fixture(
                    &mut active,
                    &mut sessions,
                    "dm",
                    &shared,
                    &writer,
                    json!([])
                )
                .await
                .unwrap()
                .1,
                expected
            );
        }
        assert_eq!(
            calls
                .lock()
                .unwrap()
                .iter()
                .map(|v| v["method"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["session/new", "session/resume"]
        );
        assert_eq!(active.actions["dm"].generation, 2);
        task.abort();
    }

    #[tokio::test]
    async fn unknown_auth_and_already_active_errors_preserve_history_without_new() {
        for error in [
            json!({"code":-32603,"message":"Session not found, expired or already_active"}),
            json!({"code":-32000,"message":"auth failed","data":{"code":"unauthenticated"}}),
            json!({"code":-32000,"data":{"code":"expired","resource":"token"}}),
            json!({"code":-32603,"data":{"code":"not_found"}}),
            json!({"code":-32603,"message":"already active","data":{"code":"already_active"}}),
        ] {
            let (shared, writer, calls, task) = mock_rpc(vec![json!({"error":error})]);
            let mut active = ActiveSessions::default();
            active.started();
            let mut sessions = HashMap::from([("dm".into(), "history".into())]);
            assert!(acquire_fixture(
                &mut active,
                &mut sessions,
                "dm",
                &shared,
                &writer,
                json!([])
            )
            .await
            .is_err());
            assert_eq!(sessions["dm"], "history");
            assert!(active.validated.is_empty());
            assert_eq!(calls.lock().unwrap().len(), 1);
            task.abort();
        }
    }

    #[tokio::test]
    async fn missing_expired_or_opaque_internal_resume_falls_back_to_new() {
        for code in [
            "session_not_found",
            "session_expired",
            "not_found",
            "expired",
        ] {
            let (shared, writer, calls, task) = mock_rpc(vec![
                json!({"error":{"code":-32603,"data":{"code":code,"resource":"session"}}}),
                json!({"result":{"sessionId":"replacement"}}),
            ]);
            assert_eq!(
                acquire_rpc_session(
                    &shared,
                    &writer,
                    "D:/fixture",
                    json!([]),
                    Some("old"),
                    false
                )
                .await
                .unwrap(),
                ("replacement".into(), "new")
            );
            assert_eq!(calls.lock().unwrap().len(), 2);
            task.abort();
        }
        // Real WeCom regression: ACP returns bare Internal error after process restart.
        let (shared, writer, calls, task) = mock_rpc(vec![
            json!({"error":{"code":-32603,"message":"Internal error"}}),
            json!({"result":{"sessionId":"fresh-after-internal"}}),
        ]);
        assert_eq!(
            acquire_rpc_session(
                &shared,
                &writer,
                "D:/fixture",
                json!([]),
                Some("stale"),
                false
            )
            .await
            .unwrap(),
            ("fresh-after-internal".into(), "new")
        );
        assert_eq!(
            calls
                .lock()
                .unwrap()
                .iter()
                .map(|v| v["method"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["session/resume", "session/new"]
        );
        task.abort();
        assert!(!RpcFailure::Transport("not_found".into()).session_unavailable());
        assert!(!RpcFailure::Remote(
            json!({"code":-32603,"message":"Internal error: turn failed: x"})
        )
        .resume_can_recreate());
    }

    #[tokio::test]
    async fn cwd_mismatch_resume_falls_back_to_new() {
        let (shared, writer, calls, task) = mock_rpc(vec![
            json!({"error":{"code":-32602,"message":"Invalid params: session cwd does not match: D:\\code"}}),
            json!({"result":{"sessionId":"fresh-after-cwd"}}),
        ]);
        assert_eq!(
            acquire_rpc_session(
                &shared,
                &writer,
                "D:/other",
                json!([]),
                Some("stale-cwd"),
                false
            )
            .await
            .unwrap(),
            ("fresh-after-cwd".into(), "new")
        );
        assert_eq!(
            calls
                .lock()
                .unwrap()
                .iter()
                .map(|v| v["method"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["session/resume", "session/new"]
        );
        assert!(RpcFailure::Remote(json!({
            "code": -32602,
            "message": "Invalid params: session cwd does not match: D:\\code"
        }))
        .resume_can_recreate());
        task.abort();
    }

    #[test]
    fn new_session_failure_classification() {
        let remote = |value: Value| RpcFailure::Remote(value);
        assert_eq!(
            classify_new_session_failure(&remote(json!({
                "code": -32602,
                "message": "Invalid params: mcpServers[0].command must be an absolute path"
            }))),
            NewSessionFailure::DeterministicConfig
        );
        // 旧映射指向别的工作区：重建会话是正确后续，不能熔断。
        assert_eq!(
            classify_new_session_failure(&remote(json!({
                "code": -32602,
                "message": "Invalid params: session cwd does not match: D:\\code"
            }))),
            NewSessionFailure::Other
        );
        assert_eq!(
            classify_new_session_failure(&remote(json!({
                "code": -32603,
                "message": "Internal error"
            }))),
            NewSessionFailure::TransientInternal
        );
        assert_eq!(
            classify_new_session_failure(&RpcFailure::Transport("channel closed".into())),
            NewSessionFailure::TransientInternal
        );
        // session/new 的参数级错误都是确定性的：同一配置重试必然再失败。
        assert_eq!(
            classify_new_session_failure(&remote(json!({
                "code": -32602,
                "message": "Invalid params: unknown config option"
            }))),
            NewSessionFailure::DeterministicConfig
        );
        // 与参数/MCP 无关的 -32602 不熔断。
        assert_eq!(
            classify_new_session_failure(&remote(json!({
                "code": -32602,
                "message": "Bad request"
            }))),
            NewSessionFailure::Other
        );
    }

    #[tokio::test]
    async fn deterministic_new_failure_is_cooled_down_for_the_same_config() {
        let (shared, writer, calls, task) = mock_rpc(vec![
            json!({"error":{"code":-32602,"message":"Invalid params: mcpServers[0].command must be an absolute path"}}),
            json!({"result":{"sessionId":"fresh"}}),
        ]);
        let gate = SessionNewGate::default();
        let fingerprint = session_config_fingerprint("D:/fixture", &json!([]));
        let first = acquire_rpc_session_gated(
            &shared,
            &writer,
            "D:/fixture",
            json!([]),
            None,
            false,
            Some((&gate, fingerprint.as_str())),
        )
        .await;
        let error = first.unwrap_err();
        assert!(error.contains("mcpServers[0]"), "{error}");
        // 同一配置 30 秒内不再发 session/new：每次失败都会在 DSH 侧留一个空壳。
        let second = acquire_rpc_session_gated(
            &shared,
            &writer,
            "D:/fixture",
            json!([]),
            None,
            false,
            Some((&gate, fingerprint.as_str())),
        )
        .await;
        assert!(second.unwrap_err().contains("熔断"));
        assert_eq!(calls.lock().unwrap().len(), 1);
        // 配置指纹一变（例如修好 MCP 参数）立即放行。
        let changed = session_config_fingerprint(
            "D:/fixture",
            &json!([{"name":"skywalking","command":"C:\\node.exe","args":"a b"}]),
        );
        assert_ne!(changed, fingerprint);
        let third = acquire_rpc_session_gated(
            &shared,
            &writer,
            "D:/fixture",
            json!([]),
            None,
            false,
            Some((&gate, changed.as_str())),
        )
        .await
        .unwrap();
        assert_eq!(third, ("fresh".into(), "new"));
        assert_eq!(calls.lock().unwrap().len(), 2);
        task.abort();
    }

    #[tokio::test]
    async fn reset_is_key_local_and_next_acquisition_is_new() {
        let (shared, writer, calls, task) = mock_rpc(vec![json!({"result":{"sessionId":"fresh"}})]);
        let mut active = ActiveSessions::default();
        active.started();
        let mut sessions = HashMap::from([
            ("dm".into(), "old".into()),
            ("group".into(), "other".into()),
        ]);
        active.record("dm", "old", "new");
        active.record("group", "other", "resume");
        sessions.remove("dm");
        active.forget("dm");
        assert_eq!(
            acquire_fixture(
                &mut active,
                &mut sessions,
                "dm",
                &shared,
                &writer,
                json!([])
            )
            .await
            .unwrap()
            .1,
            "new"
        );
        assert_eq!(
            acquire_fixture(
                &mut active,
                &mut sessions,
                "group",
                &shared,
                &writer,
                json!([])
            )
            .await
            .unwrap()
            .1,
            "reuse"
        );
        assert_eq!(sessions["group"], "other");
        assert_eq!(calls.lock().unwrap().len(), 1);
        task.abort();
    }

    #[tokio::test]
    async fn mcp_config_change_invalidates_active_and_resume_sends_new_config() {
        let (shared, writer, calls, task) = mock_rpc(vec![json!({"result":{}})]);
        let mut active = ActiveSessions::default();
        active.started();
        active.record("dm", "history", "new");
        let mut sessions = HashMap::from([("dm".into(), "history".into())]);
        active.config_changed();
        assert!(!active.matches("dm", "history"));
        active.started();
        let mcp = json!([{"name":"fixture","command":"node","args":["new.js"],"env":[]}]);
        assert_eq!(
            acquire_fixture(
                &mut active,
                &mut sessions,
                "dm",
                &shared,
                &writer,
                mcp.clone()
            )
            .await
            .unwrap()
            .1,
            "resume"
        );
        assert_eq!(calls.lock().unwrap()[0]["params"]["mcpServers"], mcp);
        assert_eq!(sessions["dm"], "history");
        assert!(!active.matches("dm", "different-id"));
        task.abort();
    }

    #[tokio::test]
    async fn transport_failure_and_resume_identity_mismatch_do_not_create_session() {
        let (shared, writer, calls, task) =
            mock_rpc(vec![json!({"result":{"sessionId":"someone-else"}})]);
        assert!(acquire_rpc_session(
            &shared,
            &writer,
            "D:/fixture",
            json!([]),
            Some("history"),
            false
        )
        .await
        .is_err());
        assert_eq!(calls.lock().unwrap().len(), 1);
        task.abort();
        let (closed_writer, receiver) = mpsc::unbounded_channel();
        drop(receiver);
        assert!(acquire_rpc_session(
            &shared,
            &closed_writer,
            "D:/fixture",
            json!([]),
            Some("history"),
            false
        )
        .await
        .is_err());
        assert!(shared.rpc.pending.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn outer_selection_timeout_clears_pending_rpc() {
        let shared = Arc::new(RuntimeShared {
            rpc: Arc::new(RpcShared::new()),
            stderr: StdMutex::new(Vec::new()),
            retiring: AtomicBool::new(false),
        });
        let (writer, mut receiver) = mpsc::unbounded_channel();
        let mut call = Box::pin(apply_selection_rpc(
            &shared, &writer, "history", "model", "high",
        ));
        tokio::select! {
            _ = &mut call => panic!("fixture has no response"),
            frame = receiver.recv() => assert!(frame.is_some()),
        }
        assert_eq!(shared.rpc.pending.lock().unwrap().len(), 1);
        drop(call);
        assert!(shared.rpc.pending.lock().unwrap().is_empty());
        let result = tokio::time::timeout(
            Duration::from_millis(5),
            apply_selection_rpc(&shared, &writer, "other", "model", ""),
        )
        .await;
        assert!(result.is_err());
        assert!(shared.rpc.pending.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn selection_error_stops_before_effort_and_success_preserves_requested_values() {
        let (shared, writer, calls, task) = mock_rpc(vec![
            json!({"error":{"code":-32602,"message":"model unavailable"}}),
        ]);
        let error = apply_selection_rpc(&shared, &writer, "history", "selected-model", "high")
            .await
            .unwrap_err();
        assert!(error.contains("本轮未提交模型任务"));
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(calls.lock().unwrap()[0]["params"]["configId"], "model");
        task.abort();
        let (shared, writer, calls, task) =
            mock_rpc(vec![json!({"result":{}}), json!({"result":{}})]);
        apply_selection_rpc(&shared, &writer, "history", "selected-model", "high")
            .await
            .unwrap();
        let observed = calls.lock().unwrap();
        assert_eq!(observed.len(), 2);
        assert_eq!(observed[0]["params"]["value"], "selected-model");
        assert_eq!(observed[1]["params"]["value"], "high");
        assert!(observed
            .iter()
            .all(|c| c["method"] == "session/set_config_option"));
        drop(observed);
        task.abort();
    }

    #[tokio::test]
    async fn capability_probe_selects_only_the_requested_model_and_reads_its_options() {
        let response = json!({"result":{"configOptions":[{"id":"model","currentValue":"chosen","options":[]},{"id":"reasoning_effort","currentValue":"medium","options":[{"value":"medium","name":"Medium"},{"value":"high","name":"High"}]}]}});
        let (shared, writer, calls, task) = mock_rpc(vec![response]);
        let capability =
            model_capabilities_rpc(&shared, &writer, "probe", "chosen", "Chosen model")
                .await
                .unwrap();
        assert_eq!(capability.model, "chosen");
        assert_eq!(capability.status, "supported");
        assert_eq!(capability.effort.unwrap().options.len(), 2);
        let frames = calls.lock().unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["method"], "session/set_config_option");
        assert_eq!(frames[0]["params"]["configId"], "model");
        assert_eq!(frames[0]["params"]["value"], "chosen");
        drop(frames);
        task.abort();
    }
    #[tokio::test]
    async fn capability_probe_does_not_guess_when_provider_omits_configuration() {
        let (shared, writer, _, task) = mock_rpc(vec![json!({"result":{}})]);
        let capability = model_capabilities_rpc(&shared, &writer, "probe", "chosen", "Chosen")
            .await
            .unwrap();
        assert_eq!(capability.status, "unknown");
        assert!(capability.effort.is_none());
        task.abort();
        let (shared, writer, _, task) = mock_rpc(vec![
            json!({"result":{"configOptions":[{"id":"model","currentValue":"chosen","options":[]}]}}),
        ]);
        assert_eq!(
            model_capabilities_rpc(&shared, &writer, "probe", "chosen", "Chosen")
                .await
                .unwrap()
                .status,
            "unsupported"
        );
        task.abort();
    }
    #[tokio::test]
    async fn capability_probe_model_rejection_does_not_fall_back_or_prompt() {
        let (shared, writer, calls, task) = mock_rpc(vec![
            json!({"error":{"code":-32602,"message":"model unavailable"}}),
        ]);
        assert!(
            model_capabilities_rpc(&shared, &writer, "probe", "missing", "Missing")
                .await
                .is_err()
        );
        assert_eq!(calls.lock().unwrap().len(), 1);
        task.abort();
    }
    #[tokio::test]
    async fn capability_probe_rejects_an_acknowledged_different_model() {
        let (shared, writer, _, task) = mock_rpc(vec![
            json!({"result":{"configOptions":[{"id":"model","currentValue":"different","options":[]}]}}),
        ]);
        assert!(
            model_capabilities_rpc(&shared, &writer, "probe", "chosen", "Chosen")
                .await
                .unwrap_err()
                .contains("模型与请求不一致")
        );
        task.abort();
    }

    /// Give the fixture engine a live-enough runtime whose shared/writer are the mock's,
    /// so `parts()` succeeds and `apply_selection` talks to `mock_rpc`. The child is a
    /// sleeping cmd; teardown kills it at test end.
    async fn attach_mock_runtime(
        engine: &DshEngine,
        shared: &Arc<RuntimeShared>,
        writer: &mpsc::UnboundedSender<Value>,
    ) {
        let child = tokio::process::Command::new("cmd")
            .args(["/c", "ping", "-n", "30", "127.0.0.1", ">nul"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn fixture child");
        let mut g = engine.inner.lock().await;
        // apply_selection validates the requested route before applying effort.
        // Each fixture reconnect needs its own catalog since teardown clears it.
        let mut catalog = sample_catalog();
        catalog.groups[0].options[0].value = g.model.clone();
        catalog.current = g.model.clone();
        g.catalog = Some(catalog);
        g.runtime = Some(Runtime {
            child,
            writer: writer.clone(),
            shared: Arc::new(RuntimeShared {
                rpc: shared.rpc.clone(),
                stderr: StdMutex::new(Vec::new()),
                retiring: AtomicBool::new(false),
            }),
            version: "test".into(),
            cli_version: "test".into(),
        });
        g.state = EngineState::Ready;
    }

    #[test]
    fn effort_rejection_is_recognised_only_for_the_unknown_level_shape() {
        assert!(effort_rejected_by_model(
            "应用思考强度失败，本轮未提交模型任务：session/set_config_option 失败：Invalid params: unknown reasoning effort for mimo_mimo_v2_6_flash/mimo-v2.6-flash: high（code -32602）"
        ));
        assert!(effort_rejected_by_model(
            "应用思考强度失败，本轮未提交模型任务：unknown reasoning effort for m: max"
        ));
        // 超时 / 传输失败 / 模型路由错误都不能被当成档位不支持。
        assert!(!effort_rejected_by_model(
            "应用思考强度失败，本轮未提交模型任务：session/set_config_option 失败：等待应答超时"
        ));
        assert!(!effort_rejected_by_model(
            "应用模型失败，本轮未提交模型任务：unknown reasoning effort"
        ));
        assert!(!effort_rejected_by_model(
            "应用思考强度失败，本轮未提交模型任务：reasoning effort timeout"
        ));
    }

    fn sample_catalog() -> DshModelCatalog {
        DshModelCatalog {
            current: r#"["sub2","gpt-6.1-sol"]"#.into(),
            groups: vec![
                DshModelGroup {
                    group: "sub2".into(),
                    name: "sub2api-上海".into(),
                    options: vec![DshModelOption {
                        value: r#"["sub2","gpt-6.1-sol"]"#.into(),
                        name: "gpt-6.1-sol".into(),
                        description: None,
                    }],
                },
                DshModelGroup {
                    group: "openrouter".into(),
                    name: "OpenRouter".into(),
                    options: vec![DshModelOption {
                        value: r#"["openrouter","gpt-6.1-sol"]"#.into(),
                        name: "gpt-6.1-sol · openrouter".into(),
                        description: None,
                    }],
                },
            ],
            effort: None,
        }
    }

    #[test]
    fn resolve_catalog_model_prefers_exact_value() {
        let catalog = sample_catalog();
        assert_eq!(
            resolve_catalog_model(&catalog, r#"["sub2","gpt-6.1-sol"]"#).unwrap(),
            r#"["sub2","gpt-6.1-sol"]"#
        );
    }

    #[test]
    fn resolve_catalog_model_remaps_unique_provider_alias() {
        let catalog = sample_catalog();
        // Provider key drifted (`sub2api` vs group `sub2`); openrouter twin has no affinity.
        assert_eq!(
            resolve_catalog_model(&catalog, r#"["sub2api","gpt-6.1-sol"]"#).unwrap(),
            r#"["sub2","gpt-6.1-sol"]"#
        );
    }

    #[test]
    fn resolve_catalog_model_fails_closed_when_model_id_is_ambiguous() {
        let catalog = sample_catalog();
        // No provider affinity → same model id on two routes stays fail-closed.
        let error =
            resolve_catalog_model(&catalog, r#"["unknown-route","gpt-6.1-sol"]"#).unwrap_err();
        assert!(error.contains("多条匹配"), "{error}");
        assert!(
            error.contains("openrouter") || error.contains("sub2"),
            "{error}"
        );
    }

    #[test]
    fn resolve_catalog_model_reports_missing_routes() {
        let catalog = sample_catalog();
        let error = resolve_catalog_model(&catalog, r#"["sub2","missing-model"]"#).unwrap_err();
        assert!(error.contains("不在 DSH 可用目录中"), "{error}");
    }

    #[test]
    fn model_rejection_is_recognised_for_unknown_option() {
        assert!(model_rejected_by_catalog(
            r#"应用模型失败，本轮未提交模型任务：session/set_config_option 失败：Invalid params: unknown model option: ["sub2api","gpt-6.1-sol"] (code -32602)"#
        ));
        assert!(!model_rejected_by_catalog(
            "应用思考强度失败，本轮未提交模型任务：unknown model option"
        ));
    }

    #[tokio::test]
    async fn rejected_effort_falls_back_to_provider_default_and_is_remembered() {
        let engine = engine_fixture();
        {
            let mut g = engine.inner.lock().await;
            g.model = "mimo".into();
            g.effort = "high".into();
        }
        // 1) model set succeeds; effort set is rejected with the ACP unknown-level error.
        let (shared, writer, calls, task) = mock_rpc(vec![
            json!({"result":{}}),
            json!({"error":{"code":-32602,"message":"Invalid params: unknown reasoning effort for mimo/mimo-v2.6-flash: high"}}),
        ]);
        attach_mock_runtime(&engine, &shared, &writer).await;
        let (model, effort) = engine
            .apply_selection("dm")
            .await
            .expect("应回落默认而不是整轮失败");
        assert_eq!(model, "mimo");
        assert_eq!(effort, "", "被拒档位应回落 provider 默认");
        assert!(engine
            .inner
            .lock()
            .await
            .unsupported_efforts
            .contains(&("mimo".into(), "high".into())));
        assert_eq!(calls.lock().unwrap().len(), 2);
        task.abort();
        engine.teardown().await;

        // 2) Next turn with the same model: the effort RPC is skipped entirely.
        let (shared2, writer2, calls2, task2) = mock_rpc(vec![json!({"result":{}})]);
        attach_mock_runtime(&engine, &shared2, &writer2).await;
        let (_, effort2) = engine.apply_selection("dm").await.unwrap();
        assert_eq!(effort2, "");
        let observed = calls2.lock().unwrap();
        assert_eq!(observed.len(), 1, "记忆命中后不再发注定失败的 effort RPC");
        assert_eq!(observed[0]["params"]["configId"], "model");
        drop(observed);
        task2.abort();
        engine.teardown().await;
    }

    #[tokio::test]
    async fn non_level_effort_failure_still_fails_closed() {
        let engine = engine_fixture();
        {
            let mut g = engine.inner.lock().await;
            g.model = "mimo".into();
            g.effort = "high".into();
        }
        let (shared, writer, _calls, task) = mock_rpc(vec![
            json!({"result":{}}),
            json!({"error":{"code":-32000,"message":"connection lost"}}),
        ]);
        attach_mock_runtime(&engine, &shared, &writer).await;
        let error = engine.apply_selection("dm").await.unwrap_err();
        assert!(error.contains("本轮未提交模型任务"), "{error}");
        assert!(engine.inner.lock().await.unsupported_efforts.is_empty());
        task.abort();
        engine.teardown().await;
    }

    fn engine_fixture() -> DshEngine {
        DshEngine {
            inner: Mutex::new(EngineInner {
                state: EngineState::Ready,
                detail: String::new(),
                tier: Tier::Read,
                workspace: "D:/fixture".into(),
                docgen_policy: None,
                docgen_evidence: None,
                docgen_routes: Vec::new(),
                model: String::new(),
                effort: String::new(),
                runtime: None,
                sessions: HashMap::from([("dm".into(), "history".into())]),
                active: ActiveSessions::default(),
                applied: HashMap::new(),
                unsupported_efforts: HashSet::new(),
                probe: None,
                catalog: None,
                mirror: None,
                mcp: Vec::new(),
                image_prompt: false,
            }),
            start_lock: Mutex::new(()),
            new_gate: SessionNewGate::default(),
            tag: String::new(),
        }
    }

    #[tokio::test]
    async fn configure_clears_sessions_when_effort_returns_to_auto() {
        let engine = engine_fixture();
        {
            let mut g = engine.inner.lock().await;
            g.effort = "high".into();
            g.sessions.insert("dm".into(), "history".into());
            g.applied
                .insert("history".into(), ("model".into(), "high".into()));
            g.active.started();
            g.active.record("dm", "history", "resume");
        }
        assert!(
            !engine
                .configure(Tier::Read, "D:/fixture".into(), "model".into(), "".into())
                .await
        );
        let g = engine.inner.lock().await;
        assert!(g.effort.is_empty());
        assert!(
            g.sessions.is_empty(),
            "应丢掉 ACP 会话映射以免 resume 沿用 high"
        );
        assert!(g.applied.is_empty());
        assert!(g.active.validated.is_empty());
    }

    #[tokio::test]
    async fn configure_and_set_mcp_retire_validation_without_erasing_history() {
        let engine = engine_fixture();
        {
            let mut g = engine.inner.lock().await;
            g.active.started();
            g.active.record("dm", "history", "new");
        }
        // Model selection does not invalidate the runtime session.
        assert!(
            !engine
                .configure(
                    Tier::Read,
                    "D:/fixture".into(),
                    "model".into(),
                    "high".into()
                )
                .await
        );
        assert!(engine.inner.lock().await.active.matches("dm", "history"));
        assert!(
            engine
                .configure(
                    Tier::Workspace,
                    "D:/fixture".into(),
                    "model".into(),
                    "high".into()
                )
                .await
        );
        {
            let g = engine.inner.lock().await;
            assert!(g.active.validated.is_empty());
            assert_eq!(g.sessions["dm"], "history");
            assert_eq!(g.state, EngineState::Stopped);
        }
        let spec = || crate::mcp::McpServerSpec {
            name: "fixture".into(),
            command: "node".into(),
            args: "a.js".into(),
        };
        engine.set_mcp(vec![spec()]).await;
        {
            let mut g = engine.inner.lock().await;
            g.active.started();
            g.active.record("dm", "history", "resume");
        }
        engine.set_mcp(vec![spec()]).await;
        assert!(engine.inner.lock().await.active.matches("dm", "history"));
        engine.set_mcp(Vec::new()).await;
        {
            let g = engine.inner.lock().await;
            assert!(g.active.validated.is_empty());
            assert_eq!(g.sessions["dm"], "history");
        }
        assert!(
            engine
                .configure(
                    Tier::Workspace,
                    "D:/changed".into(),
                    "model".into(),
                    "high".into()
                )
                .await
        );
    }

    #[test]
    fn effective_mcp_config_detects_command_args_and_removal() {
        let spec = |command: &str, args: &str| crate::mcp::McpServerSpec {
            name: "fixture".into(),
            command: command.into(),
            args: args.into(),
        };
        assert_eq!(
            acp_mcp_servers(&[spec(" node ", "a.js")]),
            acp_mcp_servers(&[spec("node", "a.js")])
        );
        assert_ne!(
            acp_mcp_servers(&[spec("node", "a.js")]),
            acp_mcp_servers(&[spec("node", "b.js")])
        );
        assert_ne!(
            acp_mcp_servers(&[spec("node", "a.js")]),
            acp_mcp_servers(&[])
        );
        assert_ne!(
            acp_mcp_servers(&[spec("node", "a.js")]),
            acp_mcp_servers(&[spec("other", "a.js")])
        );
    }

    #[test]
    fn skywalking_mcp_spec_tracks_config_changes() {
        let base =
            std::env::temp_dir().join(format!("wecom-sw-native-{:x}", rand::random::<u128>()));
        let exe = std::path::Path::new(r"C:\Program Files\AI Workbench\ai_workbench.exe");
        let spec = |addr: &str, header: &str, offset| {
            ensure_skywalking_mcp_spec_in(&base, exe, addr, header, offset)
                .unwrap()
                .unwrap()
        };
        let first = spec("http://oap.example/graphql", "Auth: x", Some(480));
        assert_eq!(first.command, exe.to_string_lossy());
        assert!(first.args.starts_with("--skywalking-mcp "));
        let wire = acp_mcp_servers(std::slice::from_ref(&first));
        assert_eq!(wire[0]["args"][0], "--skywalking-mcp");
        assert_eq!(wire[0]["args"].as_array().unwrap().len(), 2);
        assert_eq!(
            first.args,
            spec("  http://oap.example/graphql  ", "Auth: x", Some(480)).args
        );
        assert_ne!(
            first.args,
            spec("http://oap2.example", "Auth: x", Some(480)).args
        );
        assert_ne!(
            first.args,
            spec("http://oap.example/graphql", "Auth: y", Some(480)).args
        );
        assert_ne!(
            first.args,
            spec("http://oap.example/graphql", "Auth: x", Some(0)).args
        );
        assert!(ensure_skywalking_mcp_spec_in(&base, exe, " ", "", None)
            .unwrap()
            .is_none());
        // A second account's configuration must never delete the first account's file.
        let first_path = skywalking_spec_config(&first).unwrap();
        assert!(first_path.is_file());
        let config: Value = serde_json::from_slice(&std::fs::read(&first_path).unwrap()).unwrap();
        assert_eq!(
            crate::secret_protect::unprotect_secret(config["header"].as_str().unwrap()).unwrap(),
            "Auth: x"
        );
        assert!(!base.join("skywalking-mcp.mjs").exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn skywalking_turn_markers_are_engine_and_session_scoped() {
        let base =
            std::env::temp_dir().join(format!("wecom-sw-scope-{:x}", rand::random::<u128>()));
        let exe = std::path::Path::new(r"C:\Program Files\AI Workbench\ai_workbench.exe");
        let template =
            ensure_skywalking_mcp_spec_in(&base, exe, "http://oap.example", "", Some(480))
                .unwrap()
                .unwrap();
        let engine = DshEngine::with_tag("scope-bot-a");
        engine.inner.lock().await.mcp = vec![template.clone()];
        let a = scoped_skywalking_specs(&[template.clone()], "scope-bot-a", "session-a").unwrap();
        let b = scoped_skywalking_specs(&[template.clone()], "scope-bot-a", "session-b").unwrap();
        let other = scoped_skywalking_specs(&[template], "scope-bot-b", "session-a").unwrap();
        let path_a = skywalking_spec_config(&a[0]).unwrap();
        let path_b = skywalking_spec_config(&b[0]).unwrap();
        assert_ne!(path_a, path_b);
        assert_ne!(a[0].args, other[0].args);
        engine
            .mark_skywalking_turn("session-a", "turn-one")
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(skywalking_turn_path(&path_a)).unwrap(),
            "turn-one"
        );
        assert!(!skywalking_turn_path(&path_b).exists());
        engine.mark_skywalking_turn("session-a", " ").await.unwrap();
        assert_eq!(
            std::fs::read_to_string(skywalking_turn_path(&path_a)).unwrap(),
            "turn-one"
        );
        engine
            .mark_skywalking_turn("session-b", "turn-two")
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(skywalking_turn_path(&path_b)).unwrap(),
            "turn-two"
        );
        assert_eq!(
            std::fs::read_to_string(skywalking_turn_path(&path_a)).unwrap(),
            "turn-one"
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn tier_mapping_covers_all_four() {
        assert_eq!(Tier::parse("read").sandbox_mode(), "read-only");
        assert_eq!(Tier::parse("workspace").sandbox_mode(), "workspace-write");
        assert_eq!(Tier::parse("review").sandbox_mode(), "workspace-write");
        assert_eq!(Tier::parse("full").sandbox_mode(), "danger-full-access");
        assert_eq!(Tier::parse("full").approval_policy(), "never");
        assert_eq!(Tier::parse("workspace").approval_policy(), "ask");
        // 未知值 fail-closed 到只读
        assert_eq!(Tier::parse("bogus").sandbox_mode(), "read-only");
    }

    #[test]
    fn permission_options_prefer_the_once_kinds() {
        let params = json!({
            "sessionId": "s1",
            "options": [
                { "optionId": "allow-once", "kind": "allow_once", "name": "Allow once" },
                { "optionId": "reject-once", "kind": "reject_once", "name": "Reject" },
            ]
        });
        let (allow, reject) = permission_options(&params);
        assert_eq!(allow.as_deref(), Some("allow-once"));
        assert_eq!(reject.as_deref(), Some("reject-once"));
    }

    #[test]
    fn permission_summary_uses_title_then_recent_then_neutral() {
        let titled =
            json!({ "toolCall": { "toolCallId": "c1", "title": "  编辑文件\nsrc/main.rs  " } });
        assert_eq!(permission_summary(&titled, ""), "编辑文件 src/main.rs");

        // title 缺失：用最近一步兜底，且不重复提示前缀
        let bare = json!({ "toolCall": { "toolCallId": "c2" } });
        let with_recent = permission_summary(&bare, "读取文件 attach-8.jpg");
        assert_eq!(with_recent, "最近一步「读取文件 attach-8.jpg」需要授权");
        assert!(!with_recent.contains("DeepSeek Harness"));

        // 正在思考不是动作，回落中性描述
        let thinking = permission_summary(&bare, "正在思考");
        assert!(thinking.contains("未说明具体动作"));
        assert!(!thinking.contains("DeepSeek Harness"));

        // dsh 自带的「DeepSeek Harness 需要你确认」前缀（含重复）要剥掉，只留动作
        let engine_title = json!({
            "toolCall": {
                "toolCallId": "c3",
                "title": "DeepSeek Harness 需要你确认：\nDeepSeek Harness 需要你确认一个操作",
            }
        });
        let cleaned = permission_summary(&engine_title, "");
        assert_eq!(cleaned, "一个操作");
        assert!(!cleaned.contains("DeepSeek Harness"));
    }

    #[test]
    fn acp_image_block_normalizes_media_type() {
        let b = acp_image_block("image/jpeg; charset=binary", "AAAA");
        assert_eq!(b.get("type").and_then(|v| v.as_str()), Some("image"));
        assert_eq!(
            b.get("mimeType").and_then(|v| v.as_str()),
            Some("image/jpeg")
        );
        assert_eq!(b.get("data").and_then(|v| v.as_str()), Some("AAAA"));
        // png / webp / gif 原样保留，未知类型回退 jpeg（实现已迁到 wecom_media）
        let normalize = crate::wecom_media::normalize_image_media_type;
        assert_eq!(normalize("image/PNG"), "image/png");
        assert_eq!(normalize("image/webp"), "image/webp");
        assert_eq!(normalize("image/gif"), "image/gif");
        assert_eq!(normalize("application/octet-stream"), "image/jpeg");
    }

    #[test]
    fn config_options_split_by_provider_and_effort() {
        let options = json!([
            {
                "id": "model",
                "currentValue": "[\"workbuddy\",\"deepseek-v4.1-flash\"]",
                "options": [
                    { "group": "workbuddy", "name": "WorkBuddy", "options": [
                        { "value": "[\"workbuddy\",\"deepseek-v4.1-flash\"]", "name": "Deepseek-V4.1-Flash" }
                    ] },
                    { "group": "mimo", "name": "MiMo", "options": [
                        { "value": "[\"mimo\",\"mimo-v2\"]", "name": "mimo-v2" }
                    ] }
                ]
            },
            {
                "id": "reasoning_effort",
                "currentValue": "high",
                "options": [
                    { "value": "", "name": "Provider default" },
                    { "value": "high", "name": "high" }
                ]
            }
        ]);
        let catalog = parse_config_options(&options);
        assert_eq!(catalog.current, "[\"workbuddy\",\"deepseek-v4.1-flash\"]");
        assert_eq!(catalog.groups.len(), 2);
        assert_eq!(catalog.groups[1].name, "MiMo");
        assert_eq!(catalog.groups[1].options[0].value, "[\"mimo\",\"mimo-v2\"]");
        let effort = catalog.effort.as_ref().expect("应有思考强度");
        assert_eq!(effort.current, "high");
        assert_eq!(effort.options.len(), 2);
        assert!(!catalog.is_empty());
    }

    #[test]
    fn config_options_tolerate_missing_fields() {
        let catalog = parse_config_options(&json!(null));
        assert!(catalog.is_empty());
        assert!(catalog.effort.is_none());
    }

    #[test]
    fn missing_key_error_becomes_actionable() {
        let raw = "Internal error: turn failed: llm-deepseek: no API key for provider route \"deepseek-official\" (code -32603)";
        let text = friendly_turn_error(raw);
        assert!(text.contains("Harness → 模型页"), "{text}");
        assert!(text.contains("-32603"), "原始错误要保留：{text}");
        assert!(!is_transient_turn_error(raw), "缺密钥不应自动重试");
        // 其它错误原样返回
        assert_eq!(friendly_turn_error("boom"), "boom");
    }

    #[test]
    fn concurrency_limit_error_is_transient_and_actionable() {
        let raw = "Internal error: turn failed: Concurrency limit exceeded for user, please retry later（code -32603）";
        let text = friendly_turn_error(raw);
        assert!(text.contains("并发受限"), "{text}");
        assert!(text.contains("请稍后重试"), "{text}");
        assert!(text.contains("-32603"), "原始错误要保留：{text}");
        assert!(is_transient_turn_error(raw));
        assert!(is_transient_turn_error(&text));
        assert_eq!(friendly_turn_error(&text), text, "友好文案应幂等");
        assert!(!is_transient_turn_error(
            "Internal error: turn failed: llm-deepseek: no API key for provider route \"x\" (code -32603)"
        ));
    }

    #[test]
    fn max_completion_tokens_error_becomes_actionable() {
        let raw = r#"Internal error: turn failed: 400: {"code":"400","message":"Param Incorrect","param":"max_completion_tokens is too large: 242347. This model supports at most 131072 completion tokens, whereas you provided 242347.","type":""} (code -32603)"#;
        let text = friendly_turn_error(raw);
        assert!(text.contains("最长输出"), "{text}");
        assert!(text.contains("重新同步"), "{text}");
        assert!(text.contains("131072"), "{text}");
    }

    #[test]
    fn session_resume_error_becomes_actionable() {
        let raw = "session/resume 失败：Internal error（code -32603）";
        let text = friendly_turn_error(raw);
        assert!(text.contains("新对话") || text.contains("新会话"), "{text}");
        assert!(
            text.contains("重启通道") || text.contains("IM机器人"),
            "{text}"
        );
        assert!(
            !text.contains("原始错误"),
            "resume 文案不再贴完整原始错误：{text}"
        );

        let busy = "session/resume 失败：already active（code -32603）";
        let busy_text = friendly_turn_error(busy);
        assert!(
            busy_text.contains("停止") || busy_text.contains("还在处理"),
            "{busy_text}"
        );
    }

    #[test]
    fn docgen_patch_installs_mandatory_guard_and_disables_command_tools() {
        let patch = docgen_patch_yaml(
            std::path::Path::new("C:/guard.mjs"),
            std::path::Path::new("C:/ready.json"),
            std::path::Path::new("D:/isolated"),
            "doc",
            true,
            Some(".evidence"),
            &[],
        )
        .unwrap();
        let rows: serde_yaml::Value = serde_yaml::from_str(&patch).unwrap();
        let rows = rows.as_sequence().unwrap();
        assert!(rows.iter().any(
            |r| r["id"].as_str() == Some("tool-pwsh") && r["disabled"].as_bool() == Some(true)
        ));
        let guard = &rows.last().unwrap()["insert"][0];
        assert_eq!(guard["name"].as_str(), Some("C:/guard.mjs"));
        assert_eq!(guard["config"]["readonly"].as_bool(), Some(true));
        assert_eq!(guard["config"]["docDir"].as_str(), Some("doc"));
        assert_eq!(guard["config"]["evidenceDir"].as_str(), Some(".evidence"));
        assert!(rows
            .iter()
            .any(|r| r["id"].as_str() == Some("agent-instructions")
                && r["disabled"].as_bool() == Some(true)));
    }

    /// 覆盖层必须能被 YAML 解析，且 Windows 反斜杠路径不会把文档写坏。
    #[test]
    fn permission_patch_is_valid_yaml() {
        let body = permission_patch_yaml(Tier::Read, r"D:\ai_project\ai-workbench");
        let parsed: serde_yaml::Value = serde_yaml::from_str(&body).expect("patch 应是合法 YAML");
        let rows = parsed.as_sequence().expect("顶层是行数组");
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[1]
                .get("config")
                .and_then(|c| c.get("mode"))
                .and_then(|m| m.as_str()),
            Some("read-only")
        );
        assert_eq!(
            rows[1]
                .get("config")
                .and_then(|c| c.get("workspaceRoot"))
                .and_then(|m| m.as_str()),
            Some(r"D:\ai_project\ai-workbench")
        );
        assert_eq!(
            rows[2]
                .get("config")
                .and_then(|c| c.get("policy"))
                .and_then(|m| m.as_str()),
            Some("ask")
        );
        assert_eq!(
            rows[0].get("disabled").and_then(|v| v.as_bool()),
            Some(true)
        );
    }

    /// 标题前缀行必须能被 YAML 解析，且 Windows 反斜杠路径原样往返。
    #[test]
    fn channel_title_prefix_patch_is_valid_yaml() {
        let plugin = std::path::Path::new(
            r"D:\data\com.ai-workbench.app\wecom-dsh\channel-title-prefix.mjs",
        );
        let body = channel_title_prefix_patch_yaml(plugin, CHANNEL_TITLE_LABEL).unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&body).expect("patch 应是合法 YAML");
        let rows = parsed.as_sequence().expect("顶层是行数组");
        assert_eq!(rows.len(), 1, "只追加一行 insert");
        let entry = &rows[0]["insert"][0];
        assert_eq!(
            entry["id"].as_str(),
            Some("ai-workbench-channel-title-prefix")
        );
        assert_eq!(
            entry["name"].as_str(),
            Some(r"D:\data\com.ai-workbench.app\wecom-dsh\channel-title-prefix.mjs")
        );
        assert_eq!(entry["config"]["label"].as_str(), Some("企业微信"));
    }

    /// 插件本体（`include_str!` 落盘的那份）必须导出 DSH 认得的三件套，
    /// 且前缀标签与 dsh-im 的中文标签逐字一致（含 U+00B7 两侧半角空格）。
    #[test]
    fn channel_title_prefix_plugin_exports_expected_shape() {
        let source = include_str!("channel_title_prefix.mjs");
        assert!(source.contains("export const name = 'ai-workbench-channel-title-prefix'"));
        assert!(source.contains("export const inject = ['sessions']"));
        assert!(source.contains("export function apply(ctx, config)"));
        assert!(source.contains("const DEFAULT_LABEL = '企业微信'"));
        assert!(
            source.contains("`${label} · `"),
            "前缀格式必须是「标签 + 空格 + U+00B7 + 空格」"
        );
    }

    /// 文件名带 tag：通道引擎与 docgen 引擎各起一个 DSH 进程时不能写同一个插件文件。
    #[test]
    fn channel_title_prefix_file_name_keeps_tag() {
        assert_eq!(
            channel_title_prefix_file_name(""),
            "channel-title-prefix.mjs"
        );
        assert_eq!(
            channel_title_prefix_file_name("docgen-42"),
            "channel-title-prefix-docgen-42.mjs"
        );
    }

    #[test]
    fn reverse_doc_sessions_use_dedicated_title_label() {
        assert_eq!(
            title_label_for_tag("reverse-doc-workspace"),
            REVERSE_DOC_TITLE_LABEL
        );
        assert_eq!(
            title_label_for_tag("reverse-doc-catalog"),
            REVERSE_DOC_TITLE_LABEL
        );
        assert_eq!(title_label_for_tag("docgen-42"), CHANNEL_TITLE_LABEL);
        assert_eq!(title_label_for_tag(""), CHANNEL_TITLE_LABEL);
        assert!(is_reverse_doc_tag("reverse-doc-workspace"));
        assert!(!is_reverse_doc_tag("docgen-1"));
    }

    #[test]
    fn reverse_doc_title_prefix_patch_keeps_label() {
        let plugin = std::path::Path::new(
            r"D:\data\com.ai-workbench.app\wecom-dsh\channel-title-prefix-reverse-doc.mjs",
        );
        let body = channel_title_prefix_patch_yaml(plugin, REVERSE_DOC_TITLE_LABEL).unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&body).expect("patch 应是合法 YAML");
        let entry = &parsed.as_sequence().unwrap()[0]["insert"][0];
        assert_eq!(entry["config"]["label"].as_str(), Some("逆向工程"));
    }

    #[test]
    fn host_retire_message_is_not_retried() {
        assert!(!is_transient_turn_error(
            "文档任务引擎已由宿主回收，本轮结束"
        ));
        assert_eq!(
            friendly_turn_error("文档任务引擎已由宿主回收，本轮结束"),
            "文档任务引擎已由宿主回收，本轮结束"
        );
    }

    #[test]
    fn dsh_turn_drop_only_removes_matching_prompt_id() {
        let shared = Arc::new(RpcShared::new());
        let (tx_writer, _rx_writer) = mpsc::unbounded_channel::<Value>();
        let (tx_old, rx_old) = mpsc::unbounded_channel::<DshEvent>();
        let (tx_new, mut rx_new) = mpsc::unbounded_channel::<DshEvent>();
        let session = "sess-followup".to_string();

        {
            let mut turns = shared.turns.lock().unwrap_or_else(|e| e.into_inner());
            turns.insert(
                session.clone(),
                TurnSink {
                    prompt_id: 1,
                    tx: tx_old,
                },
            );
        }
        {
            let mut ids = shared.prompt_ids.lock().unwrap_or_else(|e| e.into_inner());
            ids.insert(1, session.clone());
        }

        let old = DshTurn {
            session_id: session.clone(),
            events: rx_old,
            responder: DshResponder {
                writer: tx_writer.clone(),
                session_id: session.clone(),
            },
            shared: Arc::clone(&shared),
            prompt_id: 1,
        };

        // 续写已登记新 prompt，再 drop 旧回合（与 orchestrator `turn = next_turn` 同序）。
        {
            let mut turns = shared.turns.lock().unwrap_or_else(|e| e.into_inner());
            turns.insert(
                session.clone(),
                TurnSink {
                    prompt_id: 2,
                    tx: tx_new,
                },
            );
        }
        {
            let mut ids = shared.prompt_ids.lock().unwrap_or_else(|e| e.into_inner());
            ids.insert(2, session.clone());
        }

        drop(old);

        let still = shared
            .turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .map(|s| s.prompt_id);
        assert_eq!(still, Some(2), "旧 DshTurn Drop 不应删掉新 turn");
        assert!(
            shared
                .prompt_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&2)
                .is_some(),
            "新 prompt_id 映射应保留"
        );
        assert!(
            shared
                .prompt_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&1)
                .is_none(),
            "旧 prompt_id 应从映射摘掉"
        );
        // 新通道仍存活：能发出去且接收端能收到。
        {
            let g = shared.turns.lock().unwrap_or_else(|e| e.into_inner());
            let sink = g.get(&session).expect("新 sink 仍在");
            sink.tx
                .send(DshEvent::Done(Ok(json!({"stopReason": "end_turn"}))))
                .expect("新通道应仍可写");
        }
        assert!(
            matches!(rx_new.try_recv(), Ok(DshEvent::Done(Ok(_)))),
            "期望收到新通道 Done"
        );
    }
}
