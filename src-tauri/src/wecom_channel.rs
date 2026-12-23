//! 企微智能机器人通道：生命周期、Tauri 命令、与设置页对接。

use std::collections::HashMap;
use std::sync::atomic::AtomicU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{oneshot, Mutex};

use crate::wecom_dsh::{DshEngine, DshStatus, Tier};
use crate::wecom_orchestrator::{Orchestrator, WecomAgentConfig};
use crate::wecom_policy::{DmPolicy, GroupPolicy, PendingPair, PolicyState};
use crate::wecom_ws::WecomSocket;

/// 待决审批的来源：两个引擎的回执通道完全不同。
pub enum ApprovalKind {
    /// 天玑：回灌 `agent_decide`。
    Tianji {
        request_id: String,
        call_ids: Vec<String>,
    },
    /// DSH：只留一句摘要，真正的回执由等待方（握有 ACP 请求 id）完成。
    Dsh { summary: String },
    /// Codex CLI：原生审批或宿主动态工具等待聊天中的审批码。
    Codex {
        summary: String,
        interaction: CodexInteraction,
    },
}

#[derive(Clone, Debug)]
pub enum CodexInteraction {
    Approval { allow_session: bool },
    UserInput { questions: Vec<crate::im_codex::NativeQuestion> },
    McpElicitation { mode: String, requested_schema: Option<serde_json::Value> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalOwner {
    pub bot: String,
    pub chat: String,
    pub user: String,
    pub session: String,
}

impl ApprovalOwner {
    pub fn matches(&self, other: &Self) -> bool {
        !self.bot.is_empty()
            && !self.user.is_empty()
            && !self.chat.is_empty()
            && !self.session.is_empty()
            && self == other
    }
}

/// 一次企微审批待决项：用户用聊天里的「审批码」回复来放行/拒绝。
pub struct PendingApproval {
    pub kind: ApprovalKind,
    pub owner: ApprovalOwner,
    pub request_id: String,
    /// 天玑档才有意义：「本轮同类都允许」；DSH 只有一次性授权。
    /// 目前提示文案在 emit 时就已经写好，这里只留档备查。
    #[allow(dead_code)]
    pub can_remember: bool,
    pub created: Instant,
    /// DSH 档的等待端：用户作答后从这里回传 allow/deny。
    pub reply: Option<oneshot::Sender<bool>>,
    /// Codex CLI 审批的协议决定。
    pub codex_reply: Option<oneshot::Sender<crate::im_codex::native::NativeInteraction>>,
}

/// 当前回合的企微出站目标（用于把媒体发回同一条对话流）。
pub struct OutTarget {
    pub bot_id: String,
    pub req_id: String,
    pub stream_id: String,
}

/// 单个企微 bot 的运行时：独立长连接、编排器、DSH 与文档更新配置。
pub struct BotRuntime {
    pub sock: Arc<WecomSocket>,
    pub orch: Arc<Orchestrator>,
    pub applied: Mutex<Option<AppliedCreds>>,
    pub effective_config: Mutex<Option<crate::wecom_channel_config::ConfigSnapshot>>,
    pub api_token: Mutex<Option<(String, Instant)>>,
    pub dsh: Arc<DshEngine>,
    pub docgen_dsh: Arc<DshEngine>,
    pub skywalking: Arc<Mutex<(String, String)>>,
    pub skywalking_timezone: Arc<Mutex<Option<i32>>>,
    pub docgen: Mutex<crate::wecom_docgen::DocgenConfig>,
}

/// bot id → 运行时（仅 enabled 且 apply 成功的实例）。
pub struct WecomState {
    pub bots: Mutex<HashMap<String, Arc<BotRuntime>>>,
    /// Serializes validation + commit of channel configuration.
    pub apply_lock: Mutex<()>,
    /// 企微内审批：审批码 -> 待决项
    pub pending_approvals: Mutex<HashMap<String, PendingApproval>>,
    /// 自增审批码序号
    pub approval_seq: AtomicU32,
    /// 当前回合的出站目标（wecom_send_image/file 工具用）
    pub out_targets: Mutex<HashMap<String, OutTarget>>,
    pub approval_owners: Mutex<HashMap<String, ApprovalOwner>>,
}

/// 审批码有效期（与 harness 的 APPROVAL_WAIT 对齐）
pub const APPROVAL_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, PartialEq, Eq)]
pub struct AppliedCreds {
    pub bot_id: String,
    pub secret: String,
    /// 业务 API（文档/日程/智能表格）用的自建应用凭证；None = 未配置
    pub corp_id: Option<String>,
    pub corp_secret: Option<String>,
}

/// 将 bot id 消毒为文件系统安全片段（用于 DSH sessions / patch 文件名）。
pub fn sanitize_bot_tag(bot_id: &str) -> String {
    let s: String = bot_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "default".into()
    } else {
        s
    }
}

fn dsh_tags(bot_id: &str) -> (String, String) {
    let slug = sanitize_bot_tag(bot_id);
    (format!("bot-{slug}"), format!("docgen-{slug}"))
}

impl BotRuntime {
    pub fn new(bot_id: &str) -> Self {
        let sock = Arc::new(WecomSocket::new());
        let (channel_tag, docgen_tag) = dsh_tags(bot_id);
        let dsh = Arc::new(DshEngine::with_tag(channel_tag));
        let docgen_dsh = Arc::new(DshEngine::with_tag(docgen_tag));
        let skywalking = Arc::new(Mutex::new((String::new(), String::new())));
        let skywalking_timezone = Arc::new(Mutex::new(None));
        let orch = Arc::new(Orchestrator::new(
            Arc::clone(&sock),
            Arc::clone(&dsh),
            bot_id.to_string(),
            Arc::clone(&skywalking),
            Arc::clone(&skywalking_timezone),
        ));
        Self {
            sock,
            orch,
            applied: Mutex::new(None),
            effective_config: Mutex::new(None),
            api_token: Mutex::new(None),
            dsh,
            docgen_dsh,
            skywalking,
            skywalking_timezone,
            docgen: Mutex::new(crate::wecom_docgen::DocgenConfig::default()),
        }
    }
}

impl WecomState {
    pub fn new() -> Self {
        Self {
            bots: Mutex::new(HashMap::new()),
            apply_lock: Mutex::new(()),
            pending_approvals: Mutex::new(HashMap::new()),
            approval_seq: AtomicU32::new(0),
            out_targets: Mutex::new(HashMap::new()),
            approval_owners: Mutex::new(HashMap::new()),
        }
    }

    pub async fn bot(&self, bot_id: &str) -> Option<Arc<BotRuntime>> {
        self.bots.lock().await.get(bot_id).cloned()
    }

    pub async fn bots_snapshot(&self) -> Vec<Arc<BotRuntime>> {
        self.bots.lock().await.values().cloned().collect()
    }

    /// 任意已启用 bot（稳定顺序：按 id 排序）。
    pub async fn first_bot(&self) -> Option<Arc<BotRuntime>> {
        let mut ids: Vec<_> = self.bots.lock().await.keys().cloned().collect();
        ids.sort();
        for id in ids {
            if let Some(b) = self.bot(&id).await {
                if !b.sock.is_virtual() && b.applied.lock().await.is_some() {
                    return Some(b);
                }
            }
        }
        None
    }

    pub async fn resolve_bot_for_request(&self, request_id: &str) -> Option<Arc<BotRuntime>> {
        let owner = self.approval_owners.lock().await.get(request_id).cloned()?;
        self.bot(&owner.bot).await
    }

    pub fn any_skywalking_ready(bots: &[Arc<BotRuntime>]) -> bool {
        bots.iter().any(|b| {
            b.skywalking
                .try_lock()
                .map(|g| !g.0.trim().is_empty())
                .unwrap_or(false)
        })
    }

    /// 退出时杀掉所有 bot 的 DSH 子进程。
    pub fn kill_all_dsh(&self) {
        if let Ok(guard) = self.bots.try_lock() {
            for bot in guard.values() {
                bot.dsh.kill_now();
                bot.docgen_dsh.kill_now();
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomApplyRequest {
    pub enabled: bool,
    pub bot_id: String,
    /// 明文 Secret（前端在保存时经 protect 存档；apply 时传解密后的明文或仍带 enc:v1:）
    pub bot_secret: String,
    /// 自建应用 Corpid + Secret（选填）：文档/日程/智能表格等业务 Open API 用；
    /// 机器人 Bot ID/Secret 不能当 corpid 用（企微会回 40013）。
    #[serde(default)]
    pub corp_id: String,
    /// enc:v1: 密文或明文，与 bot_secret 同规则
    #[serde(default)]
    pub corp_secret: String,
    #[serde(default)]
    pub bot_display_name: String,
    /// Full-sentence self-introduction returned verbatim; empty uses the built-in default.
    #[serde(default)]
    pub self_intro: String,
    /// Fully resolved, local skill instructions. Kept separate from the editable
    /// 2000-character contextual hint so skill bodies cannot be silently clipped.
    #[serde(default)]
    pub skill_block: String,
    #[serde(default)]
    pub dm_policy: String,
    #[serde(default)]
    pub group_policy: String,
    #[serde(default = "default_true")]
    pub require_mention: bool,
    #[serde(default)]
    pub allow_users: Vec<String>,
    #[serde(default)]
    pub allow_groups: Vec<String>,
    #[serde(default)]
    pub paired_users: Vec<String>,
    /// 绑定天玑跑回合所需的模型与权限；天玑档 enabled 时必填
    #[serde(default)]
    pub agent: Option<WecomAgentConfig>,
    /// Independent from the Tianji model snapshot. Missing fields retain legacy agent fallback.
    #[serde(default)]
    pub mcp: Option<Vec<crate::mcp::McpServerSpec>>,
    #[serde(default)]
    pub mcp_enabled: Option<bool>,
    /// 回话引擎：tianji（默认）| dsh | codex
    #[serde(default)]
    pub engine: String,
    /// 渠道权限档位（read/workspace/review/full）；天玑档仍以 agent.permission 为准，
    /// 这份顶层副本给 DSH 档用（它不需要天玑的模型快照）。
    #[serde(default)]
    pub permission: String,
    /// DSH 引擎的工作区绝对路径；空则回落 agent.repo_path
    #[serde(default)]
    pub workspace: String,
    /// DSH 引擎选中的模型（ACP 的不透明 value：`["provider","model"]`）；空 = DSH 默认路由
    #[serde(default)]
    pub dsh_model: String,
    /// DSH 引擎的思考强度（空 = provider 默认）
    #[serde(default)]
    pub dsh_effort: String,
    #[serde(default)]
    pub codex_model: String,
    #[serde(default)]
    pub codex_effort: String,
    #[serde(default)]
    pub codex_profile_id: String,
    #[serde(default)]
    pub codex_profile_revision: u64,
    #[serde(default)]
    pub codex_binding_revision: u64,
    #[serde(default)]
    pub codex_plan_first: bool,
    #[serde(default)]
    pub codex_subagents: bool,
    #[serde(default)]
    pub codex_resource_warnings: Vec<String>,
    #[serde(default)]
    pub web_allow: Vec<String>,
    #[serde(default)]
    pub web_tier: String,
    #[serde(default)]
    pub web_search_provider: String,
    #[serde(default)]
    pub web_search_key: String,
    /// 问答模式：`doc`（文档优先）| `doc_code`（文档+代码回退）| `code`（仅代码）。空 = doc_code。
    #[serde(default)]
    pub answer_mode: String,
    /// 逆向文档目录（相对工作区），默认 `doc`。
    #[serde(default)]
    pub doc_dir: String,
    /// 私聊增强提示词开关。
    #[serde(default)]
    pub enhance_dm_enabled: bool,
    /// 群聊增强提示词开关。
    #[serde(default)]
    pub enhance_group_enabled: bool,
    /// 私聊增强提示词（最多 2000 字）。
    #[serde(default)]
    pub enhance_dm: String,
    /// 群聊增强提示词（最多 2000 字）。
    #[serde(default)]
    pub enhance_group: String,
    /// SkyWalking OAP 地址（空 = 不下发排障工具）。
    #[serde(default)]
    pub skywalking_addr: String,
    /// SkyWalking 可选 header（`Key: Value`，鉴权版 OAP 用）。
    #[serde(default)]
    pub skywalking_header: String,
    /// OAP fixed UTC offset in minutes; absent uses the local clock.
    #[serde(default)]
    pub skywalking_timezone_offset_minutes: Option<i32>,
    /// 每日自动更新逆向文档：开关。
    #[serde(default)]
    pub auto_update_enabled: bool,
    /// 每日自动更新时间（`HH:MM`），默认 23:00。
    #[serde(default)]
    pub auto_update_time: String,
    /// 要跟踪的 release 分支名，默认 `release`。
    #[serde(default)]
    pub release_branch: String,
    /// 文档自动更新自己的工作区；空 = 沿用 `workspace`（与问答工作区隔离）。
    #[serde(default)]
    pub docgen_repo_path: String,
    /// 文档自动更新自己的文档目录；空 = 沿用 `doc_dir`（与问答的文档目录隔离）。
    #[serde(default)]
    pub docgen_doc_dir: String,
    /// 企微群机器人 webhook URL（或仅 key）；变动通知推到这里。可为 enc:v1: 密文。
    #[serde(default)]
    pub webhook_url: String,
    /// 飞书自定义机器人 webhook（完整 URL，enc:v1: 密文）。
    #[serde(default)]
    pub webhook_feishu: String,
    /// 钉钉自定义机器人 webhook（完整 URL，enc:v1: 密文）。
    #[serde(default)]
    pub webhook_dingtalk: String,
    /// 可选 5 段 unix cron；非空则覆盖每日 HH:MM。
    #[serde(default)]
    pub docgen_cron: String,
    /// 文档补跑回溯天数（0=不限制，默认 7，上限 30）。
    #[serde(default = "default_lookback_days")]
    pub docgen_lookback_days: u32,
    /// 变更来源子仓白名单（绝对路径）；空=仅文档目录所在仓。
    #[serde(default)]
    pub docgen_repo_allowlist: Vec<String>,
    /// 更新 system 提示词模板；空=内置默认。
    #[serde(default)]
    pub docgen_system_prompt: String,
    /// 质检 system 提示词模板；空=内置默认。
    #[serde(default)]
    pub docgen_quality_prompt: String,
    /// 预览模式：产物保留独立 worktree。
    #[serde(default)]
    pub docgen_preview: bool,
    /// 全量建档：忽略采集点，从当前 HEAD 建初始文档。
    #[serde(default)]
    pub docgen_full_init: bool,
    /// 质量自检第二轮。
    #[serde(default)]
    pub docgen_quality_check: bool,
    /// 质检阻断项默认停止提交与发布。
    #[serde(default = "default_true")]
    pub docgen_quality_gate: bool,
    /// 轮询 origin/release 超前后自动跑。
    #[serde(default)]
    pub docgen_poll_release: bool,
    /// 采集前先同步来源仓（fetch + 仅快进）。
    #[serde(default)]
    pub docgen_sync_sources: bool,
    /// 文档自动更新用哪个引擎：`inherit`（跟随回答设置，默认）| `tianji` | `dsh`。
    #[serde(default)]
    pub docgen_engine: String,
    /// 天玑档独立模型快照；不依赖企微通道是否启用。
    #[serde(default)]
    pub docgen_agent: Option<WecomAgentConfig>,
    /// 文档更新（DSH 档）用的模型；空 = 沿用「回答设置」里的 DSH 模型。
    #[serde(default)]
    pub docgen_dsh_model: String,
    /// 文档更新（DSH 档）用的思考强度；空 = 沿用「回答设置」里的 DSH 思考强度。
    #[serde(default)]
    pub docgen_dsh_effort: String,
    /// 文档更新后自动 commit（默认开）。
    #[serde(default = "default_true")]
    pub auto_commit: bool,
    /// commit 后 push 到远端（默认关）。
    #[serde(default)]
    pub auto_push: bool,
    /// 全局并发回合上限（默认 2，范围 1–8；0/越界回落默认）。
    #[serde(default)]
    pub max_jobs: usize,
}

pub(crate) fn effective_mcp(
    explicit: Option<Vec<crate::mcp::McpServerSpec>>,
    enabled: Option<bool>,
    legacy: Option<&WecomAgentConfig>,
) -> Vec<crate::mcp::McpServerSpec> {
    if !enabled.unwrap_or_else(|| legacy.map(|a| a.mcp_enabled).unwrap_or(true)) {
        return Vec::new();
    }
    explicit.unwrap_or_else(|| legacy.map(|a| a.mcp.clone()).unwrap_or_default())
}

fn default_true() -> bool {
    true
}

fn default_lookback_days() -> u32 {
    7
}

fn normalize_lookback_days(n: u32) -> u32 {
    n.min(30)
}

fn normalize_repo_allowlist(list: &[String], workspace: &str) -> Vec<String> {
    use std::path::Path;
    let ws = Path::new(workspace.trim());
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in list {
        let p = raw.trim();
        if p.is_empty() {
            continue;
        }
        let path = Path::new(p);
        if !path.is_dir() {
            continue;
        }
        let key = p.replace('/', "\\").to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        // 有 workspace 时要求落在其下（或等于）；空 workspace 仍收下有效目录。
        if !workspace.trim().is_empty() {
            let under = match (path.canonicalize(), ws.canonicalize()) {
                (Ok(c), Ok(a)) => c.starts_with(&a) || c == a,
                _ => {
                    let c = p.replace('/', "\\").to_ascii_lowercase();
                    let a = workspace.replace('/', "\\").to_ascii_lowercase();
                    c == a || c.starts_with(&(a + "\\"))
                }
            };
            if !under {
                continue;
            }
        }
        out.push(p.to_string());
    }
    out
}

/// 识别 DSH 与 Codex，旧配置缺省时沿用天玑。
pub fn normalize_engine(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "dsh" => "dsh".into(),
        "codex" => "codex".into(),
        _ => "tianji".into(),
    }
}

/// 文档更新引擎归一化：`inherit`（或空）= 跟随通道引擎；其余只认 `dsh`，其它一律天玑。
pub fn normalize_docgen_engine(raw: &str, channel_engine: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "inherit" | "" if normalize_engine(channel_engine) == "dsh" => "dsh".into(),
        "dsh" => "dsh".into(),
        _ => "tianji".into(),
    }
}

/// 问答模式归一化：`doc` / `code` / `doc_code` / `auto` 原样；空或未知回落 `auto`
/// （auto = 按本条消息意图分流：排障走监控+代码、要代码走代码、其余文档优先）。
pub fn normalize_answer_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "doc" => "doc".into(),
        "code" => "code".into(),
        "doc_code" => "doc_code".into(),
        "linked" => "linked".into(),
        _ => "auto".into(),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomStatus {
    pub state: String,
    pub detail: String,
    pub enabled: bool,
    pub engine: String,
    pub dsh: DshStatus,
    /// 最近一次长连接错误（空串 = 无）。
    pub last_error: String,
    /// 已连接时长（毫秒）；未连上为 None。
    pub connected_ms: Option<u64>,
    pub process_id: u32,
    pub build_label: String,
    pub last_investigation: Option<serde_json::Value>,
    pub last_performance: Option<serde_json::Value>,
    pub last_cross_query: Option<serde_json::Value>,
    pub active_jobs: usize,
    pub waiting_jobs: usize,
    pub max_jobs: usize,
    pub shared_tasks: usize,
    /// 在线 bot 数 / 已配置启用的 bot 总数（多实例聚合）。
    pub bots_online: usize,
    pub bots_total: usize,
    /// 各 bot 运行态（设置页列表用）。
    #[serde(default)]
    pub bots: Vec<WecomBotRuntimeStatus>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomBotRuntimeStatus {
    pub bot_id: String,
    pub display_name: String,
    pub state: String,
    pub detail: String,
    pub enabled: bool,
    pub engine: String,
    pub connected_ms: Option<u64>,
    pub last_error: String,
    /// 这台机器人自己的 DSH 引擎状态（每台一个 ACP 进程，不能沿用顶层的主实例状态）。
    #[serde(default)]
    pub dsh: Option<crate::wecom_dsh::DshStatus>,
    /// 这台机器人自己的并发占用 / 排队 / 生效上限 / 共享任务数。
    /// 设置页左栏按机器人显示，总量仍放在 `WecomStatus` 顶层。
    #[serde(default)]
    pub active_jobs: usize,
    #[serde(default)]
    pub waiting_jobs: usize,
    #[serde(default)]
    pub max_jobs: usize,
    #[serde(default)]
    pub shared_tasks: usize,
}

/// 列 DSH 引擎可用模型（ACP `configOptions`）：设置页「DSH 模型」下拉用。
/// `refresh = true` 时丢掉缓存与旧探针会话重新拉一遍。
///
/// `scope = "docgen"` 读的是文档自动更新那套引擎：它有自己的模型/思考强度，
/// 且通道本身可能还在天玑档，不能拿通道引擎去列。
#[tauri::command]
pub async fn wecom_dsh_models(
    state: State<'_, WecomState>,
    refresh: Option<bool>,
    scope: Option<String>,
    bot_id: Option<String>,
) -> Result<crate::wecom_dsh::DshModelCatalog, String> {
    let bot = match bot_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(id) => state
            .bot(id)
            .await
            .ok_or_else(|| format!("机器人 {id} 未配置"))?,
        None => state
            .first_bot()
            .await
            .ok_or_else(|| "请先启用并保存企微通道".to_string())?,
    };
    let _lifecycle = bot.orch.dsh_lifecycle.lock().await;
    let (engine, stop_after) = if scope.as_deref() == Some("docgen") {
        let docgen_engine = Arc::clone(&bot.docgen_dsh);
        match docgen_engine.ensure_ready().await {
            Ok(()) => (docgen_engine, true),
            Err(err) => {
                let channel_engine = Arc::clone(&bot.dsh);
                let st = channel_engine.status().await;
                if st.state == "ready" {
                    (channel_engine, false)
                } else {
                    return Err(err);
                }
            }
        }
    } else {
        if bot.applied.lock().await.is_none() || *bot.orch.engine.lock().await != "dsh" {
            return Err("请先启用并保存 DSH 企微通道，再读取模型目录".into());
        }
        (Arc::clone(&bot.dsh), false)
    };
    let force = refresh.unwrap_or(false);
    let catalog = if force {
        engine.models(true).await
    } else if let Some(cached) = engine.cached_models().await {
        Ok(cached)
    } else {
        // Cache miss: never hydrate an older workspace probe via models(false).
        engine.models(true).await
    }?;
    // 文档更新那套引擎平时不常驻：只是设置页要看列表，列完就关，别留一个 node 吃内存。
    // 正在跑更新时不能关（会把那一轮掐掉）。
    if stop_after && !crate::wecom_docgen::is_running() {
        engine.stop().await;
    }
    Ok(catalog)
}

/// 重新镜像 DSH 的 profile（把 web 的组合带到 acp），然后重连引擎让新配置生效。
#[tauri::command]
pub async fn wecom_dsh_sync(
    app: AppHandle,
    state: State<'_, WecomState>,
    bot_id: Option<String>,
) -> Result<crate::wecom_dsh_profile::MirrorReport, String> {
    let _apply = state.apply_lock.lock().await;
    let runtime = match bot_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(id) => state
            .bot(id)
            .await
            .ok_or_else(|| format!("机器人 {id} 未配置"))?,
        None => state.first_bot().await.ok_or("请先启用 DSH 企微通道")?,
    };
    let creds = runtime
        .applied
        .lock()
        .await
        .clone()
        .ok_or("请先启用 DSH 企微通道")?;
    if *runtime.orch.engine.lock().await != "dsh" {
        return Err("请先切换到 DSH 引擎".into());
    }
    retire_channel(&state, &runtime, "sync", "profile_sync", &[]).await;
    let result = {
        let _lifecycle = runtime.orch.dsh_lifecycle.lock().await;
        runtime.dsh.stop().await;
        runtime.dsh.sync_profile().await
    };
    start_channel(&app, &runtime, &creds).await?;
    kick_dsh(&app, &runtime);
    result
}

/// 连通自检：校验 release 分支是否存在、webhook 是否可达、SkyWalking 是否可查。
/// 返回一段人类可读的多行结果（每项一行，✅/⚠️/❌）。设置页「测试连通」按钮用。
#[tauri::command]
pub async fn wecom_docgen_test(
    state: State<'_, WecomState>,
    bot_id: Option<String>,
) -> Result<String, String> {
    let runtime = match bot_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(id) => state
            .bot(id)
            .await
            .ok_or_else(|| format!("机器人 {id} 未配置"))?,
        None => state.first_bot().await.ok_or("请先配置企微通道")?,
    };
    let (cfg, sky) = {
        let docgen = runtime.docgen.lock().await.clone();
        let sky = runtime.skywalking.lock().await.clone();
        (docgen, sky)
    };
    let mut lines: Vec<String> = Vec::new();
    let started = std::time::Instant::now();
    crate::wecom_log::write(
        "docgen",
        "test 开始：连通自检（工作区 / webhook / SkyWalking / 引擎）",
    );

    // 1) 工作区 + release 分支（父目录可解析到含文档的子仓）
    let workspace_cfg = cfg.workspace.trim().to_string();
    if workspace_cfg.is_empty() {
        lines.push("⚠️ 工作区未配置（自动更新依赖它）".into());
    } else {
        // git 是阻塞调用：放到阻塞线程池并加超时，避免把运行时线程卡住让整条命令「没反应」。
        let resolved = {
            let ws = workspace_cfg.clone();
            let doc = cfg.doc_dir_or_default();
            tokio::time::timeout(
                std::time::Duration::from_secs(12),
                tokio::task::spawn_blocking(move || {
                    crate::git_commands::resolve_git_workspace(&ws, &doc)
                }),
            )
            .await
        };
        match resolved {
            Err(_) => {
                lines.push("❌ 工作区解析超时（12s）：检查路径是否可访问、git 是否卡住".into());
            }
            Ok(Err(e)) => {
                lines.push(format!("❌ 自检线程异常：{e}"));
            }
            Ok(Ok(Err(e))) => {
                lines.push(format!("❌ {}", crate::git_commands::path_for_markdown(&e)));
            }
            Ok(Ok(Ok(workspace))) => {
                let shown = crate::git_commands::path_for_markdown(&workspace);
                if workspace != workspace_cfg {
                    lines.push(format!(
                        "✅ 工作区已解析到文档仓：{shown}（配置为 {}）",
                        crate::git_commands::path_for_markdown(&workspace_cfg)
                    ));
                }
                let sources =
                    crate::wecom_docgen::resolve_change_sources(&cfg.repo_allowlist, &workspace);
                if cfg.repo_allowlist.is_empty() {
                    lines.push("✅ 变更来源：文档仓（未配置子仓白名单）".into());
                } else {
                    let mut ok = 0usize;
                    let mut bad = Vec::new();
                    for s in &cfg.repo_allowlist {
                        if crate::git_commands::ensure_git_repo(s).is_ok() {
                            ok += 1;
                        } else {
                            bad.push(crate::git_commands::path_for_markdown(s));
                        }
                    }
                    lines.push(format!(
                        "✅ 变更来源白名单：{ok}/{} 有效（实际采集 {} 个）",
                        cfg.repo_allowlist.len(),
                        sources.len()
                    ));
                    if !bad.is_empty() {
                        lines.push(format!(
                            "⚠️ 白名单无效路径：{}",
                            bad.into_iter().take(5).collect::<Vec<_>>().join("、")
                        ));
                    }
                }
                if let Err(e) = crate::git_commands::ensure_git_repo(&workspace) {
                    lines.push(format!("❌ {}", crate::git_commands::path_for_markdown(&e)));
                } else {
                    let branch = cfg.branch_or_default();
                    let ws = workspace.clone();
                    let br = branch.clone();
                    let exists = tokio::task::spawn_blocking(move || {
                        let local = crate::git_commands::git_output(
                            &ws,
                            &["rev-parse", "--verify", "-q", &br],
                        );
                        let remote = crate::git_commands::git_output(
                            &ws,
                            &["rev-parse", "--verify", "-q", &format!("origin/{br}")],
                        );
                        local.map(|o| o.status.success()).unwrap_or(false)
                            || remote.map(|o| o.status.success()).unwrap_or(false)
                    })
                    .await
                    .unwrap_or(false);
                    if exists {
                        lines.push(format!("✅ release 分支「{branch}」存在"));
                    } else {
                        lines.push(format!(
                            "⚠️ 未找到分支「{branch}」（本地与 origin 都没有，自动更新会失败）"
                        ));
                    }
                }
            }
        }
    }

    crate::wecom_log::write(
        "docgen",
        &format!(
            "test 工作区检查完成（{} ms）",
            started.elapsed().as_millis()
        ),
    );

    // 2) webhooks（企微 / 飞书 / 钉钉）；每个请求自带 15s 超时，这里再兜一层总超时。
    let webhook_result = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        crate::wecom_docgen::notify_all(&cfg, "✅ AI Workbench 连通测试：逆向文档通道可用。"),
    )
    .await;
    let (any_ok, errs) = match webhook_result {
        Ok(pair) => pair,
        Err(_) => {
            crate::wecom_log::write("docgen", "test webhook 超时（20s）");
            (
                false,
                vec!["webhook 超时（20s）：检查网络或密钥".to_string()],
            )
        }
    };
    crate::wecom_log::write(
        "docgen",
        &format!(
            "test webhook 完成（{} ms）：ok={any_ok} errs={}",
            started.elapsed().as_millis(),
            errs.len()
        ),
    );
    if errs.iter().any(|e| e.contains("未配置任何")) {
        lines.push("⚠️ 群 webhook 未配置（不会推送变动通知）".into());
    } else if errs.is_empty() && any_ok {
        lines.push("✅ 已配置的群 webhook 均可达（已发测试消息）".into());
    } else if any_ok {
        lines.push("✅ 部分群 webhook 可达（已发测试消息）".into());
        for e in errs {
            lines.push(format!("❌ webhook：{e}"));
        }
    } else {
        for e in errs {
            lines.push(format!("❌ webhook：{e}"));
        }
    }

    // 3) SkyWalking
    if sky.0.trim().is_empty() {
        lines.push("ℹ️ 未配置 SkyWalking（线上排障不启用）".into());
    } else {
        let offset = *runtime.skywalking_timezone.lock().await;
        let mut probe = serde_json::json!({ "keyword": "", "minutes": 5 });
        if let Some(offset) = offset {
            probe["timezone_offset_minutes"] = serde_json::json!(offset);
        }
        match tokio::time::timeout(
            std::time::Duration::from_secs(15),
            crate::wecom_skywalking::run(&sky.0, &sky.1, &probe),
        )
        .await
        {
            Ok(Ok(_)) => lines.push("✅ SkyWalking 可查（GraphQL 正常响应）".into()),
            Ok(Err(e)) => lines.push(format!("❌ SkyWalking 查询失败：{e}")),
            Err(_) => lines.push("❌ SkyWalking 查询超时（检查地址/网络）".into()),
        }
    }

    // 4) 更新引擎（与「回答设置」的引擎相互独立）
    if cfg.uses_dsh() {
        // 首次检测可能落到 `npm list -g`（慢）：放阻塞线程 + 超时，别拖住整条命令。
        let version = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            tokio::task::spawn_blocking(crate::dsh_commands::dsh_installed_version),
        )
        .await;
        match version {
            Ok(Ok(Some(v))) => lines.push(format!(
                "✅ 文档更新引擎：DeepSeek Harness v{v}（独立进程、编辑档，跑完即停；模型/思考强度在该页单独指定，留空沿用回答设置）"
            )),
            Ok(Ok(None)) => lines.push(
                "❌ 文档更新引擎选了 DeepSeek Harness，但本机没装 DSH（先到 Harness 页安装）"
                    .into(),
            ),
            Ok(Err(e)) => lines.push(format!("❌ 文档更新引擎检测失败：{e}")),
            Err(_) => lines.push("❌ 文档更新引擎检测超时（10s）：npm 无响应，稍后重试".into()),
        }
    } else {
        lines.push("✅ 文档更新引擎：天玑（模型广场 → 场景模型 aiHub）".into());
    }

    crate::wecom_log::write(
        "docgen",
        &format!(
            "test 完成（{} ms，{} 行结果）",
            started.elapsed().as_millis(),
            lines.len()
        ),
    );
    Ok(lines.join("\n"))
}

/// 「立即更新一次」逆向文档（设置页按钮）：手动触发一轮，便于验证配置。
/// 返回一句人类可读的结果摘要。
#[tauri::command]
pub async fn wecom_docgen_run_now(
    app: AppHandle,
    state: State<'_, WecomState>,
    bot_id: Option<String>,
) -> Result<String, String> {
    let runtime = match bot_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(id) => state
            .bot(id)
            .await
            .ok_or_else(|| format!("机器人 {id} 未配置"))?,
        None => state.first_bot().await.ok_or("请先配置企微通道")?,
    };
    let cfg = runtime.docgen.lock().await.clone();
    if cfg.workspace.trim().is_empty() {
        return Err(
            "请先在「逆向工程 → 内容来源 · 仓库与目录」里填写更新工作区（即逆向文档所在的 Git 仓库）".into(),
        );
    }
    let report = crate::wecom_docgen::run_update(&app, &cfg, Some(&runtime)).await?;
    if let Some(reason) = report.skipped_reason {
        return Ok(format!("已跳过：{reason}"));
    }
    if report.failed() {
        // 采集点没推进：同一批变更下一轮还会重跑
        return Err(format!(
            "{}（采集点未推进，下次仍会重跑这批变更）",
            report.error
        ));
    }
    let preview_tag = if report.preview {
        "（隔离预览，原工作区不变）"
    } else {
        ""
    };
    let mut body = format!(
        "已更新{preview_tag}：分支 {}，{} 个变更文件，群通知{}。\n{}",
        report.branch,
        report.changed_files.len(),
        if report.pushed {
            "已推送"
        } else if report.webhook_errors.is_empty() {
            "未推送（检查 webhook）"
        } else {
            "部分失败"
        },
        if report.updated_docs.is_empty() {
            "（无摘要）".to_string()
        } else {
            report.updated_docs
        }
    );
    if !report.quality.trim().is_empty() {
        body.push_str("\n\n质量自检：\n");
        body.push_str(report.quality.trim());
    }
    Ok(body)
}

/// 「逆向工程」页下发的配置（与 IM 机器人页的 apply 分开）。
///
/// 关键是**只写 `state.docgen`**：这条路径不碰企微通道，保存时不会重启长连接，
/// 也不会因为 IM 那一侧没填 bot 凭据就失败。两边都从同一份设置读值，
/// 收敛到同一个 `DocgenConfig`，所以谁先保存都不会互相覆盖成旧值。
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocgenApplyRequest {
    /// 文档更新自己的工作区（前端已把「留空跟随回答设置」解析成具体路径）。
    #[serde(default)]
    pub repo_path: String,
    #[serde(default)]
    pub doc_dir: String,
    #[serde(default)]
    pub release_branch: String,
    #[serde(default)]
    pub auto_update_enabled: bool,
    #[serde(default)]
    pub auto_update_time: String,
    #[serde(default)]
    pub cron: String,
    /// 可为 enc:v1: 密文或明文。
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default)]
    pub webhook_feishu: String,
    #[serde(default)]
    pub webhook_dingtalk: String,
    #[serde(default)]
    pub preview: bool,
    /// 全量建档：忽略采集点，从当前 HEAD 建初始文档。
    #[serde(default)]
    pub full_init: bool,
    #[serde(default)]
    pub quality_check: bool,
    /// 质检发现阻断项时停止提交与发布（默认开）。
    #[serde(default = "default_true")]
    pub quality_gate: bool,
    #[serde(default)]
    pub poll_release: bool,
    #[serde(default)]
    pub sync_sources: bool,
    #[serde(default = "default_lookback_days")]
    pub lookback_days: u32,
    #[serde(default)]
    pub repo_allowlist: Vec<String>,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub quality_prompt: String,
    /// 注入更新提示词的技能名（项目 / 全局技能目录）；空=不注入。
    #[serde(default)]
    pub doc_skill: String,
    /// 文档轮次是否启用 MCP 工具（默认关，无人值守场景需显式开启）。
    #[serde(default)]
    pub mcp_enabled: bool,
    /// 放开给文档轮次的 MCP 服务（服务级白名单，未列出的服务不会列工具）。
    #[serde(default)]
    pub mcp: Vec<crate::mcp::McpServerSpec>,
    /// 文档轮次是否放开只读 git / LSP 工具（默认开）。
    #[serde(default = "default_true")]
    pub git_tools: bool,
    /// `inherit` | `tianji` | `dsh`；`inherit` 跟随回话引擎。
    #[serde(default)]
    pub engine: String,
    /// 天玑档文档任务的独立模型快照（不依赖企微是否启用）。
    #[serde(default)]
    pub agent: Option<WecomAgentConfig>,
    /// 前端已把空值解析成「回答设置」里的 DSH 模型 / 思考强度。
    #[serde(default)]
    pub dsh_model: String,
    #[serde(default)]
    pub dsh_effort: String,
    #[serde(default = "default_true")]
    pub auto_commit: bool,
    #[serde(default)]
    pub auto_push: bool,
}

#[tauri::command]
pub async fn wecom_docgen_apply(
    state: State<'_, WecomState>,
    req: DocgenApplyRequest,
    bot_id: Option<String>,
) -> Result<(), String> {
    let decode = |raw: &str, label: &str| -> Result<String, String> {
        let t = raw.trim();
        if t.is_empty() {
            return Ok(String::new());
        }
        crate::secret_protect::unprotect_secret(t).map_err(|_| format!("{label}解密失败"))
    };
    let runtime = match bot_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(id) => state
            .bot(id)
            .await
            .ok_or_else(|| format!("机器人 {id} 未配置"))?,
        None => state.first_bot().await.ok_or("请先配置企微通道")?,
    };
    let channel_engine = runtime.orch.engine.lock().await.clone();
    // 工作区留空时不动已有的（前端已经解析过「跟随回答设置」，这里空只可能是都没配）。
    let workspace = {
        let raw = req.repo_path.trim();
        if raw.is_empty() {
            runtime.docgen.lock().await.workspace.clone()
        } else {
            raw.to_string()
        }
    };
    let docgen = crate::wecom_docgen::DocgenConfig {
        enabled: req.auto_update_enabled,
        time: req.auto_update_time.trim().to_string(),
        cron: req.cron.trim().to_string(),
        release_branch: req.release_branch.trim().to_string(),
        doc_dir: req.doc_dir.trim().to_string(),
        webhook_url: decode(&req.webhook_url, "企微 Webhook ")?,
        webhook_feishu: decode(&req.webhook_feishu, "飞书 Webhook ")?,
        webhook_dingtalk: decode(&req.webhook_dingtalk, "钉钉 Webhook ")?,
        auto_commit: req.auto_commit,
        auto_push: req.auto_push,
        preview_mode: req.preview,
        full_init: req.full_init,
        quality_check: req.quality_check,
        quality_gate: req.quality_gate,
        poll_release: req.poll_release,
        sync_sources: req.sync_sources,
        lookback_days: normalize_lookback_days(req.lookback_days),
        repo_allowlist: normalize_repo_allowlist(&req.repo_allowlist, &workspace),
        system_prompt: crate::wecom_docgen::normalize_prompt_template(&req.system_prompt),
        quality_prompt: crate::wecom_docgen::normalize_prompt_template(&req.quality_prompt),
        doc_skill: req.doc_skill.trim().to_string(),
        mcp_enabled: req.mcp_enabled,
        mcp_specs: if req.mcp_enabled {
            req.mcp
                .iter()
                .filter(|s| !s.name.trim().is_empty() && !s.command.trim().is_empty())
                .cloned()
                .collect()
        } else {
            Vec::new()
        },
        git_tools: req.git_tools,
        engine: normalize_docgen_engine(&req.engine, &channel_engine),
        tianji_agent: req.agent,
        workspace,
    };
    // 保存时就拦下「文档目录不在工作区内」的配置矛盾，别等调度跑到一半才失败。
    crate::wecom_docgen::validate_config_paths(&docgen.workspace, &docgen.doc_dir)?;
    // 文档更新那套 DSH 引擎也在这里对齐（模型/思考强度留空表示沿用，前端已解析）。
    if docgen.uses_dsh() && !docgen.workspace.trim().is_empty() {
        let _ = runtime
            .docgen_dsh
            .configure(
                crate::wecom_dsh::Tier::Workspace,
                docgen.workspace.clone(),
                req.dsh_model.trim().to_string(),
                req.dsh_effort.trim().to_string(),
            )
            .await;
        // MCP 默认关；开启时只下发用户勾选的服务（服务级白名单，fail-closed）。
        // 只读 git 是内置能力（受 git_tools 控制），不占用户白名单。
        runtime
            .docgen_dsh
            .set_docgen_mcp(
                &docgen.workspace,
                docgen.git_tools,
                if docgen.mcp_enabled {
                    docgen.mcp_specs.clone()
                } else {
                    Vec::new()
                },
            )
            .await?;
    }
    *runtime.docgen.lock().await = docgen;
    crate::wecom_log::write("docgen", "config applied from reverse-doc page");
    Ok(())
}

/// 停止当前文档任务；运行中的下一阶段会返回失败，已写入的文档改动留在工作区。
#[tauri::command]
pub async fn wecom_docgen_cancel() -> Result<(), String> {
    if crate::wecom_docgen::is_running() {
        crate::wecom_docgen::cancel_running();
        Ok(())
    } else {
        Err("当前没有文档任务在运行".into())
    }
}

/// 最近 30 条逆向文档更新历史（新 → 旧）。
#[tauri::command]
pub async fn wecom_docgen_history() -> Result<Vec<crate::wecom_docgen::DocgenHistoryItem>, String> {
    Ok(crate::wecom_docgen::list_history())
}

/// 最近一次文档更新进度快照（页面重新挂载时恢复进度卡用）。
#[tauri::command]
pub async fn wecom_docgen_progress(
    app: AppHandle,
) -> Result<crate::wecom_docgen::DocgenProgressSnapshot, String> {
    Ok(crate::wecom_docgen::progress_snapshot(&app).await)
}

/// 重置采集点：`repos` 为空 = 全部仓；否则只清这几个（按规范化路径匹配）。
/// 清完顺带清轮询去重，下次运行 / 下一次 tick 会从回溯窗口重新采集。
#[tauri::command]
pub async fn wecom_docgen_reset_cursor(repos: Option<Vec<String>>) -> Result<String, String> {
    if crate::wecom_docgen::is_running() {
        return Err("文档任务运行中，不能重置采集点".into());
    }
    let removed = crate::wecom_docgen::reset_cursors(repos.as_deref())?;
    // 连进度卡一起清掉：否则页面重新挂载时会把上一轮（重置前）的「已跳过」补回来。
    crate::wecom_docgen::clear_last_progress();
    if removed == 0 {
        let known = crate::wecom_docgen::cursor_repos();
        if known.is_empty() {
            return Ok(
                "当前没有任何采集点：下次运行会直接按「回溯天数」窗口重新采集，不需要重置".into(),
            );
        }
        let shown: Vec<String> = known
            .iter()
            .take(5)
            .map(|p| crate::git_commands::path_for_markdown(p))
            .collect();
        return Ok(format!(
            "没有匹配到这些仓的采集点（后端记的是：{}{}）。先确认工作区 / 白名单是否改过，改完会随保存下发",
            shown.join("、"),
            if known.len() > shown.len() { " 等" } else { "" }
        ));
    }
    Ok(format!(
        "已重置 {removed} 个仓的采集点；下次运行会从「回溯天数」窗口重新采集这些仓的变更"
    ))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomPairingView {
    pub userid: String,
    pub code: String,
    pub created_ms: u64,
    /// 发起该配对请求的机器人（按 bot_id）；空串 = 未能确定（旧数据 / 未启用实例）。
    /// 设置页左栏与「访问策略」摘要按机器人统计待审批数量。
    #[serde(default)]
    pub bot_id: String,
}

#[tauri::command]
pub async fn wecom_channel_status(
    app: AppHandle,
    state: State<'_, WecomState>,
) -> Result<WecomStatus, String> {
    let bots = state.bots_snapshot().await;
    let online: Vec<_> = {
        let mut out = Vec::new();
        for b in &bots {
            if b.applied.lock().await.is_some() {
                let (s, _) = b.sock.status().await;
                if s == "connected" || s == "connecting" {
                    out.push(b.clone());
                }
            }
        }
        out
    };
    let mut bots_total = 0usize;
    let mut bot_ids: Vec<String> = Vec::new();
    for b in &bots {
        if let Some(creds) = b.applied.lock().await.as_ref() {
            bots_total += 1;
            bot_ids.push(creds.bot_id.clone());
        }
    }
    let bots_online = online.len();
    let primary = online.first().or(bots.first());
    let (s, mut detail) = if let Some(b) = primary {
        b.sock.status().await
    } else {
        ("stopped".into(), "未启用任何机器人".into())
    };
    if bots_total > 1 {
        detail = format!("{detail}（在线 {bots_online}/{bots_total}）");
    }
    let (last_error, connected_ms) = if let Some(b) = primary {
        b.sock.detail().await
    } else {
        (String::new(), None)
    };
    let enabled = bots_total > 0;
    let engine = if let Some(b) = primary {
        b.orch.engine.lock().await.clone()
    } else {
        "tianji".into()
    };
    let dsh = if let Some(b) = primary {
        b.dsh.status().await
    } else {
        DshEngine::new().status().await
    };
    let mut active_jobs = 0usize;
    let mut waiting_jobs = 0usize;
    let mut max_jobs = 0usize;
    let mut bot_statuses: Vec<WecomBotRuntimeStatus> = Vec::new();
    for b in &bots {
        // 单机值与聚合值同轮采集：设置页左栏显示每台机器人自己的占用，
        // 顶层字段仍是全通道聚合（其它消费者与事件 payload 不受影响）。
        let bot_active = b.orch.admission.active();
        let bot_waiting = b.orch.admission.waiting();
        let bot_limit = b.orch.admission.limit();
        active_jobs += bot_active;
        waiting_jobs += bot_waiting;
        max_jobs = max_jobs.max(bot_limit);
        let enabled_bot = b.applied.lock().await.is_some();
        let bot_id = b
            .applied
            .lock()
            .await
            .as_ref()
            .map(|c| c.bot_id.clone())
            .unwrap_or_default();
        let (st, det) = b.sock.status().await;
        let (err, cms) = b.sock.detail().await;
        let eng = b.orch.engine.lock().await.clone();
        let name = b.orch.bot_display_name.lock().await.clone();
        let bot_dsh = b.dsh.status().await;
        bot_statuses.push(WecomBotRuntimeStatus {
            bot_id,
            display_name: name,
            state: st,
            detail: det,
            enabled: enabled_bot,
            engine: eng,
            connected_ms: cms,
            last_error: err,
            dsh: Some(bot_dsh),
            active_jobs: bot_active,
            waiting_jobs: bot_waiting,
            max_jobs: bot_limit,
            shared_tasks: 0,
        });
    }
    // 共享任务（按 bot_id 落库）逐台统计后回填，总量同时保留在顶层。
    let db = app.state::<crate::DbState>().conn.clone();
    let shared_by_bot = tokio::task::spawn_blocking(move || {
        let c = db.lock().map_err(|_| "task db lock".to_string())?;
        let ts = chrono::Utc::now().timestamp_millis();
        let mut out: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for id in &bot_ids {
            let count = crate::wecom_tasks::active_count(&c, id, ts)?;
            out.insert(id.clone(), count);
        }
        Ok::<std::collections::HashMap<String, usize>, String>(out)
    })
    .await
    .map_err(|e| e.to_string())??;
    let mut shared_tasks = 0usize;
    for st in &mut bot_statuses {
        let count = shared_by_bot.get(&st.bot_id).copied().unwrap_or(0);
        st.shared_tasks = count;
        shared_tasks += count;
    }
    Ok(WecomStatus {
        state: s,
        detail,
        enabled,
        engine,
        dsh,
        last_error,
        connected_ms,
        process_id: std::process::id(),
        build_label: format!(
            "{}-{} / report-v2-readable-concurrency32",
            env!("CARGO_PKG_VERSION"),
            if cfg!(debug_assertions) {
                "dev"
            } else {
                "release"
            }
        ),
        last_investigation: crate::wecom_investigation::last_diagnostic(),
        last_performance: crate::wecom_performance::latest(),
        last_cross_query: crate::wecom_cross_query::last_diagnostic(),
        active_jobs,
        waiting_jobs,
        max_jobs,
        shared_tasks,
        bots_online,
        bots_total,
        bots: bot_statuses,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomApplyBotsRequest {
    #[serde(default)]
    pub bots: Vec<WecomApplyRequest>,
}

#[tauri::command]
pub async fn wecom_channel_apply(
    app: AppHandle,
    state: State<'_, WecomState>,
    bots: Option<Vec<WecomApplyRequest>>,
    req: Option<WecomApplyRequest>,
) -> Result<WecomStatus, String> {
    crate::im_runtime::reject_migrated_legacy_apply(&app)?;
    let _apply = state.apply_lock.lock().await;
    let mut requests: Vec<WecomApplyRequest> = bots.unwrap_or_default();
    if requests.is_empty() {
        if let Some(r) = req {
            requests.push(r);
        }
    }
    if requests.is_empty() {
        return Err("请提供 bots 配置".into());
    }
    let enabled_ids: std::collections::HashSet<String> = requests
        .iter()
        .filter(|r| r.enabled)
        .map(|r| r.bot_id.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let to_stop: Vec<String> = state
        .bots
        .lock()
        .await
        .keys()
        .filter(|id| {
            !enabled_ids.contains(*id)
                && !id.starts_with("im-weixin-")
                && !id.starts_with("im-task-")
        })
        .cloned()
        .collect();
    for id in to_stop {
        if let Some(rt) = state.bot(&id).await {
            retire_channel(&state, &rt, "apply", "bot_removed", &[]).await;
            rt.dsh.stop().await;
            rt.docgen_dsh.stop().await;
            *rt.applied.lock().await = None;
        }
        state.bots.lock().await.remove(&id);
    }
    for raw in requests {
        apply_one_bot(&app, &state, raw).await?;
    }
    let st = wecom_channel_status(app.clone(), app.state::<WecomState>()).await?;
    emit_status(&app, &st);
    Ok(st)
}

async fn apply_one_bot(
    app: &AppHandle,
    state: &WecomState,
    raw_req: WecomApplyRequest,
) -> Result<(), String> {
    apply_bot_runtime(app, state, raw_req, None)
        .await
        .map(|_| ())
}

/// Shared configuration path. Virtual transports use a namespaced bot identity
/// and never open a WeCom WebSocket or acquire a real bot lease.
pub(crate) async fn apply_bot_runtime(
    app: &AppHandle,
    state: &WecomState,
    raw_req: WecomApplyRequest,
    virtual_sender: Option<crate::wecom_ws::VirtualSender>,
) -> Result<Arc<BotRuntime>, String> {
    apply_bot_runtime_with_capabilities(app, state, raw_req, virtual_sender, false).await
}

pub(crate) async fn apply_bot_runtime_with_capabilities(
    app: &AppHandle,
    state: &WecomState,
    raw_req: WecomApplyRequest,
    virtual_sender: Option<crate::wecom_ws::VirtualSender>,
    virtual_media: bool,
) -> Result<Arc<BotRuntime>, String> {
    let req = crate::wecom_channel_config::normalize_request(
        raw_req,
        crate::secret_protect::unprotect_secret,
    )?;
    let bot_id = req.bot_id.trim().to_string();
    let runtime = {
        let mut map = state.bots.lock().await;
        map.entry(bot_id.clone())
            .or_insert_with(|| Arc::new(BotRuntime::new(&bot_id)))
            .clone()
    };
    let mut effective = crate::wecom_channel_config::snapshot(&req);
    // Pairing is also changed by live chat/admin commands. Compare the effective
    // union, not a delayed frontend mirror; preserve the existing additive merge.
    let paired = runtime.orch.policy.lock().await.paired_users.clone();
    let mut previous = runtime.effective_config.lock().await.clone();
    if let Some(previous) = previous.as_mut() {
        previous.set_paired_users(&paired);
    }
    let mut merged_paired = paired;
    merged_paired.extend(req.paired_users.iter().cloned());
    effective.set_paired_users(&merged_paired);
    let delta = effective.delta(previous.as_ref());
    if req
        .skywalking_timezone_offset_minutes
        .is_some_and(|v| !(-720..=840).contains(&v))
    {
        return Err("OAP时区偏移须在UTC-12至UTC+14之间".into());
    }
    // normalize_request decoded secrets before comparison; never hash DPAPI ciphertext.
    let secret = req.bot_secret.clone();
    let corp_secret = req.corp_secret.clone();

    // Validate before touching the running channel. Disabled requests do not require credentials.
    let requested_engine = normalize_engine(&req.engine);
    let requested_workspace = if req.workspace.trim().is_empty() {
        req.agent.as_ref().map(|a| a.repo_path.trim()).unwrap_or("")
    } else {
        req.workspace.trim()
    };
    if req.enabled {
        if req.bot_id.trim().is_empty() || secret.is_empty() {
            return Err("请填写 Bot ID 与 Secret".into());
        }
        if requested_engine == "dsh" {
            if requested_workspace.is_empty()
                || !std::path::Path::new(requested_workspace).is_absolute()
            {
                return Err("DSH 工作区必须是非空绝对路径".into());
            }
            if !std::path::Path::new(requested_workspace).is_dir() {
                return Err("DSH 工作区目录不存在".into());
            }
            if crate::dsh_commands::dsh_installed_version().is_none() {
                return Err("未检测到 DeepSeek Harness：请先安装后启用 DSH 引擎".into());
            }
        } else if requested_engine == "codex" {
            crate::im_codex::check_installation()?;
            crate::im_codex_files::ReadTools::new(requested_workspace, &req.doc_dir)?;
        } else if req.agent.is_none() {
            return Err("请先配置天玑模型，再启用企微通道".into());
        }
    }
    if delta.changed.is_empty() {
        record_transition(&runtime, "apply", "noop", &delta.changed);
        return Ok(runtime);
    }
    if delta.retire {
        retire_channel(state, &runtime, "apply", "channel_changed", &delta.changed).await;
    } else {
        record_transition(&runtime, "apply", "hot_update", &delta.changed);
    }
    let _lifecycle = runtime.orch.dsh_lifecycle.lock().await;

    // 更新策略与 agent 配置
    {
        let mut policy = runtime.orch.policy.lock().await;
        policy.dm_policy = DmPolicy::parse(&req.dm_policy);
        policy.group_policy = GroupPolicy::parse(&req.group_policy);
        policy.require_mention = req.require_mention;
        policy.allow_users = req
            .allow_users
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        policy.allow_groups = req
            .allow_groups
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        // 合并前端持久化的已配对用户（不丢内存里尚未同步的）
        for u in req.paired_users {
            let u = u.trim().to_string();
            if !u.is_empty() && !policy.paired_users.iter().any(|x| x == &u) {
                policy.paired_users.push(u);
            }
        }
    }
    {
        *runtime.orch.bot_display_name.lock().await = req.bot_display_name.trim().to_string();
    }
    // Already normalized once, including the 2000 Unicode-character budget.
    *runtime.orch.self_intro.lock().await = req.self_intro.clone();
    *runtime.orch.skill_block.lock().await = req.skill_block.clone();
    // 引擎与档位在 agent 被 move 之前取出来：DSH 档不需要天玑的模型快照。
    let engine = normalize_engine(&req.engine);
    let tier = if req.permission.trim().is_empty() {
        req.agent
            .as_ref()
            .map(|a| a.permission.clone())
            .unwrap_or_default()
    } else {
        req.permission.clone()
    };
    let workspace = if req.workspace.trim().is_empty() {
        req.agent
            .as_ref()
            .map(|a| a.repo_path.clone())
            .unwrap_or_default()
    } else {
        req.workspace.trim().to_string()
    };
    // 文档自动更新有独立的工作区（与「回答设置」的工作区隔离）：留空才回落共享值。
    // 两个工作区各跑各的仓，改一边不会把另一边指向别处。
    let docgen_workspace = {
        let raw = req.docgen_repo_path.trim();
        if raw.is_empty() {
            workspace.clone()
        } else {
            raw.to_string()
        }
    };
    // DSH 档随会话下发的 MCP 服务：从 agent 配置里取（总开关关掉则不带）。
    let dsh_mcp = effective_mcp(req.mcp, req.mcp_enabled, req.agent.as_ref());
    *runtime.orch.agent.lock().await = req.agent;
    *runtime.orch.codex.lock().await = crate::wecom_orchestrator::CodexConfig {
        workspace: workspace.clone(),
        doc_dir: req.doc_dir.clone(),
        model: req.codex_model.clone(),
        effort: req.codex_effort.clone(),
        profile_id: req.codex_profile_id.clone(),
        profile_revision: req.codex_profile_revision,
        binding_revision: req.codex_binding_revision,
        plan_first: req.codex_plan_first,
        subagents: req.codex_subagents,
        resource_warnings: req.codex_resource_warnings.clone(),
        permission: req.permission.clone(),
        skill_block: req.skill_block.clone(),
        mcp: dsh_mcp.clone(),
        web_allow: req.web_allow.clone(),
        web_tier: req.web_tier.clone(),
        web_search_provider: req.web_search_provider.clone(),
        web_search_key: req.web_search_key.clone(),
        skywalking_bound: !req.skywalking_addr.trim().is_empty(),
        business_bound: !req.corp_id.trim().is_empty() && !req.corp_secret.trim().is_empty(),
    };
    *runtime.orch.engine.lock().await = engine.clone();
    // 全局并发上限（0/越界在 set_max_jobs 内回落默认）。
    runtime.orch.set_max_jobs(req.max_jobs);

    // Changing query namespace invalidates short-lived investigation cursors,
    // including switching back. Tianji must not compare its path to stale DSH state.
    if delta
        .changed
        .iter()
        .any(|field| matches!(*field, "skywalking" | "botId" | "workspace"))
    {
        crate::wecom_investigation::clear_contexts();
    }
    // SkyWalking 排障地址（空 = 问答时不下发 skywalking 工具）。
    *runtime.skywalking.lock().await = (
        req.skywalking_addr.trim().to_string(),
        req.skywalking_header.trim().to_string(),
    );

    *runtime.skywalking_timezone.lock().await = req.skywalking_timezone_offset_minutes;

    // 问答模式写进 orchestrator 的 agent 配置副本里（供 run_agent_and_stream 读）。
    {
        let mut g = runtime.orch.answer_mode.lock().await;
        *g = normalize_answer_mode(&req.answer_mode);
    }
    {
        let d = req.doc_dir.trim();
        *runtime.orch.doc_dir.lock().await = if d.is_empty() {
            "doc".into()
        } else {
            d.to_string()
        };
    }
    {
        let clip =
            |s: &str| -> String { s.chars().take(2000).collect::<String>().trim().to_string() };
        let dm_text = clip(&req.enhance_dm);
        let group_text = clip(&req.enhance_group);
        *runtime.orch.enhance_dm_enabled.lock().await = req.enhance_dm_enabled;
        *runtime.orch.enhance_group_enabled.lock().await = req.enhance_group_enabled;
        *runtime.orch.enhance_dm.lock().await = dm_text.clone();
        *runtime.orch.enhance_group.lock().await = group_text.clone();
        crate::wecom_log::write(
            "enhance",
            &format!(
                "applied dm_enabled={} group_enabled={} dm_chars={} group_chars={}",
                req.enhance_dm_enabled,
                req.enhance_group_enabled,
                dm_text.chars().count(),
                group_text.chars().count()
            ),
        );
    }

    // Webhooks were decoded during validation, before any retirement/mutation.
    // 技能与 MCP 只在「逆向工程」页配置，IM 机器人页保存时不带这两个字段 → 保留原值，
    // 避免从 IM 页点保存把逆向工程的技能/MCP 白名单悄悄清空。
    let prev_docgen = runtime.docgen.lock().await.clone();
    *runtime.docgen.lock().await = crate::wecom_docgen::DocgenConfig {
        enabled: req.auto_update_enabled && engine != "codex",
        time: req.auto_update_time.trim().to_string(),
        cron: req.docgen_cron.trim().to_string(),
        release_branch: req.release_branch.trim().to_string(),
        workspace: docgen_workspace.clone(),
        doc_dir: {
            let d = req.docgen_doc_dir.trim();
            if d.is_empty() {
                req.doc_dir.trim().to_string()
            } else {
                d.to_string()
            }
        },
        webhook_url: req.webhook_url,
        webhook_feishu: req.webhook_feishu,
        webhook_dingtalk: req.webhook_dingtalk,
        auto_commit: req.auto_commit,
        quality_gate: req.docgen_quality_gate,
        auto_push: req.auto_push,
        preview_mode: req.docgen_preview,
        full_init: req.docgen_full_init,
        quality_check: req.docgen_quality_check,
        poll_release: req.docgen_poll_release && engine != "codex",
        sync_sources: req.docgen_sync_sources,
        lookback_days: normalize_lookback_days(req.docgen_lookback_days),
        repo_allowlist: normalize_repo_allowlist(&req.docgen_repo_allowlist, &docgen_workspace),
        system_prompt: crate::wecom_docgen::normalize_prompt_template(&req.docgen_system_prompt),
        quality_prompt: crate::wecom_docgen::normalize_prompt_template(&req.docgen_quality_prompt),
        doc_skill: prev_docgen.doc_skill.clone(),
        mcp_enabled: prev_docgen.mcp_enabled,
        mcp_specs: prev_docgen.mcp_specs.clone(),
        git_tools: prev_docgen.git_tools,
        engine: normalize_docgen_engine(&req.docgen_engine, &engine),
        tianji_agent: req.docgen_agent,
    };

    // 文档更新用的 DSH 引擎与通道引擎分开：固定编辑档（要写文档）。模型/思考强度可以
    // 单独指定，留空才沿用「回答设置」里的 DSH 选择。这样定时任务既不会被问答的只读档
    // 卡住，也不会反过来抬高问答权限，两边的会话文件也各写各的。
    let docgen_dsh_model = {
        let v = req.docgen_dsh_model.trim();
        if v.is_empty() {
            req.dsh_model.trim().to_string()
        } else {
            v.to_string()
        }
    };
    let docgen_dsh_effort = {
        let v = req.docgen_dsh_effort.trim();
        if v.is_empty() {
            req.dsh_effort.trim().to_string()
        } else {
            v.to_string()
        }
    };
    let _ = runtime
        .docgen_dsh
        .configure(
            crate::wecom_dsh::Tier::Workspace,
            docgen_workspace.clone(),
            docgen_dsh_model,
            docgen_dsh_effort,
        )
        .await;
    // MCP 沿用「逆向工程」页配置的白名单（默认关 = 空）+ 内置只读 git。
    runtime
        .docgen_dsh
        .set_docgen_mcp(
            &docgen_workspace,
            prev_docgen.git_tools,
            if prev_docgen.mcp_enabled {
                prev_docgen.mcp_specs.clone()
            } else {
                Vec::new()
            },
        )
        .await?;

    if !req.enabled {
        if delta.retire {
            runtime.dsh.stop().await;
            runtime.docgen_dsh.stop().await;
        }
        *runtime.applied.lock().await = None;
        *runtime.api_token.lock().await = None;
        *runtime.effective_config.lock().await = Some(effective);
        return Ok(Arc::clone(&runtime));
    }

    if engine == "dsh" {
        // All synchronous validation happened before retiring the previous generation.
        let _changed = runtime
            .dsh
            .configure(
                Tier::parse(&tier),
                workspace.clone(),
                req.dsh_model.trim().to_string(),
                req.dsh_effort.trim().to_string(),
            )
            .await;
        // MCP 服务随会话下发（ACP mcpServers）；总开关关掉时 dsh_mcp 为空。
        // 内置 SkyWalking MCP：OAP 已配置时把日志/调用链/metrics 查询作为工具下发给
        // DSH（替代旧的 WECOM_LOG_QUERY 标记行回灌协议）；脚本/配置写入失败只记日志。
        let mut specs = dsh_mcp;
        match crate::wecom_dsh::ensure_skywalking_mcp_spec(
            &req.skywalking_addr,
            &req.skywalking_header,
            req.skywalking_timezone_offset_minutes,
        ) {
            Ok(Some(spec)) => specs.push(spec),
            Ok(None) => {}
            Err(e) => {
                crate::wecom_log::write("dsh", &format!("msgid=apply skywalking mcp 未下发：{e}"))
            }
        }
        match crate::wecom_dsh::ensure_business_mcp_spec(&req.corp_id, &req.corp_secret, &tier) {
            Ok(Some(spec)) => specs.push(spec),
            Ok(None) => {}
            Err(error) => {
                crate::wecom_log::write("dsh", &format!("msgid=apply 企微业务 MCP 未下发：{error}"))
            }
        }
        runtime.dsh.set_mcp(specs).await;
        // configure/set_mcp retire only tier/workspace/MCP changes; model/effort
        // clear selection caches for later turns without cancelling active work.
    } else {
        // Retire DSH while holding the lifecycle gate, before accepting Tianji work.
        runtime.dsh.stop().await;
    }

    let corp_id = req.corp_id.trim().to_string();
    let creds = AppliedCreds {
        bot_id: bot_id.clone(),
        secret: secret.clone(),
        corp_id: if corp_id.is_empty() {
            None
        } else {
            Some(corp_id)
        },
        corp_secret: if corp_secret.is_empty() {
            None
        } else {
            Some(corp_secret)
        },
    };
    let corp_changed = runtime
        .applied
        .lock()
        .await
        .as_ref()
        .map(|old| (&old.corp_id, &old.corp_secret) != (&creds.corp_id, &creds.corp_secret))
        .unwrap_or(true);
    if corp_changed {
        *runtime.api_token.lock().await = None;
    }
    // Hot updates preserve the socket, active turns, approvals and generation.
    if delta.retire {
        if let Some(sender) = virtual_sender {
            runtime.sock.start_virtual_with_media(sender, virtual_media).await;
            runtime.orch.resume_ingress();
        } else {
            start_channel(app, &runtime, &creds).await?;
        }
    }
    *runtime.applied.lock().await = Some(creds);
    if engine == "dsh" {
        kick_dsh(app, &runtime);
    }

    *runtime.effective_config.lock().await = Some(effective);
    Ok(Arc::clone(&runtime))
}

fn record_transition(runtime: &BotRuntime, source: &str, status: &str, changed: &[&str]) {
    crate::wecom_diagnostics::record(
        "wecom-channel",
        "channel_transition",
        status,
        None,
        None,
        serde_json::json!({"source": source,
            "channelGeneration": runtime.orch.current_generation(),
            "changedFields": changed, "changedCount": changed.len()}),
    );
}

/// Caller holds apply_lock. Finish on the old socket before closing transport.
pub(crate) async fn retire_channel(
    state: &WecomState,
    runtime: &Arc<BotRuntime>,
    source: &str,
    reason: &str,
    changed: &[&str],
) {
    runtime.orch.retire(reason).await;
    record_transition(runtime, source, "retired", changed);
    runtime.sock.stop().await;
    let bot_id = runtime
        .applied
        .lock()
        .await
        .as_ref()
        .map(|c| c.bot_id.clone())
        .unwrap_or_default();
    state
        .pending_approvals
        .lock()
        .await
        .retain(|_, p| p.owner.bot != bot_id);
}

pub(crate) async fn start_channel(
    app: &AppHandle,
    runtime: &Arc<BotRuntime>,
    creds: &AppliedCreds,
) -> Result<(), String> {
    let orch = Arc::clone(&runtime.orch);
    let app_msg = app.clone();
    let scoped_bot = creds.bot_id.clone();
    let on_msg = Arc::new(move |mut msg: crate::wecom_proto::MsgCallback| {
        use sha2::{Digest, Sha256};
        let tuple = serde_json::to_vec(&(&scoped_bot, &msg.msgid)).expect("message identity");
        msg.msgid = format!("wecom-msg-{:x}", Sha256::digest(tuple));
        orch.handle_msg(app_msg.clone(), msg)
    });
    let orch = Arc::clone(&runtime.orch);
    let app_ev = app.clone();
    let on_event = Arc::new(move |ev| orch.handle_event(app_ev.clone(), ev));
    // Publish credentials before callbacks can consume business API credentials.
    *runtime.applied.lock().await = Some(creds.clone());
    runtime.orch.resume_ingress();
    if let Err(error) = runtime
        .sock
        .start(
            app.clone(),
            creds.bot_id.clone(),
            creds.secret.clone(),
            on_msg,
            on_event,
        )
        .await
    {
        *runtime.applied.lock().await = None;
        *runtime.effective_config.lock().await = None; // retry must not become a no-op
        *runtime.api_token.lock().await = None;
        return Err(error);
    }
    Ok(())
}

/// Idempotent background startup only. Destructive retirement must finish before ingress reopens.
pub(crate) fn kick_dsh(app: &AppHandle, runtime: &Arc<BotRuntime>) {
    let dsh = Arc::clone(&runtime.dsh);
    let orch = Arc::clone(&runtime.orch);
    let generation = orch.current_generation();
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let _lifecycle = orch.dsh_lifecycle.lock().await;
        if orch.current_generation() != generation {
            return;
        }
        let result = dsh.ensure_ready().await;
        if let Err(e) = result {
            eprintln!("[wecom] DSH 引擎启动失败：{e}");
        }
        let st = wecom_channel_status(app_handle.clone(), app_handle.state::<WecomState>()).await;
        if let Ok(st) = st {
            emit_status(&app_handle, &st);
        }
    });
}

#[tauri::command]
pub async fn wecom_channel_restart(
    app: AppHandle,
    state: State<'_, WecomState>,
) -> Result<WecomStatus, String> {
    let _apply = state.apply_lock.lock().await;
    let bots = state.bots_snapshot().await;
    let mut any = false;
    for runtime in bots {
        if runtime.sock.is_virtual() {
            continue;
        }
        let creds = match runtime.applied.lock().await.clone() {
            Some(c) => c,
            None => continue,
        };
        any = true;
        retire_channel(&state, &runtime, "restart", "channel_restart", &[]).await;
        let engine = runtime.orch.engine.lock().await.clone();
        if engine == "dsh" {
            let _lifecycle = runtime.orch.dsh_lifecycle.lock().await;
            runtime.dsh.stop().await;
        }
        start_channel(&app, &runtime, &creds).await?;
        if engine == "dsh" {
            kick_dsh(&app, &runtime);
        }
        *runtime.applied.lock().await = Some(creds);
    }
    if !any {
        return Err("通道未启用".into());
    }
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let st = wecom_channel_status(app.clone(), app.state::<WecomState>()).await?;
    emit_status(&app, &st);
    Ok(st)
}
#[tauri::command]
pub async fn wecom_pairing_list(
    state: State<'_, WecomState>,
) -> Result<Vec<WecomPairingView>, String> {
    let mut out = Vec::new();
    for b in state.bots_snapshot().await {
        let bot_id = b
            .applied
            .lock()
            .await
            .as_ref()
            .map(|c| c.bot_id.clone())
            .unwrap_or_default();
        let mut policy = b.orch.policy.lock().await;
        policy.prune_pending();
        out.extend(policy.pending.iter().map(|p| WecomPairingView {
            userid: p.userid.clone(),
            code: p.code.clone(),
            created_ms: p.created_ms,
            bot_id: bot_id.clone(),
        }));
    }
    Ok(out)
}

#[tauri::command]
pub async fn wecom_pairing_approve(
    state: State<'_, WecomState>,
    code: String,
) -> Result<String, String> {
    for b in state.bots_snapshot().await {
        let mut policy = b.orch.policy.lock().await;
        if let Ok(msg) = policy.approve_pair(&code) {
            return Ok(msg);
        }
    }
    Err("未找到该配对码".into())
}

#[tauri::command]
pub async fn wecom_pairing_revoke(
    state: State<'_, WecomState>,
    userid: String,
) -> Result<(), String> {
    for b in state.bots_snapshot().await {
        let mut policy = b.orch.policy.lock().await;
        policy.revoke_user(userid.trim());
    }
    Ok(())
}

#[tauri::command]
pub async fn wecom_paired_users(state: State<'_, WecomState>) -> Result<Vec<String>, String> {
    let mut seen = std::collections::BTreeSet::new();
    for b in state.bots_snapshot().await {
        let policy = b.orch.policy.lock().await;
        for u in &policy.paired_users {
            seen.insert(u.clone());
        }
    }
    Ok(seen.into_iter().collect())
}

#[tauri::command]
pub fn wecom_protect_secret(plain: String) -> Result<String, String> {
    crate::secret_protect::protect_secret(&plain)
}

#[tauri::command]
pub fn wecom_reveal_secret(stored: String) -> Result<String, String> {
    crate::secret_protect::unprotect_secret(stored.trim())
}

/// 读通道排障日志最后 N 行（设置页「通道日志」折叠区）。N 缺省 200，封顶 2000。
#[tauri::command]
pub fn wecom_log_tail(lines: Option<usize>) -> Result<String, String> {
    let n = lines.unwrap_or(200).clamp(1, 2000);
    crate::wecom_log::tail_checked(n)
}

/// 读最近若干条企微会话旁证（设置页「会话日志」折叠区）。
/// 不传 key 则汇总所有会话文件；按时间倒序，最多 `limit`（缺省 30，封顶 200）条。
#[tauri::command]
pub fn wecom_session_recent(
    key: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<crate::wecom_session::SessionLogEntry>, String> {
    let n = limit.unwrap_or(30).clamp(1, 200);
    Ok(crate::wecom_session::recent_entries(key.as_deref(), n))
}

fn emit_status(app: &AppHandle, st: &WecomStatus) {
    let _ = app.emit("wecom-channel-status", st);
}

/// setup 时挂上 State；真正连线等前端 apply。
pub fn init_state() -> WecomState {
    WecomState::new()
}

// silence unused import in some builds
#[allow(dead_code)]
fn _touch_policy(_: &PolicyState, _: &PendingPair) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn server(name: &str) -> crate::mcp::McpServerSpec {
        crate::mcp::McpServerSpec {
            name: name.into(),
            command: "fixture-command".into(),
            args: "--fixture".into(),
        }
    }

    #[tokio::test]
    async fn request_resources_never_fall_back_to_unrelated_bot() {
        let state = WecomState::new();
        let a = Arc::new(BotRuntime::new("a"));
        let b = Arc::new(BotRuntime::new("b"));
        *a.applied.lock().await = Some(AppliedCreds {
            bot_id: "a".into(),
            secret: "fixture".into(),
            corp_id: None,
            corp_secret: None,
        });
        state.bots.lock().await.insert("a".into(), a.clone());
        state.bots.lock().await.insert("b".into(), b.clone());
        assert!(state.first_bot().await.is_some());
        assert!(state.resolve_bot_for_request("unbound").await.is_none());
        state.approval_owners.lock().await.insert(
            "request-b".into(),
            ApprovalOwner {
                bot: "b".into(),
                chat: "dm".into(),
                user: "u".into(),
                session: "s".into(),
            },
        );
        assert!(Arc::ptr_eq(
            &state.resolve_bot_for_request("request-b").await.unwrap(),
            &b
        ));
        state.bots.lock().await.remove("b");
        assert!(state.resolve_bot_for_request("request-b").await.is_none());
    }

    fn legacy(enabled: bool) -> WecomAgentConfig {
        serde_json::from_value(json!({
            "config": {
                "name": "fixture", "provider": "fixture", "apiKey": "",
                "baseUrl": "", "model": "fixture", "temperature": 0.0,
                "maxTokens": 100, "isDefault": false
            },
            "mcpEnabled": enabled,
            "mcp": [{"name": "legacy", "command": "fixture-command", "args": "--fixture"}]
        }))
        .unwrap()
    }

    #[test]
    fn explicit_mcp_works_without_tianji_model_and_switch_can_disable_it() {
        let active = effective_mcp(Some(vec![server("independent")]), Some(true), None);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].name, "independent");
        assert_eq!(active[0].args, "--fixture");
        assert!(effective_mcp(Some(vec![server("independent")]), Some(false), None).is_empty());
        assert_eq!(
            effective_mcp(Some(vec![server("independent")]), None, None).len(),
            1
        );
    }

    #[test]
    fn missing_fields_fall_back_but_explicit_empty_does_not_restore_legacy() {
        let old = legacy(true);
        assert_eq!(effective_mcp(None, None, Some(&old))[0].name, "legacy");
        assert!(effective_mcp(Some(Vec::new()), None, Some(&old)).is_empty());
        assert!(effective_mcp(None, Some(false), Some(&old)).is_empty());
        let old_disabled = legacy(false);
        assert!(effective_mcp(None, None, Some(&old_disabled)).is_empty());
        assert_eq!(
            effective_mcp(None, Some(true), Some(&old_disabled))[0].name,
            "legacy"
        );
        assert_eq!(
            effective_mcp(Some(vec![server("new")]), Some(true), Some(&old))[0].name,
            "new"
        );
        assert!(effective_mcp(None, None, None).is_empty());
    }

    #[test]
    fn mcp_camel_case_request_preserves_absent_false_and_empty() {
        let mut value = json!({"enabled": false, "botId": "", "botSecret": ""});
        let absent: WecomApplyRequest = serde_json::from_value(value.clone()).unwrap();
        assert!(absent.mcp.is_none());
        assert!(absent.mcp_enabled.is_none());
        value["mcp"] = json!([]);
        value["mcpEnabled"] = json!(false);
        let explicit: WecomApplyRequest = serde_json::from_value(value).unwrap();
        assert!(explicit.mcp.unwrap().is_empty());
        assert_eq!(explicit.mcp_enabled, Some(false));
    }
}
