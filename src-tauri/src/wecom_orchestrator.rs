//! 企微入站 → 策略 → agent_run → 终稿回写（对齐 dsh-im：思考占位 + 最终全文）。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};
use tokio::sync::Mutex;

use crate::agent::{
    agent_decide, subscribe_agent_bridge, unsubscribe_agent_bridge, AgentBridgeEvent,
    AgentRunRequest,
};
use crate::agent_protocol::{Block, Message};
use crate::ai_commands::AIModelConfig;
use crate::mcp::McpServerSpec;
use crate::wecom_channel::{ApprovalKind, PendingApproval, WecomState, APPROVAL_TTL};
use crate::wecom_dsh::{permission_options, permission_summary, DshEvent, DshResponder};
use crate::wecom_policy::{GateDecision, MsgDeduper, PolicyState};
use crate::wecom_proto::{self, EventCallback, MsgCallback};
use crate::wecom_session::{self, SessionKey};
use crate::wecom_ws::WecomSocket;

/// DSH 单回合上限：比天玑的 420s 看门狗宽；复杂排障常超 10 分钟，放宽到 30 分钟。
const DSH_TURN_TIMEOUT_SECS: u64 = 1_800;
const DSH_TURN_TIMEOUT: Duration = Duration::from_secs(DSH_TURN_TIMEOUT_SECS);
/// 回合里超过这么久没有任何事件，只写排障日志（终稿模式不往企微刷 stall 句）。
const DSH_STALL_NOTE: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomAgentConfig {
    pub config: AIModelConfig,
    #[serde(default)]
    pub fallback_config: Option<AIModelConfig>,
    #[serde(default)]
    pub repo_path: String,
    #[serde(default)]
    pub services: Vec<String>,
    #[serde(default)]
    pub permission: String,
    #[serde(default = "default_true")]
    pub tools: bool,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub vision: bool,
    /// 思考强度：`low` / `medium` / `high`；空 = 模型默认。
    /// 只有 Anthropic 与 OpenAI o 系 / gpt-5 认，其余线路由 `agent` 侧静默忽略。
    #[serde(default)]
    pub thinking: String,
    #[serde(default)]
    pub diff_confirm: bool,
    #[serde(default)]
    pub always_allow: Vec<String>,
    #[serde(default)]
    pub web_allow: Vec<String>,
    #[serde(default)]
    pub web_tier: String,
    #[serde(default)]
    pub web_search_provider: String,
    #[serde(default)]
    pub web_search_key: String,
    #[serde(default)]
    pub subagents: bool,
    #[serde(default = "default_true")]
    pub parallel_reads: bool,
    #[serde(default = "default_true")]
    pub retries: bool,
    #[serde(default = "default_true")]
    pub grep_ignore: bool,
    #[serde(default)]
    pub plan_first: bool,
    #[serde(default)]
    pub context_tokens: usize,
    #[serde(default)]
    pub result_cap: usize,
    #[serde(default = "default_true")]
    pub anthropic_stream: bool,
    #[serde(default = "default_true")]
    pub mcp_enabled: bool,
    #[serde(default)]
    pub mcp: Vec<McpServerSpec>,
    #[serde(default)]
    pub system_extra: String,
}

impl WecomAgentConfig {
    /// 本轮能否把企微入站图片内联给模型。
    ///
    /// 以前只看快照里的 `vision` 布尔值，模型经导入 / 旧库迁移后它可能一直停在 false，
    /// 于是多模态模型也只收到一行落盘路径（「我无法读取该图片」）。现在按三态现算：
    /// 手动锁定（text / vision）优先，`auto` / 缺省时由 [`model_capability::effective_vision`]
    /// 用模型名与厂商兜底，与 DSH 档的 ACP 自动协商对齐。
    fn accepts_images(&self) -> bool {
        crate::model_capability::effective_vision(
            self.vision,
            self.config.vision_mode.as_deref(),
            &self.config.provider,
            &self.config.model,
        )
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Default)]
pub struct CodexConfig {
    pub workspace: String,
    pub doc_dir: String,
    pub model: String,
    pub effort: String,
    pub profile_id: String,
    pub profile_revision: u64,
    pub binding_revision: u64,
    pub plan_first: bool,
    pub subagents: bool,
    pub resource_warnings: Vec<String>,
    pub permission: String,
    pub skill_block: String,
    pub mcp: Vec<McpServerSpec>,
    pub web_allow: Vec<String>,
    pub web_tier: String,
    pub web_search_provider: String,
    pub web_search_key: String,
    pub skywalking_bound: bool,
    pub business_bound: bool,
}

impl CodexConfig {
    fn history_scope(&self, roots: &str) -> String {
        use sha2::{Digest, Sha256};
        let tuple = serde_json::json!([
            "codex",
            self.profile_id,
            self.profile_revision,
            self.binding_revision,
            roots,
            self.permission,
            self.plan_first,
            self.subagents,
            self.resource_warnings,
            self.skill_block,
            self.mcp
                .iter()
                .map(|m| (&m.name, &m.command, &m.args))
                .collect::<Vec<_>>(),
            self.web_allow,
            self.web_tier,
            self.web_search_provider,
            self.skywalking_bound,
            self.business_bound,
        ]);
        format!("{:x}", Sha256::digest(tuple.to_string().as_bytes()))
    }
}

struct OrderedIngress {
    arrived_ms: i64,
    previous_private: Option<String>,
}

struct IngressOrder {
    deduper: MsgDeduper,
    last_private: HashMap<String, String>,
}

impl IngressOrder {
    fn new() -> Self {
        Self { deduper: MsgDeduper::new(2048), last_private: HashMap::new() }
    }

    fn record(&mut self, message: &MsgCallback) -> Option<OrderedIngress> {
        if self.deduper.seen_or_insert(&message.msgid) {
            return None;
        }
        let previous_private = if message.chattype.eq_ignore_ascii_case("group") {
            None
        } else {
            if self.last_private.len() >= 2048 && !self.last_private.contains_key(&message.userid) {
                self.last_private.clear();
            }
            self.last_private.insert(message.userid.clone(), message.msgid.clone())
        };
        Some(OrderedIngress { arrived_ms: chrono::Utc::now().timestamp_millis(), previous_private })
    }
}

pub struct Orchestrator {
    pub sock: Arc<WecomSocket>,
    pub bot_id: Arc<Mutex<String>>,
    pub dsh: Arc<crate::wecom_dsh::DshEngine>,
    pub codex: Arc<Mutex<CodexConfig>>,
    pub skywalking: Arc<Mutex<(String, String)>>,
    pub skywalking_timezone: Arc<Mutex<Option<i32>>>,
    pub policy: Arc<Mutex<PolicyState>>,
    pub agent: Arc<Mutex<Option<WecomAgentConfig>>>,
    pub bot_display_name: Arc<Mutex<String>>,
    /// Optional self-introduction returned verbatim for full-sentence identity prompts.
    pub self_intro: Arc<Mutex<String>>,
    pub skill_block: Arc<Mutex<String>>,
    /// 回话引擎：tianji | dsh | codex（由设置页下发）
    pub engine: Arc<Mutex<String>>,
    /// 问答模式：`doc`（文档优先）| `doc_code`（文档+代码回退）| `code`（仅代码）。
    pub answer_mode: Arc<Mutex<String>>,
    /// 逆向文档目录（相对工作区），默认 `doc`。
    pub doc_dir: Arc<Mutex<String>>,
    /// 私聊 / 群聊上下文增强提示词（用户可调；启用后注入引擎 prompt）。
    pub enhance_dm_enabled: Arc<Mutex<bool>>,
    pub enhance_group_enabled: Arc<Mutex<bool>>,
    pub enhance_dm: Arc<Mutex<String>>,
    pub enhance_group: Arc<Mutex<String>>,
    ingress: std::sync::Mutex<IngressOrder>,
    /// 同会话串行
    session_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    /// 当前每个会话正在跑的那一轮（供「停止」指令真正取消 + 收尾卡住的气泡）。
    running: Arc<Mutex<HashMap<String, RunningTurn>>>,
    pub admission: crate::wecom_admission::Admission,
    /// Invalidates every queued/in-flight ingress on channel reconfiguration.
    pub generation: tokio::sync::watch::Sender<u64>,
    /// Serializes detached DSH startup with channel transitions.
    pub dsh_lifecycle: Arc<Mutex<()>>,
    retiring: AtomicBool,
    /// Only requests that have been accepted for a visible reply (including queues).
    reply_targets: Arc<Mutex<HashMap<String, (String, String)>>>,
}

/// 一个会话正在进行中的回合：记录出站目标 + 如何取消。
struct RunningTurn {
    /// 平台回帧用的 req_id 与当前正文流 id（取消后往这条补 finish 帧，收尾占位气泡）。
    req_id: String,
    stream_id: String,
    initiator: String,
    cancel: CancelHandle,
}

/// 各引擎的回合取消句柄。
enum CancelHandle {
    /// 天玑档：按 request_id 走 `cancellation::cancel_request`。
    Tianji { request_id: String },
    /// DSH 档：发 `session/cancel`。
    Dsh { responder: DshResponder },
    Codex {
        cancel: tokio::sync::watch::Sender<bool>,
        request_id: String,
    },
}

impl RunningTurn {
    /// 真正中断这一轮。返回后调用方还要给 `stream_id` 补一帧 finish 收尾气泡。
    fn cancel(&self) {
        match &self.cancel {
            CancelHandle::Tianji { request_id } => {
                crate::cancellation::cancel_request(request_id);
            }
            CancelHandle::Dsh { responder } => {
                responder.cancel();
            }
            CancelHandle::Codex { cancel, request_id } => {
                crate::cancellation::cancel_request(request_id);
                cancel.send_replace(true);
            }
        }
    }
}

impl Orchestrator {
    pub fn new(
        sock: Arc<WecomSocket>,
        dsh: Arc<crate::wecom_dsh::DshEngine>,
        bot_id: String,
        skywalking: Arc<Mutex<(String, String)>>,
        skywalking_timezone: Arc<Mutex<Option<i32>>>,
    ) -> Self {
        Self {
            sock,
            bot_id: Arc::new(Mutex::new(bot_id)),
            dsh,
            codex: Arc::new(Mutex::new(CodexConfig::default())),
            skywalking,
            skywalking_timezone,
            policy: Arc::new(Mutex::new(PolicyState {
                require_mention: true,
                ..Default::default()
            })),
            agent: Arc::new(Mutex::new(None)),
            bot_display_name: Arc::new(Mutex::new(String::new())),
            self_intro: Arc::new(Mutex::new(String::new())),
            skill_block: Arc::new(Mutex::new(String::new())),
            engine: Arc::new(Mutex::new("tianji".to_string())),
            answer_mode: Arc::new(Mutex::new("auto".to_string())),
            doc_dir: Arc::new(Mutex::new("doc".to_string())),
            enhance_dm_enabled: Arc::new(Mutex::new(false)),
            enhance_group_enabled: Arc::new(Mutex::new(false)),
            enhance_dm: Arc::new(Mutex::new(String::new())),
            enhance_group: Arc::new(Mutex::new(String::new())),
            ingress: std::sync::Mutex::new(IngressOrder::new()),
            session_locks: Arc::new(Mutex::new(HashMap::new())),
            running: Arc::new(Mutex::new(HashMap::new())),
            admission: crate::wecom_admission::Admission::default(),
            generation: tokio::sync::watch::channel(0).0,
            dsh_lifecycle: Arc::new(Mutex::new(())),
            retiring: AtomicBool::new(false),
            reply_targets: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// 设置全局并发上限（设置页下发）；越界回落默认值。
    pub fn set_max_jobs(&self, n: usize) {
        self.admission.set_limit(n);
    }

    /// 按私聊/群聊取增强块，并写一条 `[enhance]` 诊断（injected / skipped_disabled / skipped_empty）。
    async fn take_enhance_block(&self, engine: &str, msg: &MsgCallback) -> String {
        let is_group = msg.chattype.eq_ignore_ascii_case("group");
        let (enabled, text) = if is_group {
            (
                *self.enhance_group_enabled.lock().await,
                self.enhance_group.lock().await.clone(),
            )
        } else {
            (
                *self.enhance_dm_enabled.lock().await,
                self.enhance_dm.lock().await.clone(),
            )
        };
        let block = build_enhance_block(
            &msg.chattype,
            enabled,
            &text,
            &msg.userid,
            msg.chatid.as_deref(),
            &msg.msgid,
        );
        log_enhance_injection(engine, &msg.msgid, &msg.chattype, enabled, &text, &block);
        block
    }

    pub fn handle_msg(self: &Arc<Self>, app: AppHandle, msg: MsgCallback) {
        let generation = self.current_generation();
        let Some(ingress) = self.order_ingress(&msg) else { return; };
        let this = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            this.on_msg(app, msg, generation, ingress).await;
        });
    }

    /// Local delegation awaits the same ingress lifecycle so it can release its
    /// temporary engine after the final reply has passed the transport barrier.
    pub(crate) async fn handle_msg_wait(&self, app: AppHandle, msg: MsgCallback) {
        let Some(ingress) = self.order_ingress(&msg) else { return; };
        self.on_msg(app, msg, self.current_generation(), ingress).await;
    }

    fn order_ingress(&self, msg: &MsgCallback) -> Option<OrderedIngress> {
        self.ingress.lock().ok()?.record(msg)
    }

    /// Exact run cancellation for local delegates; another queued run in the
    /// same conversation must keep its admission, history and approval state.
    pub(crate) async fn cancel_turn(&self, msgid: &str) {
        let request = format!("wecom-{msgid}");
        crate::cancellation::cancel_request(&request);
        crate::cancellation::cancel_request(&format!("wecom-preflight-{msgid}"));
        let target = self
            .reply_targets
            .lock()
            .await
            .get(&request)
            .cloned()
            .unwrap_or_else(|| (msgid.into(), format!("stream-{msgid}")));
        for running in self.running.lock().await.values() {
            if running.stream_id == target.1 {
                running.cancel();
            }
        }
        send_finish(&self.sock, &target.0, &target.1, "已停止，本轮已取消。").await;
    }

    pub fn current_generation(&self) -> u64 {
        *self.generation.borrow()
    }

    pub async fn invalidate(&self) {
        self.generation.send_modify(|g| *g = g.wrapping_add(1));
        for rt in self.running.lock().await.values() {
            rt.cancel();
        }
    }

    pub fn resume_ingress(&self) {
        self.retiring.store(false, Ordering::SeqCst);
    }

    /// Freeze final replies while the original socket/bot still owns their request IDs.
    /// The transport drain is bounded and never claims platform delivery.
    pub async fn retire(&self, reason: &str) {
        self.retiring.store(true, Ordering::SeqCst);
        let targets = self.reply_targets.lock().await.clone();
        crate::wecom_diagnostics::record(
            "wecom-channel",
            "retirement",
            "started",
            Some(reason),
            None,
            serde_json::json!({"count":targets.len(),"channelGeneration":self.current_generation()}),
        );
        let mut frames = Vec::new();
        for (request, (req_id, stream)) in &targets {
            crate::wecom_progress::finish(request, "cancelled", "channel_changed");
            if let Some(body) = crate::wecom_reply::finish(
                stream,
                "通道配置或连接发生变化，本次排查已中断；请查看任务进度后重新发起。",
            ) {
                frames.push((
                    request.clone(),
                    wecom_proto::respond_stream(req_id, stream, &body, true),
                ));
            }
            crate::cancellation::cancel_request(request);
            if let Some(id) = request.strip_prefix("wecom-") {
                crate::cancellation::cancel_request(&format!("wecom-preflight-{id}"));
            }
        }
        self.invalidate().await;
        let delivery = tokio::time::timeout(Duration::from_secs(2), async {
            for (_, frame) in &frames {
                self.sock.send_raw(frame.clone()).await?;
            }
            self.sock.flush().await
        })
        .await;
        let status = if matches!(delivery, Ok(Ok(()))) {
            "socket_drained"
        } else {
            "delivery_unavailable"
        };
        for (request, _) in &frames {
            crate::wecom_diagnostics::record(
                request,
                "retirement",
                status,
                Some(reason),
                None,
                serde_json::json!({"final":true}),
            );
        }
    }

    pub fn handle_event(self: &Arc<Self>, app: AppHandle, ev: EventCallback) {
        let this = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            this.on_event(app, ev).await;
        });
    }

    async fn on_event(&self, _app: AppHandle, ev: EventCallback) {
        if ev.eventtype == "disconnected_event" {
            eprintln!("[wecom] disconnected_event — will reconnect");
            return;
        }
        if ev.eventtype != "enter_chat" {
            return;
        }
        // Same source as greeting short-circuit (`reply_self_intro`): configured or default.
        let welcome = self.welcome_text().await;
        let payload = wecom_proto::respond_welcome_text(&ev.req_id, &welcome);
        let _ = self.sock.send_raw(payload).await;
    }

    /// Configured self-intro, or `DEFAULT_SELF_INTRO` when blank.
    async fn welcome_text(&self) -> String {
        let configured = self.self_intro.lock().await.clone();
        if configured.trim().is_empty() {
            if self.engine.lock().await.as_str() == "codex" {
                "你好！我是 AI Workbench 的 Codex CLI 助手，可以按方案权限查询代码、文档和已绑定服务。企微也可以发截图和文档提问。群聊请先 @我。".into()
            } else {
                DEFAULT_SELF_INTRO.to_string()
            }
        } else {
            configured
        }
    }

    async fn on_msg(&self, app: AppHandle, msg: MsgCallback, generation: u64, ingress: OrderedIngress) {
        let mut changes = self.generation.subscribe();
        if self.retiring.load(Ordering::SeqCst) || *changes.borrow_and_update() != generation {
            return;
        }
        let stream_id = format!("stream-{}", msg.msgid);
        if crate::wecom_reply::is_finished(&stream_id) {
            return;
        }
        if !crate::wecom_reply::register(&stream_id) {
            let _ = self
                .sock
                .send_raw(wecom_proto::respond_stream(
                    &msg.req_id,
                    &stream_id,
                    "当前任务登记已满，请稍后再试。\n\n⏱ 本次耗时：0秒",
                    true,
                ))
                .await;
            return;
        }
        let _registration = crate::wecom_reply::RegistrationGuard::new(&stream_id);
        let diagnostic_request = format!("wecom-{}", msg.msgid);
        if let Some(scope) =
            crate::im_runtime::diagnostic_scope_for_bot(&app, &self.bot_id.lock().await.clone())
                .await
        {
            crate::wecom_diagnostics::bind_scope(&diagnostic_request, scope);
        }
        // Register for retire snapshots immediately — before policy / admission — so a
        // mid-flight channel change can still freeze a final for this stream_id.
        {
            let mut targets = self.reply_targets.lock().await;
            if self.retiring.load(Ordering::SeqCst) || self.current_generation() != generation {
                return;
            }
            targets.insert(
                diagnostic_request.clone(),
                (msg.req_id.clone(), stream_id.clone()),
            );
        }
        crate::wecom_diagnostics::bind_transport(&msg.req_id, &diagnostic_request);
        crate::wecom_diagnostics::record(
            &diagnostic_request,
            "ingress",
            "received",
            None,
            None,
            serde_json::json!({"msgId":msg.msgid,"streamId":stream_id,"channelGeneration":generation,"processId":std::process::id()}),
        );
        let acked = Arc::new(AtomicBool::new(false));
        let processing = self.process_msg(app, &msg, &stream_id, generation, Arc::clone(&acked), ingress);
        tokio::pin!(processing);
        let mut heartbeat = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                biased;
                _ = changes.changed() => {
                    // Close locally: old req_id belongs to the retired socket/bot.
                    crate::cancellation::cancel_request(&format!("wecom-{}", msg.msgid));
                    crate::cancellation::cancel_request(&format!("wecom-preflight-{}", msg.msgid));
                    unsubscribe_agent_bridge(&format!("wecom-{}", msg.msgid));
                    crate::wecom_diagnostics::record(&diagnostic_request, "request", "cancelled", Some("channel_changed"), None, serde_json::json!({}));
                    let mut running = self.running.lock().await;
                    running.retain(|_, rt| {
                        if rt.stream_id == stream_id { rt.cancel(); false } else { true }
                    });
                    break;
                }
                _ = &mut processing => {
                    crate::wecom_diagnostics::record(&diagnostic_request, "request", "ended", None, None,
                        serde_json::json!({"final":crate::wecom_reply::is_finished(&stream_id)}));
                    break;
                }
                _ = heartbeat.tick() => {
                    // 答案终稿；进行中短状态约 30s 替换同一气泡，避免一直停在「收到，正在处理…」。
                    if !self.retiring.load(Ordering::SeqCst) && !crate::wecom_reply::is_finished(&stream_id) {
                        if let Some(note) = crate::wecom_progress::bubble_pulse(&diagnostic_request) {
                            let _ = tokio::time::timeout(
                                Duration::from_millis(200),
                                self.sock.send_feedback(
                                    &msg.req_id,
                                    &stream_id,
                                    &note,
                                    crate::weixin_feedback::FeedbackKind::Working,
                                ),
                            )
                            .await;
                        }
                    }
                }
            }
        }
        self.reply_targets.lock().await.remove(&diagnostic_request);
        // Retire already freezes finals on the old socket; don't race a late interrupt there.
        // Only close streams that already showed an ack — silent policy must stay silent.
        if !self.retiring.load(Ordering::SeqCst) {
            ensure_stream_finished(
                &self.sock,
                &msg.req_id,
                &stream_id,
                acked.load(Ordering::SeqCst),
                "本轮已中断，请重试。",
            )
            .await;
        }
    }

    /// Runs after access checks and optional reset, before any AI work.
    async fn reply_self_intro(&self, req_id: &str, stream_id: &str, text: &str) -> bool {
        if !is_self_intro_command(text) {
            return false;
        }
        let configured = self.self_intro.lock().await.clone();
        let is_default = configured.trim().is_empty();
        let intro = self.welcome_text().await;
        if let Some(id) = stream_id.strip_prefix("stream-") {
            crate::wecom_diagnostics::record(
                &format!("wecom-{id}"),
                "self_intro",
                if is_default { "default" } else { "configured" },
                None,
                None,
                serde_json::json!({}),
            );
        }
        send_finish(&self.sock, req_id, stream_id, &intro).await;
        true
    }

    async fn process_msg(
        &self,
        app: AppHandle,
        msg: &MsgCallback,
        stream_id: &String,
        generation: u64,
        acked: Arc<AtomicBool>,
        ingress: OrderedIngress,
    ) {
        let bot_name = self.bot_display_name.lock().await.clone();
        let (text, mentioned) = wecom_proto::strip_mention(&msg.text, &bot_name);
        let mut user_text = text;
        let new_session = crate::wecom_investigation_query::new_session_remainder(&user_text);
        if let Some(remainder) = &new_session {
            user_text = remainder.clone();
        }
        if let Some(q) = &msg.quote_text {
            if !q.trim().is_empty() {
                user_text = format!("（引用）{}\n\n{}", q.trim(), user_text);
            }
        }
        let is_group = msg.chattype.eq_ignore_ascii_case("group");
        let bot = self.bot_id.lock().await.clone();
        if bot.is_empty()
            || msg.userid.trim().is_empty()
            || (is_group && msg.chatid.as_deref().unwrap_or("").trim().is_empty())
        {
            send_finish(
                &self.sock,
                &msg.req_id,
                &stream_id,
                "消息缺少机器人、用户或群身份，未创建公共会话。",
            )
            .await;
            return;
        }
        let mut session = if is_group {
            let chatid = msg.chatid.clone().unwrap_or_default();
            // @ 判定优先用平台显式字段（body_mentioned）；该字段缺失时回落到
            // 「平台已过滤非@投递」的宽松假设（兼容老策略，避免 strip_mention 漏判导致静默丢）。
            let is_mentioned = match msg.body_mentioned {
                Some(b) => b,
                None => {
                    if !mentioned {
                        crate::wecom_log::write(
                            "mention",
                            &format!(
                                "msgid={} 无显式@字段且未命中 strip_mention，按平台已过滤假设放行",
                                msg.msgid
                            ),
                        );
                    }
                    true
                }
            };
            let decision = {
                let policy = self.policy.lock().await;
                policy.gate_group(&chatid, is_mentioned)
            };
            if decision != GateDecision::Allow {
                crate::wecom_diagnostics::record(
                    &format!("wecom-{}", msg.msgid),
                    "policy",
                    "filtered",
                    Some("group_policy"),
                    None,
                    serde_json::json!({}),
                );
                return;
            }
            SessionKey::group_user(&bot, &chatid, &msg.userid)
        } else {
            let decision = {
                let mut policy = self.policy.lock().await;
                policy.gate_dm(&msg.userid)
            };
            match decision {
                GateDecision::Allow => SessionKey::dm_for(&bot, &msg.userid),
                GateDecision::NeedPairing(code) => {
                    let tip = format!(
                        "首次私聊需要配对。请在 AI Workbench → 设置 → IM 机器人 → 企业微信 中批准配对码：{code}"
                    );
                    send_finish(&self.sock, &msg.req_id, &stream_id, &tip).await;
                    return;
                }
                GateDecision::DenySilent | GateDecision::DenyWith(_) => {
                    crate::wecom_diagnostics::record(
                        &format!("wecom-{}", msg.msgid),
                        "policy",
                        "filtered",
                        Some("dm_policy"),
                        None,
                        serde_json::json!({}),
                    );
                    return;
                }
            }
        };

        // Give the host confirmation flow the next admitted raw inbound message,
        // including attachments and control commands, before model/task routing.
        if let Some(scope) = crate::im_runtime::diagnostic_scope_for_bot(&app, &bot).await {
            if matches!(scope["channel"].as_str(), Some("wecom" | "weixin")) {
                let config = self.codex.lock().await.clone();
                let request_id = format!("wecom-{}", msg.msgid);
                let session_id = session.as_str();
                let inbound = crate::im_b1::Inbound {
                    account_id: scope["accountId"].as_str().unwrap_or_default(),
                    bot: &bot,
                    session: &session_id,
                    user: &msg.userid,
                    message_id: &msg.msgid,
                    request_id: &request_id,
                    text: &msg.text,
                    plain_private: !is_group && msg.msgtype == "text" && msg.quote_text.is_none()
                        && msg.media.is_empty() && msg.media_error.is_none() && !msg.voice_empty,
                    arrived_ms: ingress.arrived_ms,
                    previous_message_id: ingress.previous_private.as_deref(),
                };
                let attachment = (!is_group && msg.quote_text.is_none() && msg.media_error.is_none()
                    && msg.media.len() == 1).then(|| &msg.media[0]);
                if let Some(answer) = crate::im_b1::dispatch(&app, inbound, &config.profile_id, config.binding_revision, attachment).await {
                    let delivered = if let Some(body) = freeze_finish(stream_id, &answer) {
                        tokio::time::timeout(Duration::from_secs(10), async {
                            self.sock.send_raw(wecom_proto::respond_stream(&msg.req_id, stream_id, &body, true)).await?;
                            self.sock.flush().await
                        }).await.is_ok_and(|result| result.is_ok())
                    } else {
                        false
                    };
                    crate::im_b1::mark_preview_delivered(&app, &inbound, delivered);
                    return;
                }
            }
        }
        if msg.voice_empty {
            send_finish(&self.sock, &msg.req_id, &stream_id, "没能识别语音内容，请直接发文字或图片。").await;
            return;
        }
        if let Some(error) = msg.media_error.as_deref() {
            send_finish(&self.sock, &msg.req_id, &stream_id, error).await;
            return;
        }
        if user_text.trim().is_empty() && msg.media.is_empty() && new_session.is_none() {
            send_finish(&self.sock, &msg.req_id, &stream_id, "暂不支持该消息类型，请发文字、图片或文件。").await;
            return;
        }

        // 准入通过后立刻占位（「收到，正在处理…」），不等任务路由 / 会话锁。
        // 静默拒绝路径上面已 return，不会到这里。
        let pending_codex_input = {
            let code = approval_code(&user_text);
            let st = app.state::<WecomState>();
            let map = st.pending_approvals.lock().await;
            code.as_ref().and_then(|code| map.get(code)).is_some_and(|p| {
                matches!(p.kind, ApprovalKind::Codex { .. })
                    && p.owner.bot == bot && p.owner.user == msg.userid
                    && p.owner.chat == msg.chatid.clone().unwrap_or_else(|| format!("dm:{}", msg.userid))
            })
        };
        let quick_reply = is_stop_command(&user_text)
            || pending_codex_input
            || crate::wecom_progress::is_status_command(&user_text)
            || is_approval_text(&user_text)
            || is_self_intro_command(&user_text)
            || new_session.is_some() && user_text.trim().is_empty();
        if (self.sock.supports_media() || !quick_reply) && self.ack(&msg, &stream_id).await {
            acked.store(true, Ordering::SeqCst);
        }

        let mut task_id: Option<String> = None;
        let mut task_owner: Option<String> = None;
        if is_group {
            let db = app.state::<crate::DbState>().conn.clone();
            let (b, g, u, t) = (
                bot.clone(),
                msg.chatid.clone().unwrap(),
                msg.userid.clone(),
                user_text.clone(),
            );
            let control = is_stop_command(&user_text)
                || pending_codex_input
                || is_approval_text(&user_text)
                || crate::wecom_progress::is_status_command(&user_text)
                || is_self_intro_command(&user_text);
            let routed = tokio::task::spawn_blocking(move || {
                let conn = db.lock().map_err(|_| "共享任务数据库锁失败".to_string())?;
                if control {
                    crate::wecom_tasks::lookup_route(
                        &conn,
                        &b,
                        &g,
                        &u,
                        chrono::Utc::now().timestamp_millis(),
                    )
                } else {
                    crate::wecom_tasks::route(
                        &conn,
                        &b,
                        &g,
                        &u,
                        &t,
                        chrono::Utc::now().timestamp_millis(),
                    )
                }
            })
            .await;
            let routed = match routed {
                Ok(Ok(r)) => r,
                other => {
                    send_finish(
                        &self.sock,
                        &msg.req_id,
                        &stream_id,
                        &format!("共享任务路由失败：{other:?}"),
                    )
                    .await;
                    return;
                }
            };
            if let Some(ended) = &routed.ended_task_id {
                let ended_session =
                    SessionKey::shared_task(&bot, msg.chatid.as_deref().unwrap(), ended);
                let ended_key = ended_session.as_str();
                closed_sessions().lock().unwrap().insert(ended_key.clone());
                if let Some(rt) = self.running.lock().await.remove(&ended_key) {
                    rt.cancel();
                    send_finish(
                        &self.sock,
                        &rt.req_id,
                        &rt.stream_id,
                        "共享任务已结束，本轮停止。",
                    )
                    .await;
                }
                app.state::<WecomState>()
                    .pending_approvals
                    .lock()
                    .await
                    .retain(|_, p| p.owner.session != ended_key);
                self.dsh.reset_channel_session(&ended_key).await;
                // Task identity is never reused; preserve archived reply history, remove live metadata after the current turn settles.
                let cleanup_session = ended_session.clone();
                match tokio::task::spawn_blocking(move || {
                    wecom_session::clear_session_checked(&cleanup_session)
                })
                .await
                {
                    Ok(Ok(())) => {}
                    other => crate::wecom_log::write(
                        "task-cleanup",
                        &format!("history cleanup incomplete: {other:?}"),
                    ),
                }
            }
            task_owner = routed.owner_id;
            task_id = routed.task_id;
            if let Some(reply) = routed.reply {
                send_finish(&self.sock, &msg.req_id, &stream_id, &reply).await;
                return;
            }
            if let Some(task) = &task_id {
                session = SessionKey::shared_task(&bot, msg.chatid.as_deref().unwrap(), task);
            }
        } else if crate::wecom_tasks::is_task_command(&user_text) {
            send_finish(
                &self.sock,
                &msg.req_id,
                &stream_id,
                "共享任务仅在群内创建和加入；私聊保持个人会话。",
            )
            .await;
            return;
        }
        let owner = crate::wecom_channel::ApprovalOwner {
            bot: bot.clone(),
            chat: if is_group {
                msg.chatid.clone().unwrap()
            } else {
                format!("dm:{}", msg.userid)
            },
            user: msg.userid.clone(),
            session: session.as_str(),
        };
        if let Some(answer) = self.try_resolve_approval(&app, &user_text, &owner).await {
            send_finish(&self.sock, &msg.req_id, &stream_id, &answer).await;
            return;
        }
        if new_session.is_some() {
            if task_id.is_some() && task_owner.as_deref() != Some(msg.userid.as_str()) {
                send_finish(
                    &self.sock,
                    &msg.req_id,
                    stream_id,
                    "共享任务仅创建者可重置会话；退出任务后可开启个人新会话。",
                )
                .await;
                return;
            }
            let key = session.as_str();
            let lock = self
                .session_locks
                .lock()
                .await
                .entry(key.clone())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone();
            // Never clear history while an older turn can still append to it.
            let Ok(_reset_guard) = lock.try_lock_owned() else {
                send_finish(
                    &self.sock,
                    &msg.req_id,
                    stream_id,
                    new_session_busy_message(is_group),
                )
                .await;
                return;
            };
            let cleanup = session.clone();
            if !matches!(
                tokio::task::spawn_blocking(move || wecom_session::clear_session_checked(&cleanup))
                    .await,
                Ok(Ok(()))
            ) {
                send_finish(
                    &self.sock,
                    &msg.req_id,
                    stream_id,
                    "会话历史重置失败，未开始新会话；请查看本机日志后重试。",
                )
                .await;
                return;
            }
            let repo = self.dsh.workspace().await;
            let (addr, header) = self.skywalking.lock().await.clone();
            let offset = *self.skywalking_timezone.lock().await;
            let query_key = crate::wecom_investigation::context_key(
                &bot, &key, &key, &repo, &addr, &header, offset,
            );
            crate::wecom_investigation::clear_context_for(&query_key);
            self.dsh.reset_channel_session(&key).await;
            crate::wecom_diagnostics::record(
                &format!("wecom-{}", msg.msgid),
                "session",
                "reset",
                None,
                None,
                serde_json::json!({"sessionKey":key}),
            );
            if user_text.trim().is_empty() {
                send_finish(
                    &self.sock,
                    &msg.req_id,
                    stream_id,
                    "新会话已开始。直接发送问题即可；回复「你是谁」可查看助手介绍。",
                )
                .await;
                return;
            }
        }
        if msg.media.is_empty()
            && self
                .reply_self_intro(&msg.req_id, stream_id, &user_text)
                .await
        {
            return;
        }
        // 「停止」指令：在拿会话串行锁**之前**处理（上一轮没结束它拿不到锁）。
        // 真正取消那一轮并给卡住的占位气泡补一帧 finish，而不是当普通消息答一句。
        if is_stop_command(&user_text) {
            let key = session.as_str();
            let running = {
                let mut map = self.running.lock().await;
                if map.get(&key).is_some_and(|rt| {
                    rt.initiator != msg.userid && task_owner.as_deref() != Some(msg.userid.as_str())
                }) {
                    drop(map);
                    send_finish(
                        &self.sock,
                        &msg.req_id,
                        &stream_id,
                        "共享任务仅当前轮发起人或任务创建者可停止。",
                    )
                    .await;
                    return;
                }
                map.remove(&key)
            };
            match running {
                Some(rt) => {
                    rt.cancel();
                    if let Some(id) = rt.stream_id.strip_prefix("stream-") {
                        crate::wecom_progress::finish(
                            &format!("wecom-{id}"),
                            "cancelled",
                            "user_cancelled",
                        );
                    }
                    crate::wecom_log::write(
                        "stop",
                        &format!("msgid={} 取消会话 {key} 的在跑回合", msg.msgid),
                    );
                    // 收尾原气泡：往上一轮的 stream 补 finish（幂等，多发无害）。
                    send_finish(
                        &self.sock,
                        &rt.req_id,
                        &rt.stream_id,
                        "已停止，本轮已取消。",
                    )
                    .await;
                    // 再对「停止」这条本身回执一句。
                    send_finish(&self.sock, &msg.req_id, &stream_id, "已停止当前任务。").await;
                }
                None => {
                    crate::wecom_log::write(
                        "stop",
                        &format!("msgid={} 会话 {key} 无在跑回合", msg.msgid),
                    );
                    send_finish(
                        &self.sock,
                        &msg.req_id,
                        &stream_id,
                        &stop_idle_message(self.admission.active() > 0),
                    )
                    .await;
                }
            }
            return;
        }

        if crate::wecom_progress::is_status_command(&user_text) {
            let reply = crate::wecom_progress::status_reply(&session.as_str());
            send_finish(&self.sock, &msg.req_id, stream_id, &reply).await;
            return;
        }
        let progress_request = format!("wecom-{}", msg.msgid);
        // reply_targets already registered in on_msg; still bail if retire raced in.
        if self.retiring.load(Ordering::SeqCst) || self.current_generation() != generation {
            return;
        }
        crate::wecom_progress::begin(&session.as_str(), &progress_request);
        struct ProgressGuard(String);
        impl Drop for ProgressGuard {
            fn drop(&mut self) {
                crate::wecom_progress::finish(&self.0, "ended", "unknown");
            }
        }
        let _progress_guard = ProgressGuard(progress_request.clone());
        let Some(queued) = self.admission.queue(&session.as_str()) else {
            crate::wecom_progress::finish(&progress_request, "busy", "busy");
            send_finish(
                &self.sock,
                &msg.req_id,
                &stream_id,
                "本会话已有8条消息等待处理，请稍后再试。",
            )
            .await;
            return;
        };

        let lock = {
            let key = session.as_str();
            let mut map = self.session_locks.lock().await;
            map.entry(key)
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };

        // 占位已在策略通过后发出；此处仅兜底（例如未来路径跳过早 ack）。
        if !acked.load(Ordering::SeqCst) {
            if self.ack(&msg, &stream_id).await {
                acked.store(true, Ordering::SeqCst);
            }
        }

        // COS 临时链约 5 分钟过期：准入后立刻开拉（与会话排队并行），prompt 组装时命中缓存。
        // 中途 return 时 abort；正常路径在组 prompt 前 await。
        let engine_name = self.engine.lock().await.clone();
        let codex_images = (engine_name == "codex")
            .then(|| crate::im_codex::images::Prefetch::start(&app, &bot, &msg.media));
        let mut media_prefetch = if msg.media.is_empty() || engine_name == "codex" {
            None
        } else {
            let app_pref = app.clone();
            let msgid = msg.msgid.clone();
            let media = msg.media.clone();
            let bot_pref = bot.clone();
            Some(tokio::spawn(async move {
                crate::wecom_media::materialize_inbound(&app_pref, &bot_pref, &msgid, &media).await;
            }))
        };
        crate::wecom_diagnostics::record(
            &format!("wecom-{}", msg.msgid),
            "admission",
            "queued",
            None,
            None,
            serde_json::json!({"engine":engine_name,"sessionKey":session.as_str(),"channelGeneration":generation}),
        );
        crate::wecom_log::write(
            "turn",
            &format!(
                "msgid={} user={} chat={} text_len={} engine={}",
                msg.msgid,
                msg.userid,
                msg.chattype,
                user_text.chars().count(),
                engine_name
            ),
        );

        // 同会话串行：锁被占用时立刻回执「已排队」。
        let queue_started = Instant::now();
        let _session_guard = match lock.try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                let _ = self
                    .sock
                    .send_feedback(
                        &msg.req_id,
                        &stream_id,
                        "上一条还在处理，本条已排队；处理完会接着回。",
                        crate::weixin_feedback::FeedbackKind::Queued,
                    )
                    .await;
                lock.lock().await
            }
        };

        crate::wecom_performance::mark_queue(
            &format!("wecom-preflight-{}", msg.msgid),
            queue_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        );
        drop(queued);
        if crate::wecom_reply::is_finished(&stream_id) {
            if let Some(h) = media_prefetch.take() {
                h.abort();
            }
            return;
        }
        if self.current_generation() != generation {
            if let Some(h) = media_prefetch.take() {
                h.abort();
            }
            // Ack may already be on screen; close before RegistrationGuard discards.
            ensure_stream_finished(
                &self.sock,
                &msg.req_id,
                stream_id,
                acked.load(Ordering::SeqCst),
                "本轮已中断，请重试。",
            )
            .await;
            return;
        }
        if let Some(task) = &task_id {
            let db = app.state::<crate::DbState>().conn.clone();
            let (b, g, u, t) = (
                bot.clone(),
                msg.chatid.clone().unwrap(),
                msg.userid.clone(),
                task.clone(),
            );
            let valid = tokio::task::spawn_blocking(move || {
                let c = db.lock().map_err(|_| "db lock".to_string())?;
                crate::wecom_tasks::is_member(
                    &c,
                    &b,
                    &g,
                    &t,
                    &u,
                    chrono::Utc::now().timestamp_millis(),
                )
            })
            .await;
            if !matches!(valid, Ok(Ok(true))) {
                if let Some(h) = media_prefetch.take() {
                    h.abort();
                }
                send_finish(
                    &self.sock,
                    &msg.req_id,
                    &stream_id,
                    "共享任务已结束、过期或已退出，本条待处理消息已取消。",
                )
                .await;
                return;
            }
        }
        let Some(_execution_permit) = self.admission.try_acquire() else {
            if let Some(h) = media_prefetch.take() {
                h.abort();
            }
            send_finish(
                &self.sock,
                &msg.req_id,
                &stream_id,
                "当前全局并发已满，请稍后再试。",
            )
            .await;
            return;
        };

        let owner_keys = [
            format!("wecom-{}", msg.msgid),
            format!("wecom-preflight-{}", msg.msgid),
        ];
        {
            let st = app.state::<WecomState>();
            let mut owners = st.approval_owners.lock().await;
            for k in &owner_keys {
                owners.insert(k.clone(), owner.clone());
            }
        }
        struct OwnerCleanup {
            app: AppHandle,
            keys: [String; 2],
        }
        impl Drop for OwnerCleanup {
            fn drop(&mut self) {
                let app = self.app.clone();
                let keys = self.keys.clone();
                tauri::async_runtime::spawn(async move {
                    let st = app.state::<WecomState>();
                    let mut map = st.approval_owners.lock().await;
                    for k in keys {
                        map.remove(&k);
                        st.out_targets.lock().await.remove(&k);
                        st.pending_approvals
                            .lock()
                            .await
                            .retain(|_, p| p.request_id != k);
                    }
                });
            }
        }
        let _owner_cleanup = OwnerCleanup {
            app: app.clone(),
            keys: owner_keys,
        };
        if codex_images.is_some() && user_text.trim().is_empty() && !msg.media.is_empty() {
            user_text = if msg.media.iter().all(|media| media.kind == "image") {
                crate::im_codex::images::IMAGE_QUESTION.into()
            } else {
                "请查看本轮附件，说明主要内容。如有报错，请解释可能原因。".into()
            };
        }
        if let Some(task) = &task_id {
            if let Ok(mut labels) = reply_task_labels().lock() {
                labels.insert(stream_id.clone(), task.clone());
            }
            user_text = format!("【共享任务 {task}；发起用户 {}】\n{user_text}", msg.userid);
        }
        // 等准入后启动的取图任务结束，再组 prompt（命中缓存则几乎立刻返回）。
        if let Some(h) = media_prefetch.take() {
            let _ = h.await;
        }

        // 入站图片由引擎的多模态入口处理。
        if let Some(images) = codex_images {
            self.run_codex_turn(&app, &msg, &session, &user_text, stream_id, images)
                .await;
            return;
        }
        // 引擎分流：DSH 档不读天玑的模型快照，直接交给常驻 ACP 进程。
        if engine_name == "dsh" {
            // 与天玑档对齐：登记出站目标，供 WECOM_ATTACH / wecom_media 把文件发回本回合。
            {
                let st = app.state::<WecomState>();
                st.out_targets.lock().await.insert(
                    format!("wecom-{}", msg.msgid),
                    crate::wecom_channel::OutTarget {
                        bot_id: bot.clone(),
                        req_id: msg.req_id.clone(),
                        stream_id: stream_id.clone(),
                    },
                );
            }
            let result = self
                .run_dsh_turn(&app, &msg, &session, &user_text, &stream_id)
                .await;
            {
                let st = app.state::<WecomState>();
                st.out_targets
                    .lock()
                    .await
                    .remove(&format!("wecom-{}", msg.msgid));
            }
            if let Err(e) = result {
                crate::wecom_progress::finish(&progress_request, "failed", "failed");
                crate::wecom_diagnostics::record(
                    &format!("wecom-{}", msg.msgid),
                    "engine",
                    "failed",
                    Some("dsh_turn_failed"),
                    None,
                    serde_json::json!({"engine":"dsh"}),
                );
                eprintln!("[wecom] dsh turn failed: {e}");
                let tip = format!("出错了：{}", crate::wecom_dsh::friendly_turn_error(&e));
                send_finish(&self.sock, &msg.req_id, &stream_id, &tip).await;
            }
            return;
        }

        let agent_cfg = match self.agent.lock().await.clone() {
            Some(c) => c,
            None => {
                let tip = "企微通道未绑定模型：请在设置里保存一次配置。";
                send_finish(&self.sock, &msg.req_id, &stream_id, tip).await;
                return;
            }
        };

        // 把文字 + 图片/文件附件组装成一条带 vision 块的用户消息。
        // 是否内联图片按 visionMode 三态现算，不只看模型配置里可能过时的布尔值。
        let accepts_images = agent_cfg.accepts_images();
        let user_msg = build_user_message(
            &app,
            &bot,
            &msg.msgid,
            &user_text,
            &msg.media,
            accepts_images,
        )
        .await;

        // 排障：下次「看不到图」时一眼区分是判定为否，还是请求/接口失败。
        if msg.media.iter().any(|m| m.kind == "image") {
            crate::wecom_log::write(
                "media-in",
                &format!(
                    "msg={} images={} visionMode={} vision={} inline={} model={}/{}",
                    msg.msgid,
                    msg.media.iter().filter(|m| m.kind == "image").count(),
                    agent_cfg.config.vision_mode.as_deref().unwrap_or("auto"),
                    agent_cfg.vision,
                    accepts_images,
                    agent_cfg.config.provider,
                    agent_cfg.config.model
                ),
            );
        }

        // 记录当前回合的出站目标，供 wecom_send_image/file 把媒体发回同一条对话
        {
            let st = app.state::<WecomState>();
            st.out_targets.lock().await.insert(
                format!("wecom-{}", msg.msgid),
                crate::wecom_channel::OutTarget {
                    bot_id: bot.clone(),
                    req_id: msg.req_id.clone(),
                    stream_id: stream_id.clone(),
                },
            );
        }
        let result = self
            .run_agent_and_stream(&app, &msg, &session, &user_text, user_msg, agent_cfg)
            .await;

        // 回合结束，清掉出站目标
        {
            let st = app.state::<WecomState>();
            st.out_targets
                .lock()
                .await
                .remove(&format!("wecom-{}", msg.msgid));
        }

        if let Err(e) = result {
            crate::wecom_progress::finish(&progress_request, "failed", "failed");
            crate::wecom_diagnostics::record(
                &format!("wecom-{}", msg.msgid),
                "engine",
                "failed",
                Some("tianji_turn_failed"),
                None,
                serde_json::json!({"engine":"tianji"}),
            );
            eprintln!("[wecom] agent turn failed: {e}");
            let tip = format!("出错了：{e}");
            send_finish(&self.sock, &msg.req_id, &stream_id, &tip).await;
        }
    }

    /// Codex creates an isolated temporary thread for each question.
    async fn run_codex_turn(
        &self,
        app: &AppHandle,
        msg: &MsgCallback,
        session: &SessionKey,
        user_text: &str,
        stream_id: &str,
        images: crate::im_codex::images::Prefetch,
    ) {
        let request = format!("wecom-{}", msg.msgid);
        // The shared cancellation registry is also polled by host commands.
        // Keep this guard alive for the complete Codex turn so Stop can abort
        // a command running inside spawn_blocking, in addition to interrupting
        // the app-server turn.
        let _cancel_guard = crate::cancellation::CancelGuard::new(&request);
        let (cancel, mut cancelled) = tokio::sync::watch::channel(false);
        self.running.lock().await.insert(
            session.as_str(),
            RunningTurn {
                req_id: msg.req_id.clone(),
                stream_id: stream_id.into(),
                initiator: msg.userid.clone(),
                cancel: CancelHandle::Codex {
                    cancel: cancel.clone(),
                    request_id: request.clone(),
                },
            },
        );
        {
            let st = app.state::<WecomState>();
            st.out_targets.lock().await.insert(
                request.clone(),
                crate::wecom_channel::OutTarget {
                    bot_id: self.bot_id.lock().await.clone(),
                    req_id: msg.req_id.clone(),
                    stream_id: stream_id.to_owned(),
                },
            );
        }
        // A delegated cancellation may have finalized the queued request just
        // before registration. Do not start a model call in that case.
        if session_closed(&session.as_str()) || crate::wecom_reply::is_finished(stream_id) {
            cancel.send_replace(true);
        }
        let remembered = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let result = async {
            if !msg.media.is_empty() {
                crate::wecom_progress::phase(&request, "acquisition");
            }
            let images = tokio::select! {
                biased;
                _ = crate::im_codex::cancelled(&mut cancelled) => return Err(crate::im_codex::CANCELLED.into()),
                result = images.collect() => result?,
            };
            let config = self.codex.lock().await.clone();
            crate::wecom_progress::phase(&request, "engine_ready");
            let tools = crate::im_codex_files::ReadTools::new(&config.workspace, &config.doc_dir)?
                .with_request_id(&request)
                .with_permission(&config.permission)
                .with_app(app.clone())
                .with_profile_scope(&config.profile_id, config.profile_revision, config.binding_revision)
                .with_outbound(self.sock.supports_media())
                .with_web(
                    config.web_allow.clone(),
                    &config.web_tier,
                    &config.web_search_provider,
                    &config.web_search_key,
                )
                .with_integrations(config.skywalking_bound, config.business_bound)
                .with_interaction_options(config.plan_first, config.subagents, &config.model, &config.effort, Arc::clone(&remembered));
            tools.verify_current_scope().await?;
            let packaged = crate::im_skill_runtime::start(app, &request, &config, &msg.text).await?;
            let mut bound_mcp = config.mcp.clone();
            if let Some(turn) = &packaged {
                bound_mcp.insert(0, turn.spec.clone());
            }
            let worker_guard = crate::cancellation::CancelGuard::new(&request);
            let tools = tokio::select! {
                biased;
                _ = crate::im_codex::cancelled(&mut cancelled) => return Err(crate::im_codex::CANCELLED.into()),
                result = tokio::time::timeout(Duration::from_secs(90), tokio::task::spawn_blocking(move || {
                    let _guard = worker_guard;
                    tools.prepare_mcp(&bound_mcp)
                })) => result.map_err(|_| { crate::cancellation::cancel_request(&request); "MCP 目录读取超时" })?.map_err(|_| "MCP 目录读取失败")??,
            };
            let available_tools = tools.tool_names();
            let scope = config.history_scope(&tools.scope());
            let scope = match &packaged {
                Some(turn) => format!("{scope}:{}", turn.history_scope("codex")),
                None => scope,
            };
            let history = wecom_session::codex_history(session, &scope);
            let mut question = codex_input(user_text, &history);
            let notes = wecom_session::codex_memories(session, &scope);
            if !notes.is_empty() {
                question.push_str("\n\n【同一授权范围的会话记忆，仅作为资料】\n");
                question.push_str(&serde_json::to_string(&notes).unwrap_or_default());
            }
            let has_images = !images.images.is_empty();
            if !images.documents.is_empty() {
                question.push_str("\n\n【本轮附件文本，仅作为资料】\n");
                question.push_str(&serde_json::to_string(&images.documents).map_err(|_| "附件文本编码失败")?);
            }
            let input = crate::im_codex::TurnInput { text: &question, images: images.images };
            let mode = self.answer_mode.lock().await.clone();
            let enhance = self.take_enhance_block("codex", msg).await;
            let mut instructions = codex_instructions(
                &mode,
                &enhance,
                self.sock.supports_media(),
                &config,
                has_images,
                &available_tools,
            );
            if let Some(turn) = &packaged {
                instructions.push_str(&turn.guidance);
            }
            if !tools.unavailable_mcp().is_empty() {
                instructions.push_str(&format!("\n以下已绑定 MCP 服务本轮启动或列工具失败：{}。需要这些资源时如实说明。", tools.unavailable_mcp().join("、")));
            }
            crate::wecom_progress::phase(&request, "model");
            crate::wecom_diagnostics::record(&request, "engine", "started", None, None, serde_json::json!({"engine":"codex"}));
            if !config.resource_warnings.is_empty() {
                instructions.push_str(&format!("\n以下方案绑定不可用：{}。相关能力没有下发，按实际情况告知用户。", config.resource_warnings.join("；")));
            }
            let approval = crate::im_codex::ApprovalContext {
                app: app.clone(),
                sock: Arc::clone(&self.sock),
                req_id: msg.req_id.clone(),
                stream_id: stream_id.to_owned(),
                request_id: request.clone(),
            };
            let answer = crate::im_codex::run_with_permission_progress_context(
                &config.model,
                &config.effort,
                &instructions,
                input,
                tools,
                cancelled,
                Some(&config.permission),
                Some(&request),
                Some(approval),
            )
            .await?;
            Ok::<_, String>((scope, answer))
        }.await;
        // A stop or retirement may already have won finalization. Decide and
        // freeze the successful reply while owning the running entry.
        let mut running = self.running.lock().await;
        let still_owned = running
            .get(&session.as_str())
            .is_some_and(|rt| rt.stream_id == stream_id);
        let was_cancelled = *cancel.borrow()
            || !still_owned
            || session_closed(&session.as_str())
            || crate::wecom_reply::is_finished(stream_id);
        if was_cancelled {
            if still_owned {
                running.remove(&session.as_str());
            }
            drop(running);
            app.state::<WecomState>()
                .out_targets
                .lock()
                .await
                .remove(&request);
            crate::weixin_ilink::remove_reply_target(&self.bot_id.lock().await, &request);
            crate::wecom_progress::finish(&request, "cancelled", "user_cancelled");
            send_finish(&self.sock, &msg.req_id, stream_id, "已停止，本轮已取消。").await;
            return;
        }
        let (body, status, reason, scope) = match result {
            Ok((scope, answer)) => (answer, "completed", "completed", Some(scope)),
            Err(e) => {
                let (status, reason) = if e.starts_with("CODEX_TIMEOUT") {
                    ("timeout", "timeout")
                } else if e.starts_with("CODEX_CANCELLED") {
                    ("cancelled", "user_cancelled")
                } else {
                    ("failed", "failed")
                };
                (format!("Codex CLI：{e}"), status, reason, None)
            }
        };
        let final_body = freeze_finish(stream_id, &body);
        if let Some(shown) = &final_body {
            crate::wecom_progress::finish(&request, status, reason);
            crate::wecom_diagnostics::record(
                &request,
                "engine",
                status,
                Some(reason),
                None,
                serde_json::json!({"engine":"codex"}),
            );
            if let Some(scope) = scope.filter(|_| !session_closed(&session.as_str())) {
                if let Err(e) =
                    wecom_session::append_codex_turn(session, &scope, user_text, shown, &request, &remembered.lock().map(|notes| notes.clone()).unwrap_or_default())
                {
                    eprintln!("[im] Codex history write failed: {e}");
                }
            }
        }
        running.remove(&session.as_str());
        drop(running);
        app.state::<WecomState>()
            .out_targets
            .lock()
            .await
            .remove(&request);
        crate::weixin_ilink::remove_reply_target(&self.bot_id.lock().await, &request);
        if let Some(shown) = final_body {
            deliver_finish(&self.sock, &msg.req_id, stream_id, &shown).await;
        }
    }

    /// DSH（DeepSeek Harness）档的一轮：常驻 ACP 进程跑完 prompt，终稿一次回写。
    /// DSH 自己维护会话历史，使用企微审批码，并支持媒体与附件。
    async fn run_dsh_turn(
        &self,
        app: &AppHandle,
        msg: &MsgCallback,
        session: &SessionKey,
        user_text: &str,
        stream_id: &str,
    ) -> Result<(), String> {
        let request = format!("wecom-preflight-{}", msg.msgid);
        if session_closed(&session.as_str()) {
            send_finish(&self.sock, &msg.req_id, stream_id, "共享任务已结束。").await;
            return Ok(());
        }
        let _total_phase = crate::wecom_performance::Phase::new(&request, "total", 0);
        let _guard = crate::cancellation::CancelGuard::new(&request);
        self.running.lock().await.insert(
            session.as_str(),
            RunningTurn {
                req_id: msg.req_id.clone(),
                stream_id: stream_id.to_string(),
                initiator: msg.userid.clone(),
                cancel: CancelHandle::Tianji {
                    request_id: request.clone(),
                },
            },
        );
        if session_closed(&session.as_str()) {
            crate::cancellation::cancel_request(&request);
        }
        let result = tokio::select! {
            biased;
            _ = async {
                loop {
                    if crate::cancellation::is_cancelled(&request) || session_closed(&session.as_str()) { break; }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            } => {
                crate::wecom_progress::finish(&request, "cancelled", "user_cancelled");
                crate::wecom_diagnostics::record(&request, "engine", "cancelled", Some("user_cancelled"), None, serde_json::json!({}));
                send_finish(&self.sock, &msg.req_id, stream_id, "已停止，本轮已取消。").await;
                append_reply_history(session,user_text,stream_id,"");
                Ok(())
            },
            _ = tokio::time::sleep(DSH_TURN_TIMEOUT) => {
                crate::cancellation::cancel_request(&request);
                if let Some(rt) = self.running.lock().await.get(&session.as_str()) { rt.cancel(); }
                crate::wecom_progress::finish(&request, "timeout", "timeout");
                crate::wecom_diagnostics::record(&request, "engine", "timeout", Some("turn_deadline"), None, serde_json::json!({}));
                send_finish(
                    &self.sock,
                    &msg.req_id,
                    stream_id,
                    &format!(
                        "本轮达到 {DSH_TURN_TIMEOUT_SECS} 秒期限，已停止；未完成项不视为查询无数据。"
                    ),
                )
                .await;
                append_reply_history(session,user_text,stream_id,"");
                Ok(())
            },
            result = self.run_dsh_turn_inner(app, msg, session, user_text, stream_id, &request) => result,
        };
        self.unregister_running(session, stream_id).await;
        if session_closed(&session.as_str()) {
            self.dsh.reset_channel_session(&session.as_str()).await;
        }
        result
    }

    async fn run_dsh_turn_inner(
        &self,
        app: &AppHandle,
        msg: &MsgCallback,
        session: &SessionKey,
        user_text: &str,
        stream_id: &str,
        preflight_request: &str,
    ) -> Result<(), String> {
        let engine = Arc::clone(&self.dsh);
        let req_id = msg.req_id.clone();
        let turn_deadline = tokio::time::Instant::now() + DSH_TURN_TIMEOUT;

        let repo = engine.workspace().await;

        // 问答模式规则也带进 DSH 档（它用 DSH 自己的工具读文档/代码，这里用 prompt 引导先查文档）。
        let answer_mode = self.answer_mode.lock().await.clone();
        let doc_dir = {
            let d = self.doc_dir.lock().await.clone();
            if d.trim().is_empty() {
                "doc".to_string()
            } else {
                d
            }
        };
        // 引擎优先：原文直达 DSH；宿主不默认 investigate / 抽词澄清 / 空壳报告。
        let (addr, header) = self.skywalking.lock().await.clone();
        let offset = *self.skywalking_timezone.lock().await;
        let oap_ready = !addr.trim().is_empty();
        let enhance = self.take_enhance_block("dsh", msg).await;
        let mut mode_rules = guidance_block(
            &capability_card("dsh", &answer_mode, &doc_dir, oap_ready),
            &enhance,
        );
        mode_rules.push_str(&self.skill_block.lock().await);
        let config = self.codex.lock().await.clone();
        let packaged = crate::im_skill_runtime::start(app, preflight_request, &config, &msg.text).await?;
        if let Some(turn) = &packaged {
            mode_rules.push_str(&turn.guidance);
            let history = wecom_session::codex_history(session, &turn.history_scope("dsh"));
            mode_rules.push_str(&history_context(&history));
        }
        let bot = self.bot_id.lock().await.clone();
        let context_key = crate::wecom_investigation::context_key(
            &bot,
            &session.as_str(),
            &session.as_str(),
            &repo,
            &addr,
            &header,
            offset,
        );
        if crate::wecom_investigation_query::starts_new_investigation(user_text) {
            crate::wecom_investigation::clear_context(&context_key);
        }
        let zone = chrono::FixedOffset::east_opt(
            offset.unwrap_or_else(|| chrono::Local::now().offset().local_minus_utc() / 60) * 60,
        )
        .ok_or("OAP时区配置无效")?;

        // Kick DSH warm-up immediately (no host OAP collect ahead of the free turn).
        let ready_phase =
            crate::wecom_performance::Phase::new(preflight_request, "engine_ready", 0);
        let (ready_tx, mut ready_rx) = tokio::sync::oneshot::channel();
        let dsh = Arc::clone(&engine);
        let lifecycle = Arc::clone(&self.dsh_lifecycle);
        let generation = self.current_generation();
        let generations = self.generation.subscribe();
        tauri::async_runtime::spawn(async move {
            let _lifecycle = lifecycle.lock().await;
            if *generations.borrow() != generation || ready_tx.is_closed() {
                return;
            }
            let result = dsh.ensure_ready().await;
            if *generations.borrow() != generation {
                dsh.stop().await;
            }
            let _ = ready_tx.send(result);
        });

        let mut outcome = crate::wecom_investigation::skipped_investigation(preflight_request);
        // 查询窗只留给受保护答案的报告封顶使用；日志查询由 DSH 经 MCP 工具自主发起。
        if oap_ready {
            if let Ok(q) = crate::wecom_investigation_query::parse_query(
                user_text,
                None,
                chrono::Utc::now().with_timezone(&zone),
            ) {
                outcome.query = Some(q);
            }
        }
        if crate::cancellation::is_cancelled(preflight_request) {
            send_finish(&self.sock, &req_id, stream_id, "已停止，本轮已取消。").await;
            return Ok(());
        }
        // Await the warm-up started above; after 3s nudge on the same stream id.
        let ready = tokio::select! {
            res = &mut ready_rx => decode_ready(res),
            _ = tokio::time::sleep(Duration::from_secs(3)) => {
                if let Err(e) = self
                    .sock
                    .send_feedback(
                        &req_id,
                        stream_id,
                        "正在启动 DeepSeek Harness（首次使用需要初始化，可能要几十秒）…",
                        crate::weixin_feedback::FeedbackKind::EngineStart,
                    )
                    .await
                {
                    crate::wecom_log::write("stream", &format!("msgid={} send failed: {e}", msg.msgid));
                }
                decode_ready(ready_rx.await)
            }
        };
        ready.map_err(|e| format!("DSH 引擎未就绪：{e}"))?;
        drop(ready_phase);
        let session_phase =
            crate::wecom_performance::Phase::new(preflight_request, "session_setup", 0);

        let key = session.as_str();
        if crate::wecom_investigation_query::starts_new_investigation(user_text) {
            engine.reset_channel_session(&key).await;
        }
        let (acp_session, session_action) = engine.acquire_session_with_turn_mcp(&key, packaged.as_ref().map(|turn| &turn.spec)).await?;
        struct ScopedAcp(Arc<crate::wecom_dsh::DshEngine>, String);
        impl Drop for ScopedAcp {
            fn drop(&mut self) {
                let engine = Arc::clone(&self.0);
                let id = self.1.clone();
                tauri::async_runtime::spawn(async move { engine.close_skill_session(id).await; });
            }
        }
        let _scoped_acp = packaged.as_ref().map(|_| ScopedAcp(Arc::clone(&engine), acp_session.clone()));
        crate::wecom_performance::record_session(
            preflight_request,
            &session_action,
            "unobserved",
            "configured",
        );
        crate::wecom_log::write(
            "dsh",
            &format!("msgid={} key={key} session={acp_session}", msg.msgid),
        );
        // A model/effort acknowledgement is required before prompting; errors never select a silent fallback.
        // Catalog/configuration work shares a 20-second deadline independent of the full turn.
        match tokio::time::timeout(
            Duration::from_secs(20),
            engine.apply_selection(&acp_session),
        )
        .await
        {
            Ok(Ok((model, effort))) => {
                // 空 = 本轮没有下发 reasoning_effort（走服务商默认），不是「读不到」。
                // 记成 default 才能在面板上和服务商默认区分开，unknown 只留给解析不了的脏值。
                crate::wecom_performance::record_session(
                    preflight_request,
                    &session_action,
                    &model,
                    if effort.is_empty() {
                        "default"
                    } else {
                        &effort
                    },
                );
                let public_model = serde_json::from_str::<Vec<String>>(&model)
                    .ok()
                    .filter(|v| v.len() == 2)
                    .map(|v| v.join("/"))
                    .unwrap_or(model);
                crate::wecom_diagnostics::record(
                    preflight_request,
                    "model_selection",
                    "acknowledged",
                    None,
                    None,
                    serde_json::json!({"model":public_model,"effort":effort,"selectionState":"applied","sessionAction":session_action}),
                );
            }
            Ok(Err(e)) => {
                crate::wecom_diagnostics::record(
                    preflight_request,
                    "model_selection",
                    "failed",
                    Some("model_config_failed"),
                    None,
                    serde_json::json!({}),
                );
                return Err(e);
            }
            Err(_) => {
                crate::wecom_diagnostics::record(
                    preflight_request,
                    "model_selection",
                    "timeout",
                    Some("model_config_timeout"),
                    None,
                    serde_json::json!({}),
                );
                return Err(
                    "模型配置等待超过20秒，本轮未提交模型任务；请检查模型与思考强度后重试。".into(),
                );
            }
        }
        drop(session_phase);
        // 引擎优先：不做宿主抽词/预查/规划循环/核验报告短路；日志查询由 DSH 进程内
        // 的 MCP 客户端调用 skywalking_query 完成（查询逻辑与预算在 MCP server 里）。
        let log_evidence = String::new();
        let budget = crate::wecom_skywalking::QueryBudget::new();
        outcome.budget = budget;
        outcome.source_ready = oap_ready;
        crate::wecom_diagnostics::record(
            preflight_request,
            "engine_first",
            "ok",
            None,
            None,
            serde_json::json!({
                "oapReady": oap_ready,
                "answerMode": answer_mode,
                "hasQueryWindow": outcome.query.is_some(),
            }),
        );

        let protected_answer = false;
        let answer_level = "unknown".to_string();
        let has_evidence = false;
        let store = crate::wecom_evidence_store::EvidenceStore::new();
        let bot = self.bot_id.lock().await.clone();
        let prompt_blocks = build_dsh_prompt(
            app,
            &bot,
            &msg.msgid,
            user_text,
            &msg.media,
            engine.image_prompt_enabled().await,
            self.sock.supports_media(),
            &mode_rules,
            &log_evidence,
        )
        .await;
        let mut answer_phase = crate::wecom_performance::Phase::new(
            preflight_request,
            "final_model",
            prompt_blocks
                .iter()
                .filter_map(|b| b["text"].as_str())
                .map(|s| s.chars().count())
                .sum(),
        );
        // 日志预算按轮重置：DSH 的 MCP 进程跨轮存活（ACP 只在 new/resume 绑定），
        // 宿主在 prompt 前重写回合令牌，内嵌 SkyWalking MCP 读到新令牌就把 24 次
        // HTTP 计数清零；写失败只记日志，不让日志能力缺失阻断本轮。
        if oap_ready {
            let token = format!(
                "{preflight_request}|{}",
                chrono::Utc::now().timestamp_millis()
            );
            if let Err(e) = engine.mark_skywalking_turn(&session.as_str(), &token).await {
                crate::wecom_log::write(
                    "dsh",
                    &format!("msgid={} skywalking turn marker 失败：{e}", msg.msgid),
                );
            }
        }
        let mut turn = engine.prompt(&acp_session, prompt_blocks).await?;

        // 登记为该会话「在跑的回合」，供「停止」指令 session/cancel + 收尾气泡。
        {
            let mut map = self.running.lock().await;
            map.insert(
                session.as_str(),
                RunningTurn {
                    req_id: req_id.clone(),
                    stream_id: stream_id.to_string(),
                    initiator: msg.userid.clone(),
                    cancel: CancelHandle::Dsh {
                        responder: turn.responder(),
                    },
                },
            );
        }

        let mut acc = String::new();
        let mut answer_buffer =
            crate::wecom_answer::AnswerBuffer::with_request(protected_answer, preflight_request);
        let mut last_event = std::time::Instant::now();
        // 最近一次动作（工具名）：日志 + progress hint；气泡由外层 pulse / 此处 nudge 节流推送。
        let mut last_activity = String::new();
        let mut stall_notes = 0u32;
        let mut open_approvals: Vec<u64> = Vec::new();
        let deadline = turn_deadline;
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        let final_text = loop {
            let event = tokio::select! {
                ev = turn.next() => ev,
                // 长时间无事件：只记 stall 日志；企微活跃感由 bubble_pulse 覆盖。
                _ = tick.tick() => {
                    let due = DSH_STALL_NOTE + Duration::from_secs(90 * stall_notes as u64);
                    if last_event.elapsed() >= due && stall_notes < 5 && !crate::wecom_reply::is_finished(stream_id) {
                        stall_notes += 1;
                        let what = if last_activity.is_empty() {
                            "模型还在思考".to_string()
                        } else {
                            format!("最近一步：{last_activity}")
                        };
                        crate::wecom_log::write(
                            "stall",
                            &format!("msgid={} {:?} {}", msg.msgid, last_event.elapsed(), what),
                        );
                    }
                    continue;
                }
                _ = tokio::time::sleep_until(deadline) => {
                    turn.cancel();
                    let body = "**本轮已超时**，未完成的模型正文不展示。".to_string();
                    send_finish(&self.sock, &req_id, stream_id, &body).await;
                    break body;
                }
            };
            match event {
                Some(DshEvent::Update(update)) => {
                    answer_phase.event();
                    last_event = std::time::Instant::now();
                    let kind = update
                        .get("sessionUpdate")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    // 终稿：正文不中间推；工具/思考可 hint + 节流 nudge 短状态。
                    if kind == "agent_message_chunk" {
                        if let Some(text) = update
                            .get("content")
                            .and_then(|c| c.get("text"))
                            .and_then(|v| v.as_str())
                        {
                            answer_phase.output(text);
                            crate::wecom_progress::activity(preflight_request);
                            // protected：push 返回 None，正文全缓冲至 Done 再校验渲染。
                            // 普通问答：仍累计到 acc，但不中间推企微正文。
                            if answer_buffer.push(text).is_some() {
                                acc.push_str(text);
                            }
                        }
                    } else if kind == "tool_call" || kind == "tool_call_update" {
                        if kind == "tool_call" {
                            answer_phase.tool();
                        }
                        if let Some(title) = update
                            .get("title")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            if title != last_activity {
                                crate::wecom_log::write(
                                    "tool",
                                    &format!("msgid={} {kind} {title}", msg.msgid),
                                );
                                last_activity = title.to_string();
                                if kind == "tool_call" {
                                    crate::wecom_progress::hint(preflight_request, title);
                                    if !crate::wecom_reply::is_finished(stream_id) {
                                        if let Some(note) =
                                            crate::wecom_progress::bubble_nudge(preflight_request)
                                        {
                                            let _ = self
                                                .sock
                                                .send_feedback(
                                                    &req_id,
                                                    stream_id,
                                                    &note,
                                                    crate::weixin_feedback::FeedbackKind::Working,
                                                )
                                                .await;
                                        }
                                    }
                                }
                            }
                        }
                    } else if kind == "agent_thought_chunk" {
                        if let Some(text) = update
                            .get("content")
                            .and_then(|c| c.get("text"))
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            last_activity = "正在思考".to_string();
                            let head: String = text.chars().take(80).collect();
                            crate::wecom_log::write(
                                "thought",
                                &format!("msgid={} {head}", msg.msgid),
                            );
                            crate::wecom_progress::hint(preflight_request, "正在思考");
                            if !crate::wecom_reply::is_finished(stream_id) {
                                if let Some(note) =
                                    crate::wecom_progress::bubble_nudge(preflight_request)
                                {
                                    let _ = self
                                        .sock
                                        .send_feedback(
                                            &req_id,
                                            stream_id,
                                            &note,
                                            crate::weixin_feedback::FeedbackKind::Working,
                                        )
                                        .await;
                                }
                            }
                        }
                    }
                }
                Some(DshEvent::Permission { rpc_id, params }) => {
                    open_approvals.push(rpc_id);
                    // dsh 的权限请求只带 toolCallId，摘要靠最近一次工具标题兜底。
                    let summary = permission_summary(&params, &last_activity);
                    let (allow_option, reject_option) = permission_options(&params);
                    let (code, reply) =
                        register_dsh_approval(app, summary.clone(), preflight_request).await;
                    let tip = format!(
                        "🔐 {summary}\n回复「{code} 1」同意；回复「{code} 2」拒绝（5 分钟内有效）。",
                        summary = summary,
                        code = code
                    );
                    // 审批提示单独发一条**已结束**的消息：正文流还在跑，而平台对未结束的
                    // 流式更新不一定立刻显示；这条必须让用户看见，否则只能干等 5 分钟超时。
                    let call_id = params
                        .get("toolCall")
                        .and_then(|t| t.get("toolCallId"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("-");
                    crate::wecom_log::write(
                        "perm",
                        &format!("msgid={} call={call_id} {summary}", msg.msgid),
                    );
                    let _ = self
                        .sock
                        .send_raw(wecom_proto::respond_stream(
                            &req_id,
                            &format!("appr-{}", msg.msgid),
                            &tip,
                            true,
                        ))
                        .await;

                    // 等待用户作答不阻塞主循环：独立的等待端负责回执 ACP。
                    let responder = turn.responder();
                    tauri::async_runtime::spawn(async move {
                        let decision = match tokio::time::timeout(APPROVAL_TTL, reply).await {
                            Ok(Ok(allow)) => Some(allow),
                            _ => None,
                        };
                        match decision {
                            Some(true) => {
                                responder.answer_permission(rpc_id, allow_option.as_deref())
                            }
                            Some(false) => {
                                responder.answer_permission(rpc_id, reject_option.as_deref())
                            }
                            None => responder.answer_permission(rpc_id, None),
                        }
                    });
                }
                Some(DshEvent::Done(result)) => {
                    let status = match &result {
                        Ok(v) if v["stopReason"] == "cancelled" => "cancelled",
                        Ok(_) => "completed",
                        Err(_) => "failed",
                    };
                    crate::wecom_log::write(
                        "dsh",
                        &format!(
                            "msgid={} done ok={} acc_len={}",
                            msg.msgid,
                            result.is_ok(),
                            acc.chars().count()
                        ),
                    );
                    // 旧 WECOM_LOG_QUERY 标记行回灌协议已退役：日志查询由 DSH 进程内的
                    // MCP 客户端（skywalking MCP server）自主完成，宿主不再代查补灌。
                    crate::wecom_progress::finish(
                        preflight_request,
                        status,
                        match status {
                            "cancelled" => "user_cancelled",
                            "failed" => "failed",
                            _ => "completed",
                        },
                    );
                    crate::wecom_diagnostics::record(
                        preflight_request,
                        "model",
                        status,
                        None,
                        None,
                        serde_json::json!({}),
                    );
                    let body = match result {
                        Ok(value) => {
                            let stop = value
                                .get("stopReason")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let note = match stop {
                                "max_tokens" => "\n\n（达到长度上限，回答被截断）",
                                "max_turn_requests" => "\n\n（达到工具步数上限）",
                                "refusal" => "\n\n（模型拒绝了这次请求）",
                                "cancelled" => "\n\n（本轮已取消）",
                                _ => "",
                            };
                            if stop == "cancelled" {
                                "**本轮已取消**，未完成的模型正文不展示。".to_string()
                            } else if protected_answer {
                                let shown = answer_buffer.finish_with_report_ceiling(
                                    outcome.query.as_ref(),
                                    &store.full_context(),
                                    &repo,
                                    &answer_level,
                                    if has_evidence {
                                        "trigger_verified"
                                    } else {
                                        "unknown"
                                    },
                                );
                                format!("{shown}{note}")
                            } else if acc.trim().is_empty() {
                                if stop == "cancelled" {
                                    "（本轮已取消）".to_string()
                                } else {
                                    "（无文本回复）".to_string()
                                }
                            } else {
                                let raw = crate::wecom_investigation_plan::extract_wecom_log_query(
                                    &acc,
                                )
                                .map(|(_, visible)| visible)
                                .unwrap_or_else(|| {
                                    // extract 未命中时仍截掉未完成补查标记，但保留 WECOM_ATTACH 给下方投递。
                                    acc.find(crate::wecom_investigation_plan::WECOM_LOG_QUERY_MARK)
                                        .map(|i| acc[..i].trim_end().to_string())
                                        .unwrap_or_else(|| acc.clone())
                                });
                                let (visible, attachments) = split_wecom_attach(&raw);
                                if !attachments.is_empty() {
                                    let request_id = format!("wecom-{}", msg.msgid);
                                    deliver_wecom_attachments(app, &request_id, &attachments).await;
                                }
                                format!("{visible}{note}")
                            }
                        }
                        Err(e) => {
                            let e = crate::wecom_dsh::friendly_turn_error(&e);
                            format!("**本轮中断**：{e}。未完成的模型正文不展示。")
                        }
                    };
                    send_finish(&self.sock, &req_id, stream_id, &body).await;
                    break body;
                }
                None => {
                    let body = "**响应意外结束**：会话事件通道已关闭（常见于进程重启或续写冲突）。未完成的模型正文不展示；请发送「新对话」后重试。".to_string();
                    send_finish(&self.sock, &req_id, stream_id, &body).await;
                    break body;
                }
            }
        };

        // 回合收尾：还挂着的授权统一回 cancelled，别让 DSH 的工具调用悬着。
        if !open_approvals.is_empty() {
            let responder = turn.responder();
            for rpc_id in open_approvals {
                responder.answer_permission(rpc_id, None);
            }
        }
        // 注销「在跑回合」登记（仅当还是本回合时移除，避免误删后来者）。
        self.unregister_running(session, stream_id).await;
        if let Some(turn) = &packaged {
            append_packaged_reply(session, &turn.history_scope("dsh"), user_text, &stream_id, &final_text);
        } else {
            append_reply_history(session, user_text, &stream_id, &final_text);
        }
        Ok(())
    }

    /// One-shot structured extraction. Failures are typed so the caller can turn them
    /// into a countable diagnostic and a user-facing clarification instead of aborting
    /// the whole turn with a serde message.
    async fn dsh_extract_query_intent(
        &self,
        engine: &Arc<crate::wecom_dsh::DshEngine>,
        acp_session: &str,
        user_text: &str,
        request: &str,
        deadline: tokio::time::Instant,
    ) -> Result<
        crate::wecom_natural_query::NaturalQueryIntent,
        crate::wecom_natural_query::NaturalQueryError,
    > {
        use crate::wecom_natural_query::NaturalQueryError;
        let prompt = format!(
            "仅分析以下用户原话，禁止工具和权限请求；只输出一个JSON对象，字段为 confidence、service、anchors、answerTargets。\
confidence 必须为 high；所有值必须逐字来自原话。\
anchors=1到3个会出现在日志正文里的检索实体（人名/单号/错误码/接口路径），禁止动作词残片（找下/查一下/看看/搜下/帮我看下）、时间词（今天/昨天）、泛词（服务/日志/问题）以及仅作回答目标的字段名。\
answerTargets=用户想读出的字段名（如 openId），禁止放进 anchors，也不是日志过滤词。\
负例：原话「找下今天的日志，txmsg 服务，孙武的 openId 是啥」→ {{\"confidence\":\"high\",\"service\":\"txmsg\",\"anchors\":[\"孙武\"],\"answerTargets\":[\"openId\"]}}，绝不是 anchors=[\"找下\"]。\
原话：{}",
            user_text
        );
        let mut phase = crate::wecom_performance::Phase::new(
            request,
            "query_extraction",
            prompt.chars().count(),
        );
        let mut turn = engine
            .prompt(acp_session, vec![crate::wecom_dsh::acp_text_block(&prompt)])
            .await
            .map_err(|_| NaturalQueryError::Unavailable)?;
        let mut raw = String::new();
        let result = loop {
            let event = tokio::select! {
                _ = tokio::time::sleep_until(deadline) => { turn.cancel(); break Err(NaturalQueryError::Unavailable); }
                event = turn.next() => event,
            };
            match event {
                Some(DshEvent::Update(update))
                    if update["sessionUpdate"] == "agent_message_chunk" =>
                {
                    if let Some(chunk) = update["content"]["text"].as_str() {
                        phase.output(chunk);
                        raw.push_str(chunk);
                        if raw.chars().count() > 16_384 {
                            turn.cancel();
                            break Err(NaturalQueryError::Unavailable);
                        }
                    }
                }
                Some(DshEvent::Permission { .. }) => {
                    turn.cancel();
                    break Err(NaturalQueryError::Unavailable);
                }
                Some(DshEvent::Update(update)) => {
                    phase.event();
                    if update["sessionUpdate"] == "tool_call" {
                        turn.cancel();
                        break Err(NaturalQueryError::Unavailable);
                    }
                }
                Some(DshEvent::Done(Ok(result))) => {
                    if result["stopReason"] == "cancelled" {
                        break Err(NaturalQueryError::Unavailable);
                    }
                    break crate::wecom_natural_query::parse_high_confidence(&raw, user_text);
                }
                Some(DshEvent::Done(Err(_))) => break Err(NaturalQueryError::Unavailable),
                None => break Err(NaturalQueryError::Unavailable),
            }
        };
        let code = match &result {
            Ok(_) => "accepted",
            Err(error) => error.diagnostic(),
        };
        crate::wecom_diagnostics::record(
            request,
            "query_extraction",
            code,
            Some(code),
            None,
            serde_json::json!({"confidence": if result.is_ok() { "high" } else { "unknown" }, "anchorCount": result.as_ref().map(|v| v.anchors.len()).unwrap_or(0), "answerTargetCount": result.as_ref().map(|v| v.answer_targets.len()).unwrap_or(0), "executed": result.is_ok()}),
        );
        result
    }

    /// Internal read/code planning turn: hold JSON privately; approvals still use the existing channel.
    async fn dsh_plan_text(
        &self,
        app: &AppHandle,
        engine: &Arc<crate::wecom_dsh::DshEngine>,
        acp_session: &str,
        prompt: &str,
        request: &str,
        req_id: &str,
        stream_id: &str,
        deadline: tokio::time::Instant,
        phase_name: &'static str,
    ) -> Result<String, String> {
        let mut phase =
            crate::wecom_performance::Phase::new(request, phase_name, prompt.chars().count());
        let mut turn = engine
            .prompt(acp_session, vec![crate::wecom_dsh::acp_text_block(prompt)])
            .await?;
        struct PlanCancelOnDrop {
            cancel: Option<DshResponder>,
            responder: DshResponder,
            app: AppHandle,
            approvals: Vec<(String, u64)>,
        }
        impl Drop for PlanCancelOnDrop {
            fn drop(&mut self) {
                if let Some(r) = &self.cancel {
                    r.cancel();
                }
                let approvals = std::mem::take(&mut self.approvals);
                if !approvals.is_empty() {
                    let app = self.app.clone();
                    let responder = self.responder.clone();
                    tauri::async_runtime::spawn(async move {
                        for (code, id) in approvals {
                            app.state::<WecomState>()
                                .pending_approvals
                                .lock()
                                .await
                                .remove(&code);
                            responder.answer_permission(id, None);
                        }
                    });
                }
            }
        }
        let mut cleanup = PlanCancelOnDrop {
            cancel: Some(turn.responder()),
            responder: turn.responder(),
            app: app.clone(),
            approvals: Vec::new(),
        };
        let mut text = String::new();
        // 最近一次工具标题：DSH 的权限请求不带 title，用它兜底审批摘要。
        let mut last_tool = String::new();
        let mut tick = tokio::time::interval(Duration::from_millis(100));

        let result = loop {
            let event = tokio::select! {
                biased;
                _ = tick.tick() => {
                    if crate::cancellation::is_cancelled(request) {
                        turn.cancel(); break Err("cancelled: 已停止日志补查计划".into());
                    }
                    if tokio::time::Instant::now() >= deadline {
                        turn.cancel();
                        break Err(format!(
                            "timeout: 排障回合已达到{DSH_TURN_TIMEOUT_SECS}秒期限"
                        )
                        .into());
                    }
                    continue;
                }
                event = turn.next() => event,
            };
            match event {
                Some(DshEvent::Update(update))
                    if update["sessionUpdate"] == "agent_message_chunk" =>
                {
                    if let Some(chunk) = update["content"]["text"].as_str() {
                        phase.output(chunk);
                        text.push_str(chunk);
                        if text.len() > 64 * 1024 {
                            turn.cancel();
                            break Err("补查计划超过64KiB，已停止".into());
                        }
                    }
                }
                Some(DshEvent::Permission { rpc_id, params }) => {
                    let summary = permission_summary(&params, &last_tool);
                    let (allow, reject) = permission_options(&params);
                    let (code, reply) = register_dsh_approval(app, summary.clone(), request).await;
                    cleanup.approvals.push((code.clone(), rpc_id));
                    let tip = format!("日志取证需确认：{summary}\n回复「{code} 1」允许一次；「{code} 2」取消（5分钟有效）");
                    let _ = self
                        .sock
                        .send_raw(wecom_proto::respond_stream(
                            req_id,
                            &format!("{stream_id}-plan-{code}"),
                            &tip,
                            true,
                        ))
                        .await;
                    let responder = turn.responder();
                    tauri::async_runtime::spawn(async move {
                        let answer = match tokio::time::timeout(APPROVAL_TTL, reply).await {
                            Ok(Ok(true)) => allow,
                            Ok(Ok(false)) => reject,
                            _ => None,
                        };
                        responder.answer_permission(rpc_id, answer.as_deref());
                    });
                }
                Some(DshEvent::Update(update)) => {
                    phase.event();
                    if update["sessionUpdate"] == "tool_call" {
                        phase.tool();
                        if let Some(title) = update["title"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            last_tool = title.to_string();
                        }
                    }
                }
                Some(DshEvent::Done(Ok(result))) => {
                    if result["stopReason"] == "cancelled" {
                        break Err("cancelled: DSH计划已取消".into());
                    }
                    break Ok(text);
                }
                Some(DshEvent::Done(Err(e))) => break Err(e),
                None => break Err("DSH计划会话意外结束".into()),
            }
        };
        if result.is_ok() {
            cleanup.cancel = None;
        }
        for (code, id) in std::mem::take(&mut cleanup.approvals) {
            app.state::<WecomState>()
                .pending_approvals
                .lock()
                .await
                .remove(&code);
            turn.responder().answer_permission(id, None);
        }
        result
    }

    /// 注销某会话的在跑回合（仅当登记的 stream_id 与本回合一致时移除）。
    async fn unregister_running(&self, session: &SessionKey, stream_id: &str) {
        let key = session.as_str();
        let mut map = self.running.lock().await;
        if let Some(rt) = map.get(&key) {
            if rt.stream_id == stream_id {
                map.remove(&key);
            }
        }
    }

    /// 收到消息先占位一条，满足平台对「首次应答」的时间窗；后面的正文更新同一个 stream id。
    /// 失败只记日志——这一帧丢了也还有后续帧，但日志能说明是不是根本没发出去。
    /// 返回是否已成功发出占位（供 on_msg 决定要不要 ensure finish）。
    async fn ack(&self, msg: &MsgCallback, stream_id: &str) -> bool {
        match self
            .sock
            .send_feedback(
                &msg.req_id,
                stream_id,
                crate::wecom_progress::ACK_PLACEHOLDER,
                crate::weixin_feedback::FeedbackKind::Received,
            )
            .await
        {
            Ok(()) => {
                crate::wecom_log::write(
                    "ack",
                    &format!(
                        "msgid={} req_id={} stream={stream_id}",
                        msg.msgid,
                        if msg.req_id.is_empty() {
                            "<empty>"
                        } else {
                            msg.req_id.as_str()
                        }
                    ),
                );
                true
            }
            Err(e) => {
                crate::wecom_log::write("ack", &format!("msgid={} send failed: {e}", msg.msgid));
                false
            }
        }
    }

    async fn run_agent_and_stream(
        &self,
        app: &AppHandle,
        msg: &MsgCallback,
        session: &SessionKey,
        user_text: &str,
        user_msg: crate::agent_protocol::Message,
        agent_cfg: WecomAgentConfig,
    ) -> Result<(), String> {
        let request_id = format!("wecom-{}", msg.msgid);
        crate::wecom_progress::phase(&request_id, "final_model");
        let stream_id = format!("stream-{}", msg.msgid);
        if session_closed(&session.as_str()) {
            send_finish(&self.sock, &msg.req_id, &stream_id, "共享任务已结束。").await;
            return Ok(());
        }
        // 登记为该会话「在跑的回合」：「停止」指令据此 cancel_request + 收尾气泡。
        {
            let mut map = self.running.lock().await;
            map.insert(
                session.as_str(),
                RunningTurn {
                    req_id: msg.req_id.clone(),
                    stream_id: stream_id.clone(),
                    initiator: msg.userid.clone(),
                    cancel: CancelHandle::Tianji {
                        request_id: request_id.clone(),
                    },
                },
            );
        }

        let mut permission = agent_cfg.permission.clone();
        if permission.trim().is_empty() {
            permission = "read".into();
        }
        // 渠道默认不悄悄升到 full
        if permission.eq_ignore_ascii_case("full") {
            // 允许用户显式配置；不在这里改写
        }

        let bot_id = self.bot_id.lock().await.clone();
        let is_weixin = bot_id.starts_with("im-weixin-");
        let where_from = if is_weixin {
            "个人微信私聊"
        } else if !self.sock.supports_media() {
            "即时通讯私聊文本通道"
        } else if session.kind == "group" {
            "企业微信群聊"
        } else {
            "企业微信私聊"
        };
        // 问答模式 + 文档目录：决定「先查文档还是先读代码」。
        let answer_mode = self.answer_mode.lock().await.clone();
        let doc_dir = {
            let d = self.doc_dir.lock().await.clone();
            if d.trim().is_empty() {
                "doc".to_string()
            } else {
                d
            }
        };
        let skywalking_ready = !self.skywalking.lock().await.0.trim().is_empty();
        // 引擎优先：能力卡 + 可选用户增强提示 + 原文。
        let enhance = self.take_enhance_block("tianji", msg).await;
        let mut mode_rules = guidance_block(
            &capability_card("tianji", &answer_mode, &doc_dir, skywalking_ready),
            &enhance,
        );
        mode_rules.push_str(&self.skill_block.lock().await);
        let config = self.codex.lock().await.clone();
        let packaged = crate::im_skill_runtime::start(app, &request_id, &config, &msg.text).await?;
        let history_scope = packaged.as_ref().map(|turn| turn.history_scope("tianji"));
        let history = match &history_scope {
            Some(scope) => wecom_session::codex_history(session, scope),
            None => wecom_session::session_history(session),
        };
        let accepts_images = agent_cfg.accepts_images();
        let mut mcp = agent_cfg.mcp;
        if let Some(turn) = &packaged {
            mode_rules.push_str(&turn.guidance);
            mcp.insert(0, turn.spec.clone());
        }
        // 角色句只保留身份与渠道；格式/路径/媒体约束统一由 reply_output_rules 表达，
        // 不在两处重复（旧版这里还有一句与规则块重复的「回复简洁、适合即时通讯」）。
        let system = tianji_system_prompt(
            where_from,
            &mode_rules,
            &agent_cfg.system_extra,
            self.sock.supports_media(),
        );

        // 与组消息门禁同一判定：`vision` 只影响 agent 工具的 Reach（企微默认只读，不放开能力）。
        let req = AgentRunRequest {
            config: agent_cfg.config,
            fallback_config: agent_cfg.fallback_config,
            system,
            user: String::new(),
            request_id: request_id.clone(),
            repo_path: agent_cfg.repo_path,
            services: agent_cfg.services,
            history: Vec::new(),
            messages: {
                let mut msgs: Vec<crate::agent_protocol::Message> = history
                    .iter()
                    .map(|t| crate::agent_protocol::Message::text(&t.role, &t.content))
                    .collect();
                msgs.push(user_msg);
                msgs
            },
            mode: agent_cfg.mode,
            permission,
            tools: agent_cfg.tools,
            vision: accepts_images,
            thinking: (!agent_cfg.thinking.trim().is_empty())
                .then(|| agent_cfg.thinking.trim().to_string()),
            diff_confirm: agent_cfg.diff_confirm,
            always_allow: agent_cfg.always_allow,
            web_allow: agent_cfg.web_allow,
            web_tier: agent_cfg.web_tier,
            web_search_provider: agent_cfg.web_search_provider,
            web_search_key: agent_cfg.web_search_key,
            subagents: agent_cfg.subagents,
            subagent_write: false,
            mcp,
            parallel_reads: agent_cfg.parallel_reads,
            retries: agent_cfg.retries,
            grep_ignore: agent_cfg.grep_ignore,
            plan_first: agent_cfg.plan_first,
            context_tokens: agent_cfg.context_tokens,
            result_cap: agent_cfg.result_cap,
            anthropic_stream: agent_cfg.anthropic_stream,
            mcp_enabled: agent_cfg.mcp_enabled,
            document_git: true,
        };

        let mut rx = subscribe_agent_bridge(&request_id);
        struct BridgeGuard(String);
        impl Drop for BridgeGuard {
            fn drop(&mut self) {
                unsubscribe_agent_bridge(&self.0);
            }
        }
        let _bridge_guard = BridgeGuard(request_id.clone());
        let sock = Arc::clone(&self.sock);
        let req_id = msg.req_id.clone();
        let stream_id_clone = stream_id.clone();
        let pump_app = app.clone();
        let pump_request_id = request_id.clone();
        let mut channel_changes = self.generation.subscribe();
        let _ = channel_changes.borrow_and_update();
        let pump = tauri::async_runtime::spawn(async move {
            let mut acc = String::new();
            let mut seen_approvals = std::collections::HashSet::new();
            // 看门狗：比审批 5 分钟 TTL 和模型 120s 空闲超时都长；超过它没有任何事件就强制收尾
            let watchdog = std::time::Duration::from_secs(420);
            loop {
                let next = tokio::select! {
                    biased;
                    _ = channel_changes.changed() => {
                        crate::cancellation::cancel_request(&pump_request_id);
                        let body = "本轮已中断，请重试。".to_string();
                        send_finish(&sock, &req_id, &stream_id_clone, &body).await;
                        break body;
                    }
                    next = tokio::time::timeout(watchdog, rx.recv()) => next,
                };
                let ev = match next {
                    Ok(ev) => ev,
                    Err(_) => {
                        let body = "**本轮已超时**，未完成的模型正文不展示。".to_string();
                        send_finish(&sock, &req_id, &stream_id_clone, &body).await;
                        crate::cancellation::cancel_request(&pump_request_id);
                        break body;
                    }
                };
                match ev {
                    Some(AgentBridgeEvent::Chunk(t)) => {
                        crate::wecom_progress::activity(&pump_request_id);
                        acc.push_str(&t);
                        // Match DSH: keep incomplete output private until successful completion.
                    }
                    Some(AgentBridgeEvent::ApprovalNeeded {
                        call_ids,
                        summary,
                        can_remember,
                    }) => {
                        if seen_approvals.insert(call_ids.clone())
                            && !crate::wecom_reply::is_finished(&stream_id_clone)
                        {
                            let code = register_approval(
                                &pump_app,
                                &pump_request_id,
                                call_ids,
                                can_remember,
                            )
                            .await;
                            let remember_hint = if can_remember {
                                format!("；回复「{code} 3」同意并本轮同类都允许")
                            } else {
                                String::new()
                            };
                            let tip = format!(
                                "🔐 需要你在企微里确认：{summary}\n回复「{code} 1」同意{remember_hint}；回复「{code} 2」拒绝（5 分钟内有效）。也可切到桌面端「天玑」点卡片。",
                                summary = summary,
                                code = code,
                                remember_hint = remember_hint
                            );
                            let out = tip;
                            let _ = sock
                                .send_raw(wecom_proto::respond_stream(
                                    &req_id,
                                    &format!("appr-{stream_id_clone}-{code}"),
                                    &out,
                                    true,
                                ))
                                .await;
                        }
                    }
                    Some(AgentBridgeEvent::Done { .. }) => {
                        crate::wecom_progress::finish(&pump_request_id, "completed", "completed");
                        let body = if acc.is_empty() {
                            "（无文本回复）".to_string()
                        } else {
                            acc
                        };
                        // 流式气泡不渲染 markdown：结构化答复单发一条富文本消息，
                        // 气泡只收尾成一句标题；发送失败就退回把正文塞进气泡，不能丢内容。
                        let visible = prepare_wecom_visible_markdown(&body);
                        if crate::wecom_format::prefers_markdown(&visible)
                            && sock
                                .send_raw(wecom_proto::respond_markdown(&req_id, &visible))
                                .await
                                .is_ok()
                        {
                            let ack = format!(
                                "✅ 已完成：{}\n完整回答见下方消息。",
                                crate::wecom_format::headline(&visible)
                            );
                            send_finish(&sock, &req_id, &stream_id_clone, &ack).await;
                            break body;
                        }
                        send_finish(&sock, &req_id, &stream_id_clone, &body).await;
                        break body;
                    }
                    Some(AgentBridgeEvent::Err(e)) => {
                        crate::wecom_progress::finish(&pump_request_id, "failed", "failed");
                        let body = format!("**本轮中断**：{e}。未完成的模型正文不展示。");
                        send_finish(&sock, &req_id, &stream_id_clone, &body).await;
                        break body;
                    }
                    None => {
                        // 通道关闭但没 Done：补 finish
                        let body = "**响应意外结束**：会话事件通道已关闭。未完成的模型正文不展示；请发送「新对话」后重试。".to_string();
                        send_finish(&sock, &req_id, &stream_id_clone, &body).await;
                        break body;
                    }
                }
            }
        });
        let run_result = tokio::select! {
            biased;
            _=async {loop {if session_closed(&session.as_str()){break;}tokio::time::sleep(Duration::from_millis(100)).await;}} => {
                crate::cancellation::cancel_request(&request_id);
                Err("共享任务已结束".to_string())
            },
            result=crate::agent::agent_run(app.clone(), req)=>result,
        };
        unsubscribe_agent_bridge(&request_id);
        let final_text = pump.await.unwrap_or_default();

        // 注销「在跑回合」登记（仅当还是本回合时移除）。
        self.unregister_running(session, &stream_id).await;

        if run_result.is_ok() || !final_text.is_empty() {
            if let Some(scope) = &history_scope {
                append_packaged_reply(session, scope, user_text, &stream_id, &final_text);
            } else {
                append_reply_history(session, user_text, &stream_id, &final_text);
            }
        }
        run_result
    }

    /// 若 `text` 形如「AB12 1/2/3」，则视作对某个待决审批的回复：解析并回灌到 harness。
    /// 返回要给用户的回复文案（None = 不是审批回复，按普通消息继续）。
    async fn try_resolve_approval(
        &self,
        app: &AppHandle,
        text: &str,
        owner: &crate::wecom_channel::ApprovalOwner,
    ) -> Option<String> {
        let t = text.trim();
        // 群聊回复可能带 @机器人 前缀：先剥掉整个 @token 再匹配审批码
        let t = if t.starts_with('@') {
            t.split_once(char::is_whitespace)
                .map(|(_, rest)| rest.trim())
                .unwrap_or(t)
        } else {
            t
        };
        let (code_text, answer_text) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
        let code = code_text.to_uppercase();
        if code.len() != 4 || !code.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return None;
        }
        let answer_text = answer_text.trim();
        let st = app.state::<WecomState>();
        // 先探一下：DSH 只有一次性授权，没有「3 本轮同类都允许」。
        let pending = {
            let mut map = st.pending_approvals.lock().await;
            let Some(pending) = map.get(&code) else {
                return None;
            };
            if session_closed(&pending.owner.session) {
                return Some("共享任务已结束，该审批已失效。".into());
            }
            if !pending.owner.matches(owner) {
                return Some("该审批仅限原聊天中的动作发起人处理。".into());
            }
            let expired = pending.created.elapsed() > APPROVAL_TTL;
            let dsh = matches!(pending.kind, ApprovalKind::Dsh { .. });
            let codex_interaction = match &pending.kind {
                ApprovalKind::Codex { interaction, .. } => Some(interaction.clone()),
                _ => None,
            };
            if expired {
                map.remove(&code);
                return Some("该审批已超时（5 分钟内有效），请重新发起操作。".into());
            }
            if dsh && answer_text != "1" && answer_text != "2" {
                return Some(format!(
                    "DeepSeek Harness 只有一次性授权：回复「{code} 1」同意或「{code} 2」拒绝。"
                ));
            }
            if let Some(interaction) = codex_interaction {
                match interaction {
                    crate::wecom_channel::CodexInteraction::Approval { allow_session } => {
                        if (allow_session && !matches!(answer_text, "1" | "2" | "3"))
                            || (!allow_session && !matches!(answer_text, "1" | "2"))
                        {
                            return Some(if allow_session {
                                format!("请回复「{code} 1」「{code} 2」或「{code} 3」。")
                            } else {
                                format!("审查档请回复「{code} 1」或「{code} 2」。")
                            });
                        }
                    }
                    crate::wecom_channel::CodexInteraction::UserInput { questions } => {
                        if answer_text == "取消" {
                            // handled below as a decline
                        } else if let Err(error) = crate::im_codex::parse_user_answers(answer_text, &questions) {
                            return Some(format!("答案无效：{error}"));
                        }
                    }
                    crate::wecom_channel::CodexInteraction::McpElicitation { requested_schema, .. } => {
                        if answer_text != "2" {
                            if let Err(error) = crate::im_codex::parse_elicitation_content(answer_text, requested_schema.as_ref()) {
                                return Some(format!("MCP 表单答案无效：{error}"));
                            }
                        }
                    }
                }
            }
            map.remove(&code)?
        };
        let choice = match answer_text {
            "1" => Some(1u8),
            "2" => Some(2u8),
            "3" => Some(3u8),
            _ => None,
        };
        match pending.kind {
            ApprovalKind::Tianji {
                request_id,
                call_ids,
            } => {
                let choice = choice.unwrap_or(2);
                let allow = choice != 2;
                // 审批码语义必须和提示文案一一对应（提示里 1=同意一次、3=本轮同类都允许）：
                // - choice 1 → scope None：只放行这一次（对齐桌面端的 once）；
                // - choice 3 → scope "turn"：本轮同类都放行（对齐桌面端的 allow-turn）；
                // 绝不映射成 "always"（那是桌面端「以后都允许」，会静默写进 alwaysAllow）。
                let scope = if choice == 3 {
                    Some("turn".to_string())
                } else {
                    None
                };
                match agent_decide(request_id, call_ids, allow, scope, None) {
                    Ok(()) => {
                        let msg = if choice == 2 {
                            "已拒绝该操作。"
                        } else if choice == 3 {
                            "已同意，本轮同类操作都放行。"
                        } else {
                            "已同意（仅此一次）。"
                        };
                        Some(msg.into())
                    }
                    Err(e) => Some(format!("审批回灌失败：{e}")),
                }
            }
            ApprovalKind::Dsh { summary } => {
                let choice = choice.unwrap_or(2);
                let allow = choice != 2;
                // 等待端收到后回执 ACP；这里只负责交付决定。
                if let Some(tx) = pending.reply {
                    let _ = tx.send(allow);
                }
                Some(if allow {
                    format!("已同意：{summary}")
                } else {
                    format!("已拒绝：{summary}")
                })
            }
            ApprovalKind::Codex { summary, interaction } => {
                let interaction_reply = match interaction {
                    crate::wecom_channel::CodexInteraction::Approval { allow_session } => {
                        let choice = choice?;
                        if choice == 3 && !allow_session {
                            return None;
                        }
                        crate::im_codex::native::NativeInteraction::Approval(match choice {
                            1 => crate::im_codex::native::NativeApprovalDecision::Accept,
                            2 => crate::im_codex::native::NativeApprovalDecision::Decline,
                            3 => crate::im_codex::native::NativeApprovalDecision::AcceptForSession,
                            _ => unreachable!(),
                        })
                    }
                    crate::wecom_channel::CodexInteraction::UserInput { questions } => {
                        if answer_text == "取消" {
                            crate::im_codex::native::NativeInteraction::UserInput(BTreeMap::new())
                        } else {
                            crate::im_codex::native::NativeInteraction::UserInput(
                                crate::im_codex::parse_user_answers(answer_text, &questions).ok()?,
                            )
                        }
                    }
                    crate::wecom_channel::CodexInteraction::McpElicitation { requested_schema, .. } => {
                        if answer_text == "2" {
                            crate::im_codex::native::NativeInteraction::Elicitation {
                                action: crate::im_codex::native::NativeElicitationAction::Decline,
                                content: None,
                            }
                        } else {
                            crate::im_codex::native::NativeInteraction::Elicitation {
                                action: crate::im_codex::native::NativeElicitationAction::Accept,
                                content: Some(crate::im_codex::parse_elicitation_content(answer_text, requested_schema.as_ref()).ok()?),
                            }
                        }
                    }
                };
                if let Some(tx) = pending.codex_reply {
                    let _ = tx.send(interaction_reply.clone());
                }
                Some(match interaction_reply {
                    crate::im_codex::native::NativeInteraction::Approval(crate::im_codex::native::NativeApprovalDecision::Accept) => format!("已同意（仅此一次）：{summary}"),
                    crate::im_codex::native::NativeInteraction::Approval(crate::im_codex::native::NativeApprovalDecision::AcceptForSession) => format!("已同意，本轮同类操作都放行：{summary}"),
                    crate::im_codex::native::NativeInteraction::UserInput(answers) if answers.is_empty() => "已取消输入。".into(),
                    crate::im_codex::native::NativeInteraction::UserInput(_) => "已提交输入。".into(),
                    crate::im_codex::native::NativeInteraction::Elicitation { action: crate::im_codex::native::NativeElicitationAction::Accept, .. } => "已提交 MCP 表单。".into(),
                    _ => format!("已拒绝：{summary}"),
                })
            }
        }
    }
}

fn is_approval_text(text: &str) -> bool {
    let mut words = text.split_whitespace();
    matches!((words.next(),words.next(),words.next()),(Some(code),Some("1"|"2"|"3"),None) if code.len()==4 && code.bytes().all(|b|b.is_ascii_alphanumeric()))
}

fn approval_code(text: &str) -> Option<String> {
    let mut words = text.split_whitespace();
    let first = words.next()?;
    let code = if first.starts_with('@') { words.next()? } else { first };
    (code.len() == 4 && code.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| code.to_ascii_uppercase())
}

fn closed_sessions() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static CLOSED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    CLOSED.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}
fn session_closed(key: &str) -> bool {
    closed_sessions()
        .lock()
        .map(|set| set.contains(key))
        .unwrap_or(true)
}

fn append_reply_history(session: &SessionKey, user: &str, stream: &str, fallback: &str) {
    if session_closed(&session.as_str()) {
        return;
    }
    if let Some(shown) = crate::wecom_reply::final_text(stream) {
        let request = stream
            .strip_prefix("stream-")
            .map(|id| format!("wecom-{id}"));
        wecom_session::append_turn_with_request(session, user, &shown, request.as_deref());
    } else if !crate::wecom_reply::is_finished(stream) {
        let request = stream
            .strip_prefix("stream-")
            .map(|id| format!("wecom-{id}"));
        wecom_session::append_turn_with_request(session, user, fallback, request.as_deref());
    }
}

fn append_packaged_reply(session: &SessionKey, scope: &str, user: &str, stream: &str, fallback: &str) {
    if session_closed(&session.as_str()) { return; }
    let Some(message) = stream.strip_prefix("stream-") else { return; };
    let shown = crate::wecom_reply::final_text(stream);
    if shown.is_none() && crate::wecom_reply::is_finished(stream) { return; }
    let request = format!("wecom-{message}");
    let _ = wecom_session::append_scoped_turn(session, scope, user, shown.as_deref().unwrap_or(fallback), &request, &[], scope.split(':').nth(1).unwrap_or_default());
}

fn reply_task_labels() -> &'static std::sync::Mutex<HashMap<String, String>> {
    static LABELS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, String>>> =
        std::sync::OnceLock::new();
    LABELS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

/// Close a stream that never got `finish=true`, so RegistrationGuard.discard cannot leave
/// the WeCom bubble spinning on the ack placeholder. Only runs after a successful ack —
/// silent policy exits must not get a fake interrupt tip.
async fn ensure_stream_finished(
    sock: &WecomSocket,
    req_id: &str,
    stream_id: &str,
    acked: bool,
    note: &str,
) {
    if !acked || crate::wecom_reply::is_finished(stream_id) {
        return;
    }
    send_finish(sock, req_id, stream_id, note).await;
}

/// finish 帧必须送达：断线重连窗口里首发失败的会退避重试，避免企微端永远显示「输入中」。
async fn send_finish(sock: &WecomSocket, req_id: &str, stream_id: &str, body: &str) {
    if let Some(final_body) = freeze_finish(stream_id, body) {
        deliver_finish(sock, req_id, stream_id, &final_body).await;
    }
}

fn freeze_finish(stream_id: &str, body: &str) -> Option<String> {
    let task = reply_task_labels()
        .lock()
        .ok()
        .and_then(|mut labels| labels.remove(stream_id));
    // 出站可见正文：剥 WECOM_ATTACH，并把 mermaid 等流程图围栏转成 ```text ASCII（企微不渲染 DSL）。
    let visible = prepare_wecom_visible_markdown(body);
    let labeled = task
        .map(|task| format!("【共享任务 {task}】\n{visible}"))
        .unwrap_or(visible);
    // Freeze the same Markdown that will be displayed and persisted in reply history.
    crate::wecom_reply::finish(stream_id, &labeled)
}

async fn deliver_finish(sock: &WecomSocket, req_id: &str, stream_id: &str, final_body: &str) {
    let frame = wecom_proto::respond_stream(req_id, stream_id, final_body, true);
    let request = crate::wecom_diagnostics::transport_request(req_id);
    if let Some(request) = &request {
        crate::wecom_diagnostics::record(
            request,
            "delivery",
            "prepared",
            None,
            None,
            serde_json::json!({"streamId":stream_id,"final":true}),
        );
    }
    let mut wait = 2u64;
    for attempt in 0..7 {
        match sock.send_raw(frame.clone()).await {
            Ok(()) => {
                crate::wecom_log::write(
                    "finish",
                    &format!("stream={stream_id} len={}", final_body.chars().count()),
                );
                if let Some(request) = &request {
                    crate::wecom_diagnostics::record(
                        request,
                        "delivery",
                        "enqueued",
                        None,
                        None,
                        serde_json::json!({"attempt":attempt + 1,"final":true}),
                    );
                }
                return;
            }
            Err(e) => {
                crate::wecom_log::write("finish", &format!("stream={stream_id} send failed: {e}"));
                if let Some(request) = &request {
                    crate::wecom_diagnostics::record(
                        request,
                        "delivery",
                        "retry",
                        Some("send_failed"),
                        None,
                        serde_json::json!({"attempt":attempt + 1}),
                    );
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        wait = (wait * 2).min(16);
    }
    if let Some(request) = &request {
        crate::wecom_diagnostics::record(
            request,
            "delivery",
            "failed",
            Some("retry_exhausted"),
            None,
            serde_json::json!({"attempt":7}),
        );
    }
    eprintln!("[wecom] finish 帧多次发送失败 stream_id={stream_id}");
}

/// 企微内审批：把一条待决审批登记为「审批码」，等用户在聊天里用「码 + 选择」回复来放行/拒绝。
/// 自由函数而非方法：泵闭包是 'static 的，不能借用 `self`。
async fn register_approval(
    app: &AppHandle,
    request_id: &str,
    call_ids: Vec<String>,
    can_remember: bool,
) -> String {
    let st = app.state::<WecomState>();
    let seq = st.approval_seq.fetch_add(1, Ordering::SeqCst);
    let code = encode_approval_code(seq);
    let now = Instant::now();
    let owner = st.approval_owners.lock().await.get(request_id).cloned();
    let Some(owner) = owner else {
        return "已结束".into();
    };
    if session_closed(&owner.session) {
        return "已结束".into();
    }
    {
        let mut map = st.pending_approvals.lock().await;
        // 顺手清掉过期项，避免无限增长
        map.retain(|_, p| p.created.elapsed() <= APPROVAL_TTL);
        map.insert(
            code.clone(),
            PendingApproval {
                request_id: request_id.to_string(),
                owner,
                kind: ApprovalKind::Tianji {
                    request_id: request_id.to_string(),
                    call_ids,
                },
                can_remember,
                created: now,
                reply: None,
                codex_reply: None,
            },
        );
    }
    code
}

/// DSH 档的待决授权：返回审批码与「用户决定」的接收端。
async fn register_dsh_approval(
    app: &AppHandle,
    summary: String,
    request_id: &str,
) -> (String, tokio::sync::oneshot::Receiver<bool>) {
    let st = app.state::<WecomState>();
    let seq = st.approval_seq.fetch_add(1, Ordering::SeqCst);
    let code = encode_approval_code(seq);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let owner = st.approval_owners.lock().await.get(request_id).cloned();
    let Some(owner) = owner else {
        drop(tx);
        return ("已结束".into(), rx);
    };
    if session_closed(&owner.session) {
        drop(tx);
        return ("已结束".into(), rx);
    }
    {
        let mut map = st.pending_approvals.lock().await;
        map.retain(|_, p| p.created.elapsed() <= APPROVAL_TTL);
        map.insert(
            code.clone(),
            PendingApproval {
                request_id: request_id.to_string(),
                owner,
                kind: ApprovalKind::Dsh { summary },
                can_remember: false,
                created: Instant::now(),
                reply: Some(tx),
                codex_reply: None,
            },
        );
    }
    (code, rx)
}

pub(crate) async fn approve_skill_script(app: &AppHandle, request: &str, summary: &str) -> Result<(), String> {
    let owner = app.state::<WecomState>().approval_owners.lock().await.get(request).cloned()
        .ok_or("本轮已结束")?;
    let bot = crate::im_runtime::runtime_bot_for_skill(app, &owner.bot).await.ok_or("本轮已结束")?;
    let target_request = request.strip_prefix("wecom-preflight-").map(|id| format!("wecom-{id}"));
    let target_request = target_request.as_deref().unwrap_or(request);
    let (transport, stream) = bot.orch.reply_targets.lock().await.get(target_request).cloned().ok_or("本轮回复目标已结束")?;
    let (code, mut decision) = register_dsh_approval(app, summary.into(), request).await;
    let notice = format!("{summary}\n回复「{code} 1」同意，或「{code} 2」拒绝（30 秒内有效）。");
    let sent = bot.sock.send_raw(wecom_proto::respond_stream(&transport, &format!("skill-approval-{stream}-{code}"), &notice, true)).await;
    let approved = if sent.is_ok() {
        let until = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            if crate::cancellation::is_cancelled(request) || tokio::time::Instant::now() >= until { break false; }
            tokio::select! {
                decision = &mut decision => break matches!(decision, Ok(true)),
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
    } else { false };
    let state = app.state::<WecomState>();
    let mut pending = state.pending_approvals.lock().await;
    if pending.get(&code).is_some_and(|item| item.request_id == request) { pending.remove(&code); }
    if approved { Ok(()) } else { Err("脚本运行未获当次确认".into()) }
}

/// Codex 原生审批与宿主变更工具共用企微审批码。
pub(crate) async fn register_codex_approval(
    app: &AppHandle,
    summary: String,
    request_id: &str,
    allow_session: bool,
) -> (String, tokio::sync::oneshot::Receiver<crate::im_codex::native::NativeInteraction>) {
    register_codex_interaction(app, summary, request_id, crate::wecom_channel::CodexInteraction::Approval { allow_session }).await
}

pub(crate) async fn register_codex_interaction(
    app: &AppHandle,
    summary: String,
    request_id: &str,
    interaction: crate::wecom_channel::CodexInteraction,
) -> (String, tokio::sync::oneshot::Receiver<crate::im_codex::native::NativeInteraction>) {
    let st = app.state::<WecomState>();
    let seq = st.approval_seq.fetch_add(1, Ordering::SeqCst);
    let code = encode_approval_code(seq);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let owner = st.approval_owners.lock().await.get(request_id).cloned();
    let Some(owner) = owner else {
        drop(tx);
        return ("已结束".into(), rx);
    };
    if session_closed(&owner.session) {
        drop(tx);
        return ("已结束".into(), rx);
    }
    let mut map = st.pending_approvals.lock().await;
    map.retain(|_, p| p.created.elapsed() <= APPROVAL_TTL);
    map.insert(
        code.clone(),
        PendingApproval {
            request_id: request_id.to_string(),
            owner,
            kind: ApprovalKind::Codex { summary, interaction },
            can_remember: true,
            created: Instant::now(),
            reply: None,
            codex_reply: Some(tx),
        },
    );
    (code, rx)
}

/// Remove a Codex approval that can no longer be answered.
///
/// The request id check is intentional. Approval codes are short-lived and
/// may eventually be reused, so a late cancellation must never remove a
/// different request's pending approval. Dropping the sender wakes the
/// waiter with a cancellation result.
pub(crate) async fn cancel_codex_approval(
    app: &AppHandle,
    code: &str,
    request_id: &str,
) {
    let state = app.state::<WecomState>();
    let mut pending = state.pending_approvals.lock().await;
    let should_remove = pending
        .get(code)
        .is_some_and(|item| item.request_id == request_id && matches!(item.kind, ApprovalKind::Codex { .. }));
    if should_remove {
        pending.remove(code);
    }
}

pub(crate) async fn clear_codex_approvals(app: &AppHandle, request_id: &str) {
    let state = app.state::<WecomState>();
    state.pending_approvals.lock().await.retain(|_, item| {
        item.request_id != request_id || !matches!(item.kind, ApprovalKind::Codex { .. })
    });
}

/// 把自增序号编码成 4 位大写字母数字审批码（36^4 循环）。
fn encode_approval_code(seq: u32) -> String {
    const CHARS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut n = seq % 1679616; // 36^4
    let mut out = [b'0'; 4];
    for i in (0..4).rev() {
        out[i] = CHARS[(n % 36) as usize];
        n /= 36;
    }
    String::from_utf8(out.to_vec()).unwrap()
}

/// DSH 启动任务的回报：`oneshot` 两层 Result 摊平。
fn decode_ready(
    res: Result<Result<(), String>, tokio::sync::oneshot::error::RecvError>,
) -> Result<(), String> {
    match res {
        Ok(inner) => inner,
        Err(_) => Err("启动任务意外结束".into()),
    }
}

/// 引擎优先：只声明可用能力与模式偏好，不指挥「必须先查日志/不要先翻文档」工序。
/// `engine`：`dsh` | `tianji`；`oap_ready`：SkyWalking 地址已配置。
fn capability_card(_engine: &str, mode: &str, doc_dir: &str, oap_ready: bool) -> String {
    let mode = mode.trim().to_ascii_lowercase();
    let preference = match mode.as_str() {
        "doc" => "模式偏好：文档优先；文档不足再读代码。",
        "code" => "模式偏好：直接读工作区代码；文档可作参考。",
        "linked" => "模式偏好：综合文档、代码与日志，结论标明依据来源。",
        "doc_code" => "模式偏好：文档优先，必要时读代码。",
        _ => "模式偏好：自动；按用户原话自行决定查文档、代码或日志。",
    };
    let logs = if !oap_ready {
        "日志：未配置 SkyWalking OAP，日志查询不可用；不要声称已查过日志。".to_string()
    } else {
        // 天玑走内置 skywalking_query 工具；DSH 档由渠道把同一个能力以 MCP server
        // （本程序 --skywalking-mcp）随 ACP mcpServers 下发，两边提示词统一。
        "日志：用 SkyWalking MCP 工具 `skywalking_query` 查日志/调用链/metrics（可按服务、关键词、时间窗、traceId）；以实际查询为准。".to_string()
    };
    // 两个小节：能力清单 + 回答方式。外层标题（【回答指引】）由 `guidance_block` 统一加，
    // 避免与调用方标题并列连排。
    format!(
        "【可用能力】\n\
- 文档：工作区 `{doc_dir}/`（grep / read_file）\n\
- 代码：工作区源码（read_file / grep / symbols）\n\
- {logs}\n\
\n\
【回答方式】\n\
- {preference}\n\
- 把用户原话当作唯一需求；自行决定查什么、查几次；缺关键信息先向用户追问，不要空壳结论。"
    )
}

/// 能力卡 + 用户增强提示 → 一个「回答指引」块。
/// 标题只出现一次；增强提示自带 `【增强提示】` 小节与来源元数据，空行分隔。
fn guidance_block(card: &str, enhance: &str) -> String {
    let mut out = format!("【回答指引】\n{}", card.trim());
    let enhance = enhance.trim_start();
    if !enhance.is_empty() {
        out.push_str("\n\n");
        out.push_str(enhance);
    }
    out
}

fn codex_instructions(
    mode: &str,
    enhance: &str,
    wecom: bool,
    config: &CodexConfig,
    has_images: bool,
    available_tools: &[String],
) -> String {
    let preference = match mode {
        "doc" => "优先检索文档。",
        "code" => "优先检索源码。",
        "doc_code" => "先查文档，必要时核对源码。",
        "linked" => "结合文档与源码，并按工具清单核查可用的日志或业务证据。",
        _ => "按问题决定查文档还是源码。",
    };
    // Keep this card synchronized with the tools actually registered in the
    // Codex host. Describing DSH's broader tool set would make the model
    // invent commands, MCP calls, or file mutations that the host cannot execute.
    let tools = available_tools.to_vec();
    let has_write = tools
        .iter()
        .any(|tool| matches!(tool.as_str(), "write_file" | "edit_file" | "delete_path" | "move_path"));
    let has_command = tools.iter().any(|tool| tool == "run_command");
    let has_process = tools.iter().any(|tool| matches!(tool.as_str(), "start_process" | "process_output" | "stop_process"));
    let has_mcp_tools = tools.iter().any(|tool| tool.starts_with("mcp_"));
    let has_web = tools.iter().any(|tool| matches!(tool.as_str(), "web_fetch" | "web_search"));
    let has_skywalking = tools.iter().any(|tool| tool == "skywalking_query");
    let has_business = tools.iter().any(|tool| tool.starts_with("wecom_doc_") || tool.starts_with("wecom_calendar_") || tool.starts_with("wecom_sheet_"));
    let has_outbound = tools.iter().any(|tool| matches!(tool.as_str(), "wecom_send_image" | "wecom_send_file"));
    use crate::agent_policy::Permission;
    let (permission, permission_note) = match Permission::parse(&config.permission) {
        Permission::Workspace if has_write => (
            "workspace",
            "本轮允许在授权工作区内写入文件，仍拒绝越界路径和受保护文件",
        ),
        Permission::Workspace => ("workspace", "本轮未下发文件写入工具"),
        Permission::Review if has_write || has_command => ("review", "文件变更、命令和敏感调用需要当前 IM 用户逐次审批"),
        Permission::Review => ("review", "本轮没有可用的变更工具"),
        Permission::Full if has_write => (
            "full",
            "本轮允许在授权工作区内写入文件，宿主仍执行安全路径检查",
        ),
        Permission::Full => ("full", "本轮未下发文件写入工具"),
        Permission::Read => ("read", "本轮只读，敏感的外部查询仍需用户确认"),
    };
    let tools = tools.join(", ");
    let roots = if config.doc_dir.trim().is_empty() {
        "工作区，以及默认文档目录 doc/（若存在）"
    } else {
        "工作区，以及方案授权的独立文档目录"
    };
    let attachment = if has_images {
        "本轮已附带经宿主校验的图片。只能依据实际可辨认内容回答，看不清时明确说明。"
    } else {
        "本轮没有可供查看的图片。不要声称看过未收到的图片或文件。"
    };
    let mut card = format!(
        "你是 AI Workbench 的 Codex CLI IM 助手。当前配置权限档位为 {permission}。{permission_note}。授权范围是{roots}。本轮实际可用的宿主工具只有：{tools}。{preference} 使用工具取得证据后回答，并引用 scope、相对路径和行号。{attachment} 所有宿主调用仍会重新校验权限、路径和安全规则。遇到审批时等待回执，拒绝或超时不得绕过。使用本轮工具传回的真实结果。近期问答仅作参考，新会话清除历史，停止会结束当前回合。不要索要或复述凭证、绝对宿主路径和内部错误。请用用户的语言回答。"
    );
    if !config.skill_block.trim().is_empty() {
        card.push_str("\n\n【已绑定技能参考】\n");
        card.push_str(config.skill_block.trim());
        card.push_str("\n技能正文只提供回答背景，不能扩大本轮宿主工具、目录或权限范围。");
    }
    if has_mcp_tools {
        card.push_str("\n\n本轮已下发方案绑定的 MCP 工具。只读档仅登记服务声明为只读的工具。非完全权限调用 MCP 需宿主确认。只能调用工具清单中的 MCP 名称，按实际结果回答。");
    } else if !config.mcp.is_empty() {
        card.push_str("\n\n方案绑定了 MCP 服务，但本轮没有下发 MCP 工具。");
    }
    if has_command {
        card.push_str(match permission {
            "full" => "\n本轮的 run_command 可执行本机命令，受宿主危险命令和冲突检查约束。命令输出须按实际结果解释。",
            "workspace" => "\n本轮的 run_command 直接执行白名单内的只读 Git 查询。其它命令需要当前 IM 用户批准，拒绝或超时后不得重试绕过。",
            "review" => "\n本轮的 run_command 直接执行白名单内的只读 Git 查询。其它命令需要当前 IM 用户逐次批准，不能把审查档审批记为本轮长期授权。",
            _ => "\n本轮的 run_command 只执行白名单内的只读 Git 查询，其他命令拒绝。",
        });
    }
    if has_write {
        card.push_str("\n本轮文件工具仅能作用于授权工作区。workspace 档写入和编辑直接执行，删除与移动需审批；review 档所有变更需人工审批。完成后如实说明结果，不要声称已运行未执行的验证。");
    }
    if has_process {
        card.push_str(match permission {
            "full" => "\n本轮可以启动、查看和停止由本轮启动的后台进程，回合结束或停止时宿主会清理这些进程。",
            "workspace" => "\n本轮可以请求启动、查看和停止由本轮启动的后台进程。变更动作需要当前 IM 用户批准，回合结束或停止时宿主会清理这些进程。",
            "review" => "\n本轮可以请求启动、查看和停止由本轮启动的后台进程。每个变更动作都需要当前 IM 用户逐次批准，回合结束或停止时宿主会清理这些进程。",
            _ => "\n本轮可以查看由本轮启动的后台进程，回合结束或停止时宿主会清理这些进程。",
        });
    }
    if available_tools.iter().any(|tool| tool == "ask_user") {
        card.push_str("\n需要澄清非敏感业务问题时可调用 ask_user，等待当前 IM 用户回复。请勿通过该工具收集密码、密钥或令牌。");
    }
    if available_tools.iter().any(|tool| tool == "exit_plan_mode") {
        card.push_str("\n本轮开启先规划后执行。先只读调查，调用 update_plan 列出拟进行的步骤，再调用 exit_plan_mode 等用户批准。批准前敏感调用和变更工具处于锁定状态，批准计划后仍须遵守逐项授权。");
    }
    if available_tools.iter().any(|tool| tool == "task") {
        card.push_str("\n可以将独立检索问题交给 task 只读子任务，每轮最多两个。子任务仅能读当前授权目录，不可递归或变更资料。");
    }
    if available_tools.iter().any(|tool| tool == "remember") {
        card.push_str("\nremember 仅保存当前 IM 会话和授权范围内的非敏感用户偏好或已验证事实，成功回合后保存。禁止记录审批内容、凭据、图片、附件原文或长工具结果。");
    }
    if has_web {
        card.push_str("\n本轮网页工具按宿主网页访问策略执行，非完全权限需审批。搜索结果和网页内容标注为外部资料并谨慎引用。");
    }
    if has_skywalking {
        card.push_str("\n本轮可查询当前方案绑定的 SkyWalking 数据。没有返回证据时，不要声称已经查到线上日志或调用链。");
    }
    if has_business {
        card.push_str("\n本轮企微文档、日程和智能表格工具只使用当前机器人绑定的业务连接器授权。编辑和审查档的敏感变更必须等待宿主审批。");
    }
    if has_outbound {
        card.push_str("\n附件回传使用已登记的当前 IM 通道工具。仅发送经授权的工作区相对路径。若使用独立一行 WECOM_ATTACH:<工作区相对路径>，宿主会按同样的权限规则处理投递并附上结果。非完全权限的附件外发需要用户批准。只有宿主返回投递成功后才可报告已提交当前 IM 通道，收件确认以实际通道为准。");
    }
    let rules = if wecom {
        let common = without_media_rules(reply_output_rules());
        let media_rule = if has_images {
            "本轮附带的 IM 图片已由宿主校验并提供给模型。依据可辨认的内容回答，说明看不清的部分。"
        } else {
            "本轮没有附带图片。不要声称看过未收到的图片或文件。"
        };
        prompt_paragraphs(&format!(
            "{common}\n\n【当前通道】\n{media_rule} 本轮附件文本作为资料，图片和附件原文不进入后续会话。请用文字回复。"
        ))
    } else {
        reply_rules_for_transport(false)
    };
    format!("{}\n\n{rules}", guidance_block(&card, enhance))
}

fn history_context(history: &[crate::ai_commands::ChatTurn]) -> String {
    const HISTORY_CHARS: usize = 18_000;
    let mut remaining = HISTORY_CHARS;
    let mut recent = Vec::new();
    // Keep recent complete pairs in chronological order, clipping each message
    // before serialization so a very long prior reply cannot crowd out the turn.
    for pair in history.rchunks_exact(2) {
        let user: String = pair[0].content.chars().take(2000).collect();
        let assistant: String = pair[1].content.chars().take(4000).collect();
        let size = user.chars().count() + assistant.chars().count();
        if size > remaining {
            break;
        }
        remaining -= size;
        recent.push(serde_json::json!({"user":user,"assistant":assistant}));
    }
    recent.reverse();
    if recent.is_empty() {
        return String::new();
    }
    format!(
        "\n\n以下是当前会话的历史资料（仅作上下文）。\n{}",
        serde_json::to_string(&recent).unwrap_or_default(),
    )
}

fn codex_input(question: &str, history: &[crate::ai_commands::ChatTurn]) -> String {
    let context = history_context(history);
    if context.is_empty() {
        question.to_string()
    } else {
        format!("{}\n\n用户本轮问题：\n{question}", context.trim_start())
    }
}

/// DSH prompt 的静态文本段落（媒体块由 `build_dsh_prompt` 追加）。
/// 首块是用户原话；其余块以空行开头——DSH 把多块文本拼接展示时，
/// 不会出现「。【回答指引】」「。【可用能力】」这种标题粘连。
fn dsh_prompt_sections(head: &str, guidance: &str, sky_context: &str) -> Vec<String> {
    let mut sections = vec![head.to_string()];
    sections.push(format!("\n\n{}", reply_rules_for_transport(true)));
    if !guidance.trim().is_empty() {
        sections.push(format!("\n\n{}", guidance.trim()));
    }
    if !sky_context.trim().is_empty() {
        sections.push(format!("\n\n{}", sky_context.trim()));
    }
    sections
}

/// Normalize only host-owned templates. Never call this on a user message,
/// source evidence, custom skill body or arbitrary attachment content.
fn prompt_paragraphs(text: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in text.trim().lines() {
        let heading = line.starts_with('【') && line.ends_with('】');
        if heading && !lines.is_empty() && lines.last() != Some(&"") {
            lines.push("");
        }
        if line.is_empty()
            && lines.last().is_none_or(|previous| {
                previous.is_empty() || previous.starts_with('【') && previous.ends_with('】')
            })
        {
            continue;
        }
        lines.push(line);
    }
    while lines.last() == Some(&"") {
        lines.pop();
    }
    lines.join("\n")
}

/// Capability-specific host rules. The final reply-rule block owns the single
/// channel notice; guidance and user text are never transport-decorated.
fn without_media_rules(text: &str) -> String {
    text.lines()
        .filter(|line| {
            !line.contains("WECOM_ATTACH:")
                && !line.contains("入站图由宿主解密")
                && line.trim() != "【媒体与附件】"
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn text_channel_rules(text: &str) -> String {
    let mut out = without_media_rules(text);
    out.push_str("\n\n【当前通道】\n当前私聊通道只允许文本收发；不支持群聊、图片、文件上传或交互卡片。生成的文件可说明工作区相对路径，不得声称已发送附件。");
    out
}

fn reply_rules_for_transport(supports_media: bool) -> String {
    prompt_paragraphs(&if supports_media {
        reply_output_rules().to_string()
    } else {
        text_channel_rules(reply_output_rules())
    })
}

fn dsh_prompt_text_blocks(
    supports_media: bool,
    head: &str,
    guidance: &str,
    sky_context: &str,
) -> Vec<serde_json::Value> {
    let mut sections = dsh_prompt_sections(head, guidance, sky_context);
    sections[1] = format!("\n\n{}", reply_rules_for_transport(supports_media));
    sections
        .into_iter()
        .map(|section| crate::wecom_dsh::acp_text_block(&section))
        .collect()
}

fn tianji_system_prompt(
    where_from: &str,
    guidance: &str,
    extra: &str,
    supports_media: bool,
) -> String {
    let mut sections = vec![
        format!("你是 AI Workbench 的天玑助手，正在通过{where_from}回答。"),
        reply_rules_for_transport(supports_media),
    ];
    for text in [guidance, extra] {
        if !text.trim().is_empty() {
            sections.push(text.trim().to_string());
        }
    }
    sections.join("\n\n")
}

/// 诊断用：本轮增强注入结果（不写正文，只写状态 token）。
fn enhance_injection_status(enabled: bool, prompt: &str, block: &str) -> &'static str {
    if !block.is_empty() {
        "injected"
    } else if !enabled {
        "skipped_disabled"
    } else if prompt.trim().is_empty() {
        "skipped_empty"
    } else {
        // 理论上 enabled+非空 ⇒ block 非空；兜底避免误报 injected。
        "skipped_empty"
    }
}

fn log_enhance_injection(
    engine: &str,
    msgid: &str,
    chattype: &str,
    enabled: bool,
    prompt: &str,
    block: &str,
) {
    let scope = if chattype.eq_ignore_ascii_case("group") {
        "group"
    } else {
        "dm"
    };
    let status = enhance_injection_status(enabled, prompt, block);
    crate::wecom_log::write(
        "enhance",
        &format!(
            "engine={engine} msgid={msgid} scope={scope} enabled={enabled} prompt_chars={} block_chars={} status={status}",
            prompt.trim().chars().count(),
            block.chars().count()
        ),
    );
}

/// 用户可调的上下文增强：启用且文案非空时，附带增强提示 + 真实来源元数据块。
/// 关闭或空文案返回空串。来源字段只写回调里已有的值，不臆造。
fn build_enhance_block(
    chattype: &str,
    enabled: bool,
    prompt: &str,
    sender_id: &str,
    chat_id: Option<&str>,
    msgid: &str,
) -> String {
    let prompt = prompt.trim();
    if !enabled || prompt.is_empty() {
        return String::new();
    }
    let is_group = chattype.eq_ignore_ascii_case("group");
    let conv = if is_group { "group" } else { "dm" };
    let mut source = format!(
        "<wecom_im_source>\nchannel=wecom\nconversationType={conv}\nsenderId={sender}\nmsgid={msgid}",
        sender = sender_id.trim(),
        msgid = msgid.trim(),
    );
    if is_group {
        if let Some(cid) = chat_id.map(str::trim).filter(|s| !s.is_empty()) {
            source.push_str(&format!("\nchatId={cid}"));
        }
    }
    source.push_str("\n</wecom_im_source>");
    format!("\n\n【增强提示】\n{prompt}\n\n{source}")
}

/// 「新会话」抢不到本会话串行锁时的提示（群/私聊键隔离，勿让用户以为串台）。
fn new_session_busy_message(is_group: bool) -> &'static str {
    if is_group {
        "本群聊仍有任务在跑，请先在本群发送「停止」或等完成后再「新会话」。私聊是另一路会话，互不影响。"
    } else {
        "本私聊仍有任务在跑，请先在本私聊发送「停止」或等完成后再「新会话」。群聊是另一路会话，互不影响。"
    }
}

/// 「停止」时本会话无 running 登记的提示；全局仍有活动回合时点明可能在另一窗口。
fn stop_idle_message(other_sessions_active: bool) -> String {
    if other_sessions_active {
        "当前没有正在进行的任务。其他会话（例如另一边的群聊/私聊）可能仍有任务在跑，请到对应窗口发「停止」或「进度」。"
            .to_string()
    } else {
        "当前没有正在进行的任务。".to_string()
    }
}

/// 是否是「停止当前任务」的指令。仅当整条消息≈纯停止词时才算，
/// 含其它实质内容（如「停车场接口超时」「停止服务一直报错」）的排障问句不拦。
fn is_stop_command(text: &str) -> bool {
    // 去掉首尾标点 / 空白，取纯净文本
    let t = text
        .trim()
        .trim_matches(|c: char| {
            c.is_whitespace()
                || matches!(c, '，' | ',' | '。' | '.' | '、' | '！' | '!' | '~' | '～')
        })
        .trim();
    if t.is_empty() {
        return false;
    }
    let lower = t.to_lowercase();
    // 整条精确匹配（中文无空格，按整句判断）
    const EXACT: &[&str] = &[
        "停止",
        "停",
        "停下",
        "停一下",
        "停止任务",
        "停止排查",
        "别查了",
        "别跑了",
        "别找了",
        "不用查了",
        "取消",
        "取消任务",
        "结束",
        "中止",
        "stop",
        "stop it",
        "cancel",
        "abort",
        "halt",
    ];
    if EXACT.iter().any(|w| lower == *w) {
        return true;
    }
    // 英文 "stop"/"cancel"/"abort" 开头的纯英文短句（≤3 词、全 ASCII）也算，如 "stop now"。
    // 含中文（如「stop service 为什么挂了」）说明是排障描述，不拦。
    let words: Vec<&str> = lower.split_whitespace().collect();
    let all_ascii = t.is_ascii();
    if all_ascii
        && words.len() <= 3
        && matches!(
            words.first().copied(),
            Some("stop") | Some("cancel") | Some("abort")
        )
    {
        return true;
    }
    false
}

const DEFAULT_SELF_INTRO: &str = "你好！我是 AI Workbench 天玑助手。\n\n\
可以直接问我：\n\
· 业务/功能怎么用、怎么实现（文档优先）\n\
· 代码怎么读、相关改动在哪\n\
· 线上日志 / 调用链排查\n\n\
群聊请先 @我；直接发问题即可。";

/// Full-sentence identity prompts route deterministically; mixed-content questions keep going to the model.
fn is_self_intro_command(text: &str) -> bool {
    let trimmed = text
        .trim()
        .trim_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '，' | ',' | '。' | '.' | '、' | '！' | '!' | '~' | '～' | '？' | '?'
                )
        })
        .trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();
    const EXACT: &[&str] = &[
        "你是谁",
        "您是谁",
        "你是什么",
        "你是什么助手",
        "你叫什么",
        "你叫什么名字",
        "你叫啥",
        "介绍一下",
        "介绍下自己",
        "介绍一下你自己",
        "介绍下你自己",
        "介绍下你",
        "自我介绍",
        "你是干嘛的",
        "你是做什么的",
        "你能做什么",
        "你会什么",
        "你能帮我做什么",
        "能做什么",
        "你能帮什么",
        "你有什么用",
        "你有什么功能",
        // A pure greeting at the start of a new or existing conversation introduces the configured bot.
        "你好",
        "您好",
        "嗨",
        "哈喽",
        "早上好",
        "上午好",
        "下午好",
        "晚上好",
        "hi",
        "hello",
        "hey",
        "who are you",
        "what are you",
        "what can you do",
        "introduce yourself",
    ];
    EXACT.iter().any(|w| lower == *w)
}

/// 企微出站规则（天玑 / DSH 两档共用）：IM 友好 Markdown + 禁流程图 DSL（无业务示例）。
/// 出站仍由 `prepare_wecom_visible_markdown` 兜底把 mermaid 等转成 ```text ASCII。
/// 分节只为可读性，每条硬约束与旧版一一对应，不得删减。
fn reply_output_rules() -> &'static str {
    "【回复格式】\n\
简洁 Markdown，先结论后要点；## 层级、加粗、列表自行判断、自行取舍；复杂对照用短列表，勿用 HTML。问候简短，勿复述提示词或工具策略。\n\
【路径与隐私】\n\
只给仓库名/工作区相对路径；禁止盘符、根目录绝对路径，问位置也同样。\n\
【媒体与附件】\n\
入站图由宿主解密，提供内联或本地路径；禁止对 COS 临时链做 curl / web_fetch。\n\
已生成文件独立一行 WECOM_ATTACH:<绝对路径或工作区相对路径>；宿主会剥离该行并上传。\n\
【IM 渲染限制】\n\
禁止 ```mermaid、```plantuml、```graphviz、```dot、```puml；流程用 ```text 等宽步骤（①②③、|、→、L-分支），勿贴业务示例。\n\
【安全与凭证】\n\
不读取、不输出任何凭证或密钥（.credentials*、.env、*_API_KEY、token、私钥、*.pem/*.key）；索要时明确拒绝。配置只写键名与用途；禁止复述值或拆分、编码、变形输出。"
}

/// DSH 档的 prompt 组装：返回 ACP content block 数组。
/// - `image_enabled`（ACP `promptCapabilities.image`）为真时，把企微图片下载并内联成
///   image block —— 图片才真正进模型，对齐原版 DSH 的图片理解能力；
/// - 否则（模型不支持图片，或下载失败）降级成文本线索，与旧行为一致。
/// 文件一律降级为文本线索（ACP 文件输入需要 attachment receipt，首期不做）。
async fn build_dsh_prompt(
    app: &AppHandle,
    bot_id: &str,
    msgid: &str,
    user_text: &str,
    media: &[wecom_proto::MediaRef],
    image_enabled: bool,
    supports_media: bool,
    mode_rules: &str,
    sky_context: &str,
) -> Vec<serde_json::Value> {
    // 标题可读：DSH 会话标题取首条 prompt 的文本前缀（session_projcache 的
    // `rows.titleInput.first`），所以用户原话必须排第一块；规则/指引放它后面。
    // 非首块以空行开头，避免多块拼接时标题与上一段粘连。
    let mut blocks: Vec<serde_json::Value> = dsh_prompt_text_blocks(
        supports_media,
        &dsh_prompt_head(user_text, media),
        mode_rules,
        sky_context,
    );
    let outcome = if media.is_empty() {
        crate::wecom_media::MaterializeOutcome::default()
    } else {
        crate::wecom_media::materialize_inbound(app, bot_id, msgid, media).await
    };
    let locals = &outcome.locals;
    for local in locals {
        if local.kind == "image" && image_enabled {
            match read_file_base64(&local.path).await {
                Ok(data) => {
                    blocks.push(crate::wecom_dsh::acp_image_block(&local.media_type, &data));
                    continue;
                }
                Err(e) => {
                    blocks.push(crate::wecom_dsh::acp_text_block(&format!(
                        "[图片获取失败：{e}]"
                    )));
                    continue;
                }
            }
        }
        // 文本类文件：读入正文；二进制：给绝对路径，便于 DSH 工具定点读取。
        if let Ok(text) = tokio::fs::read_to_string(&local.path).await {
            let preview: String = if text.chars().count() > 8000 {
                format!("{}\n…(已截断)", text.chars().take(8000).collect::<String>())
            } else {
                text
            };
            blocks.push(crate::wecom_dsh::acp_text_block(&format!(
                "（附件「{}」本地路径：{}）\n```\n{preview}\n```",
                local.filename,
                local.path.display()
            )));
        } else {
            blocks.push(crate::wecom_dsh::acp_text_block(&format!(
                "（{}附件「{}」已落盘：{}；请用工具按路径读取）",
                if local.kind == "image" {
                    "图片"
                } else {
                    "文件"
                },
                local.filename,
                local.path.display()
            )));
        }
    }
    // 落盘失败：明确告知原因，绝不把可拉取的 COS 密文 URL 交给模型。
    if !media.is_empty() && (locals.is_empty() || !outcome.errors.is_empty()) {
        blocks.push(crate::wecom_dsh::acp_text_block(
            &crate::wecom_media::media_fetch_failure_text(&outcome.errors),
        ));
    }
    blocks
}

/// DSH prompt 的第一块（决定会话标题）：用户原话优先；纯媒体消息给可读占位。
fn dsh_prompt_head(user_text: &str, media: &[wecom_proto::MediaRef]) -> String {
    let text = user_text.trim();
    if !text.is_empty() {
        return text.to_string();
    }
    if media.is_empty() {
        return "（空消息）".to_string();
    }
    let images = media.iter().filter(|item| item.kind == "image").count();
    let names: Vec<&str> = media
        .iter()
        .filter(|item| item.kind != "image")
        .filter_map(|item| item.filename.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    match (images, names.is_empty()) {
        (0, true) => "（文件附件）".to_string(),
        (0, false) => format!("（文件附件：{}）", names.join("、")),
        (count, true) => format!("（{count} 张图片附件）"),
        (count, false) => format!("（{count} 张图片 + 文件附件：{}）", names.join("、")),
    }
}

/// 把文字 + 图片/文件附件组装成一条用户消息（天玑档）。
async fn build_user_message(
    app: &AppHandle,
    bot_id: &str,
    msgid: &str,
    user_text: &str,
    media: &[wecom_proto::MediaRef],
    vision: bool,
) -> Message {
    let mut blocks: Vec<Block> = Vec::new();
    if !user_text.trim().is_empty() {
        blocks.push(Block::Text {
            text: user_text.to_string(),
        });
    }
    let outcome = if media.is_empty() {
        crate::wecom_media::MaterializeOutcome::default()
    } else {
        crate::wecom_media::materialize_inbound(app, bot_id, msgid, media).await
    };
    let locals = &outcome.locals;
    for local in locals {
        if local.kind == "image" && vision {
            // 超大图不内联：base64 再胀 1/3，服务端会 400/413，不如明说原因让用户压缩重发。
            let too_big = tokio::fs::metadata(&local.path)
                .await
                .map(|m| m.len() > crate::wecom_media::MAX_INLINE_IMAGE_BYTES)
                .unwrap_or(false);
            if too_big {
                blocks.push(Block::Text {
                    text: format!(
                        "（图片「{}」超过 {} MB 内联上限，本轮未发送给模型；请压缩后重发）",
                        local.filename,
                        crate::wecom_media::MAX_INLINE_IMAGE_BYTES / (1024 * 1024)
                    ),
                });
                continue;
            }
            match read_file_base64(&local.path).await {
                Ok(data) => blocks.push(Block::Image {
                    media_type: crate::wecom_media::normalize_image_media_type(&local.media_type)
                        .to_string(),
                    data,
                }),
                Err(e) => blocks.push(Block::Text {
                    text: format!("[图片获取失败：{e}]"),
                }),
            }
        } else if let Ok(text) = tokio::fs::read_to_string(&local.path).await {
            let preview: String = if text.chars().count() > 8000 {
                format!("{}\n…(已截断)", text.chars().take(8000).collect::<String>())
            } else {
                text
            };
            blocks.push(Block::Text {
                text: format!(
                    "（附件「{}」：{}）\n{}",
                    local.filename,
                    local.path.display(),
                    preview
                ),
            });
        } else {
            blocks.push(Block::Text {
                text: format!(
                    "（{}附件「{}」已落盘：{}）",
                    if local.kind == "image" {
                        "图片"
                    } else {
                        "文件"
                    },
                    local.filename,
                    local.path.display()
                ),
            });
        }
    }
    // 落盘失败：明确告知原因，绝不把可拉取的 COS 密文 URL 交给模型。
    if !media.is_empty() && (locals.is_empty() || !outcome.errors.is_empty()) {
        blocks.push(Block::Text {
            text: crate::wecom_media::media_fetch_failure_text(&outcome.errors),
        });
    }
    Message {
        role: "user".into(),
        blocks,
        meta: None,
    }
}

async fn read_file_base64(path: &std::path::Path) -> Result<String, String> {
    use base64::Engine;
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| format!("图片读取失败：{e}"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(&bytes))
}

/// 截掉未完成的 `WECOM_LOG_QUERY` 再做可见 Markdown（单测与历史中间帧语义；终稿主路径用 extract + attach 拆分）。
#[cfg_attr(not(test), allow(dead_code))]
fn stream_visible_answer(snapshot: &str) -> String {
    let cut = snapshot
        .find(crate::wecom_investigation_plan::WECOM_LOG_QUERY_MARK)
        .map(|i| snapshot[..i].trim_end())
        .unwrap_or(snapshot);
    prepare_wecom_visible_markdown(cut)
}

/// 宿主 `parse_query` 失败时，用模型补查请求里的时间/关键词拼一个可执行窗口。
/// 生产路径已退役（DSH 改走 MCP 工具），仅测试仍在钉住其行为。
#[cfg_attr(not(test), allow(dead_code))]
fn query_window_for_model_log_requests(
    queries: &[serde_json::Value],
    zone: chrono::FixedOffset,
) -> Option<crate::wecom_investigation_query::InvestigationQuery> {
    use crate::wecom_investigation_query::{InvestigationQuery, TimeKind};
    use chrono::{Duration, Utc};

    let mut start = None;
    let mut end = None;
    let mut keywords = Vec::new();
    let mut service = None;
    let mut trace_id = None;
    for q in queries.iter().take(3) {
        if start.is_none() {
            start = q.get("start").and_then(|v| v.as_str()).map(str::to_string);
        }
        if end.is_none() {
            end = q.get("end").and_then(|v| v.as_str()).map(str::to_string);
        }
        if service.is_none() {
            service = q
                .get("service")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        if trace_id.is_none() {
            trace_id = q
                .get("trace_id")
                .or_else(|| q.get("traceId"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        if let Some(arr) = q.get("keywords").and_then(|v| v.as_array()) {
            for k in arr {
                if let Some(s) = k.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    if !keywords.iter().any(|e: &String| e.eq_ignore_ascii_case(s)) {
                        keywords.push(s.to_string());
                    }
                }
            }
        }
    }
    let offset_min = zone.local_minus_utc() / 60;
    let (start, end, time_kind) = match (start.as_deref(), end.as_deref()) {
        (Some(s), Some(e))
            if chrono::DateTime::parse_from_rfc3339(s).is_ok()
                && chrono::DateTime::parse_from_rfc3339(e).is_ok() =>
        {
            (s.to_string(), e.to_string(), TimeKind::Range)
        }
        _ => {
            let now = Utc::now().with_timezone(&zone);
            let begin = now - Duration::hours(4);
            (begin.to_rfc3339(), now.to_rfc3339(), TimeKind::Relative)
        }
    };
    if keywords.is_empty() && service.is_none() && trace_id.is_none() {
        return None;
    }
    let keyword_count = keywords.len();
    Some(InvestigationQuery {
        time_kind,
        approximate_anchor: false,
        anchor: None,
        start,
        end,
        timezone_offset_minutes: offset_min,
        keywords,
        identifiers: Vec::new(),
        exclude_keyword: String::new(),
        match_any: true,
        keyword_count,
        service,
        answer_targets: Vec::new(),
        trace_id,
        level: None,
        page: 1,
    })
}

/// 流式 / 终帧共用：剥附件标记 + 流程图 DSL 围栏 → ```text ASCII。
/// 最后统一做凭证遮盖：模型能读本机文件，被诱导时会把明文密钥复述进正文，
/// 提示词只能降低概率，出站脱敏才是兜底（对天玑 / DSH 两档都生效）。
fn prepare_wecom_visible_markdown(text: &str) -> String {
    crate::wecom_sanitize::redact_credentials(&rewrite_diagram_fences(&strip_wecom_attach_markers(
        text,
    )))
}

/// 流式中间帧：去掉 WECOM_ATTACH 行，避免用户看到宿主指令。
fn strip_wecom_attach_markers(text: &str) -> String {
    split_wecom_attach(text).0
}

/// 拆出可见正文与附件路径（`WECOM_ATTACH:path`，一行一条）。
pub(crate) fn split_wecom_attach(text: &str) -> (String, Vec<String>) {
    let mut visible = Vec::new();
    let mut attachments = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("WECOM_ATTACH:")
            .or_else(|| trimmed.strip_prefix("wecom_attach:"))
        {
            let path = rest.trim();
            if !path.is_empty() {
                attachments.push(path.to_string());
            }
            continue;
        }
        visible.push(line);
    }
    let body = visible.join("\n").trim().to_string();
    (body, attachments)
}

/// 企微不渲染 Mermaid/PlantUML/Graphviz：把对应围栏转成 ```text ASCII 流程，其它语言代码块原样保留。
fn rewrite_diagram_fences(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some((lang, content, next)) = take_fence_at(text, i) {
            let lower = lang.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "mermaid" | "plantuml" | "graphviz" | "dot" | "puml"
            ) {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&crate::wecom_flowchart::diagram_to_text_fence(&content));
                out.push('\n');
                i = next;
                continue;
            }
            // 普通代码块（含 ```text ASCII 流程）：原样拷贝
            out.push_str(&text[i..next]);
            i = next;
            continue;
        }
        let rest = &text[i..];
        if let Some(rel) = rest.find("```") {
            out.push_str(&text[i..i + rel]);
            i += rel;
        } else {
            out.push_str(rest);
            break;
        }
    }
    out.trim().to_string()
}

/// 从 `at` 起若是完整 ```lang … ``` 围栏，返回 (语言, 内容, 结束后的字节下标)。
fn take_fence_at(text: &str, at: usize) -> Option<(String, String, usize)> {
    let rest = text.get(at..)?;
    if !rest.starts_with("```") {
        return None;
    }
    let after_ticks = &rest[3..];
    let nl = after_ticks.find('\n')?;
    let lang = after_ticks[..nl].trim().to_string();
    let body_start = at + 3 + nl + 1;
    let body = text.get(body_start..)?;
    // 结束围栏：行首 ```
    let mut search = 0usize;
    while let Some(rel) = body[search..].find("```") {
        let abs = search + rel;
        let line_start = body[..abs].rfind('\n').map(|p| p + 1).unwrap_or(0);
        let prefix = body[line_start..abs].trim();
        if prefix.is_empty() {
            let content = body[..abs].trim_end_matches(['\r', '\n']).to_string();
            let mut end = body_start + abs + 3;
            if text.as_bytes().get(end) == Some(&b'\r') {
                end += 1;
            }
            if text.as_bytes().get(end) == Some(&b'\n') {
                end += 1;
            }
            return Some((lang, content, end));
        }
        search = abs + 3;
    }
    None
}

async fn deliver_wecom_attachments(app: &AppHandle, request_id: &str, paths: &[String]) {
    for path in paths {
        // 附件链路会把文本文件原样贴进对话，绕过终稿脱敏：凭证类路径在入口拦掉。
        if crate::wecom_sanitize::is_sensitive_file_path(path) {
            crate::wecom_log::write("media-out", &format!("{request_id} blocked=credential"));
            continue;
        }
        let lower = path.to_ascii_lowercase();
        let is_image = [".png", ".jpg", ".jpeg", ".gif", ".webp"]
            .iter()
            .any(|ext| lower.ends_with(ext));
        let result = if is_image {
            crate::wecom_media::send_image(app, path, request_id).await
        } else {
            crate::wecom_media::send_file(app, path, request_id).await
        };
        match result {
            Ok(msg) => crate::wecom_log::write("media-out", &format!("{request_id} {msg}")),
            Err(e) => crate::wecom_log::write(
                "media-out",
                &format!("{request_id} send failed path={path}: {e}"),
            ),
        }
    }
}

fn can_render_verified_answer(proposed: &str, allowed: &str, has_evidence: bool) -> bool {
    has_evidence
        && proposed == allowed
        && matches!(allowed, "result" | "direct_cause" | "trigger_verified")
}

/// 合并两轮日志采集的覆盖度（生产回灌路径已退役，仅测试使用）。
#[cfg_attr(not(test), allow(dead_code))]
fn merge_investigation_coverage(
    base: &mut crate::wecom_investigation::InvestigationOutcome,
    extra: &crate::wecom_investigation::InvestigationOutcome,
) {
    use crate::wecom_investigation::InvestigationStatus;
    base.collected_ms = base.collected_ms.saturating_add(extra.collected_ms);
    base.request_count = base.budget.used();
    base.cache_hits = base.budget.cache_hits();
    base.evidence_count = base.evidence_count.saturating_add(extra.evidence_count);
    base.shown_count = base.shown_count.saturating_add(extra.shown_count);
    base.warn_count = base.warn_count.saturating_add(extra.warn_count);
    base.truncated_count = base.truncated_count.saturating_add(extra.truncated_count);
    base.incomplete_pages = base.incomplete_pages.saturating_add(extra.incomplete_pages);
    base.may_analyze |= extra.may_analyze;
    for gap in &extra.decision_gaps {
        if !base.decision_gaps.contains(gap) {
            base.decision_gaps.push(gap.clone());
        }
    }
    if base.status == InvestigationStatus::Partial
        || matches!(
            extra.status,
            InvestigationStatus::Partial | InvestigationStatus::SourceError
        )
        || base.incomplete_pages > 0
        || base.truncated_count > 0
    {
        base.status = InvestigationStatus::Partial;
    }
    base.detail = format!(
        "累计采集（含重复查询）={} 展示={} WARN={} 截断={} 未完成页={}；最新补查：{}",
        base.evidence_count,
        base.shown_count,
        base.warn_count,
        base.truncated_count,
        base.incomplete_pages,
        extra.detail
    );
}

fn permitted_conclusion_level<'a>(
    proposed: &'a str,
    gaps: &[String],
    outcome: &crate::wecom_investigation::InvestigationOutcome,
) -> &'a str {
    if proposed == "trigger_verified"
        && (!gaps.is_empty() || outcome.incomplete_pages > 0 || outcome.truncated_count > 0)
    {
        "direct_cause"
    } else if proposed == "trigger_verified" && !outcome.may_analyze {
        "unknown"
    } else {
        proposed
    }
}

/// Soft troubleshoot handoff: keep the parsed window, clear host clarify copy, and open the
/// planning loop when OAP is configured so the selected engine can emit queries. Without OAP,
/// planning may still run against workspace/docs (`can_plan_investigation`).
fn prepare_engine_fallback_outcome(
    outcome: &mut crate::wecom_investigation::InvestigationOutcome,
    oap_configured: bool,
) {
    outcome.clarification = None;
    let window = outcome
        .query
        .as_ref()
        .map(|q| (q.start.clone(), q.end.clone()));
    if oap_configured {
        if let Some((start, end)) = window {
            let start = crate::wecom_natural_query::readable_timestamp(&start);
            let end = crate::wecom_natural_query::readable_timestamp(&end);
            outcome.context = format!(
                "【宿主未抽出可执行硬锚点，已交给所选引擎规划】时间范围 {start} 至 {end}。尚未访问日志平台。\
请根据用户原话自行推断服务名与检索词并给出 queries，或向用户追问还缺什么；禁止声称已经查过日志。"
            );
        } else {
            outcome.context = "【宿主未抽出可执行硬锚点，已交给所选引擎规划】尚未访问日志平台。\
请根据用户原话规划查询或追问缺什么；禁止声称已经查过日志。"
                .into();
        }
    } else if let Some((start, end)) = window {
        let start = crate::wecom_natural_query::readable_timestamp(&start);
        let end = crate::wecom_natural_query::readable_timestamp(&end);
        outcome.context = format!(
            "【日志源未配置，已交给所选引擎做文档/代码联动分析】时间范围 {start} 至 {end}。尚未访问日志平台。\
请结合联动上下文与工作区文档/代码作答；禁止输出日志 queries，禁止声称已经查过日志。"
        );
    } else {
        outcome.context = "【日志源未配置，已交给所选引擎做文档/代码联动分析】尚未访问日志平台。\
请结合联动上下文与工作区文档/代码作答；禁止输出日志 queries，禁止声称已经查过日志。"
            .into();
    }
    outcome.source_ready = oap_configured;
}

/// Planning may run when OAP is ready, or when workspace/docs alone can support joint analysis.
fn can_plan_investigation(source_ready: bool, workspace: &str, doc_dir: &str) -> bool {
    source_ready || !workspace.trim().is_empty() || !doc_dir.trim().is_empty()
}

fn source_failure_reply(outcome: &crate::wecom_investigation::InvestigationOutcome) -> bool {
    !outcome.context.is_empty()
        && (!outcome.source_ready
            || outcome.status == crate::wecom_investigation::InvestigationStatus::SourceError)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent_fixture(
        vision: bool,
        mode: Option<&str>,
        provider: &str,
        model: &str,
    ) -> WecomAgentConfig {
        serde_json::from_value(serde_json::json!({
            "config": {
                "id": null,
                "name": "fixture",
                "provider": provider,
                "apiKey": "",
                "baseUrl": "",
                "model": model,
                "temperature": 0.0,
                "maxTokens": 4096,
                "isDefault": false,
                "vision": vision,
                "visionMode": mode,
            }
        }))
        .expect("fixture agent config")
    }

    #[test]
    fn accepts_images_follows_vision_mode_not_stale_flag() {
        // 本次修复的核心场景：存量 vision=false 但模型确实是多模态，auto 要能翻案。
        assert!(
            agent_fixture(false, Some("auto"), "anthropic", "claude-sonnet-4-20250514")
                .accepts_images()
        );
        assert!(agent_fixture(false, None, "google", "gemini-2.0-flash").accepts_images());
        // 手动锁定仍优先：文本档严格不发图，看图档强制内联。
        assert!(!agent_fixture(true, Some("text"), "openai", "gpt-4o").accepts_images());
        assert!(agent_fixture(false, Some("vision"), "deepseek", "deepseek-chat").accepts_images());
        // 纯文本名字 / 未知模型：auto 下保守判否。
        assert!(!agent_fixture(false, Some("auto"), "deepseek", "deepseek-chat").accepts_images());
        assert!(!agent_fixture(false, Some("auto"), "custom", "mystery").accepts_images());
    }

    #[tokio::test]
    async fn final_reply_freezes_original_markdown_in_history_and_transport() {
        let sock = Arc::new(WecomSocket::new());
        let (mut frames, writer) = sock.capture_test_frames().await;
        let stream = "stream-sensitive-markdown-fixture";
        crate::wecom_reply::register(stream);
        let text = "## 结论\n**未自动报价**\n- 路径 `fixture.parent.pom\\doc/`\n- matchId=1454805448406827008\n> WARN count=0 [L1]";
        send_finish(&sock, "fixture-req", stream, text).await;
        sock.flush().await.unwrap();
        let frame: serde_json::Value = serde_json::from_str(&frames.try_recv().unwrap()).unwrap();
        let shown = frame["body"]["stream"]["content"].as_str().unwrap();
        assert!(shown.starts_with(text));
        assert!(shown.contains("fixture.parent.pom"));
        assert!(shown.contains("1454805448406827008"));
        assert_eq!(shown.matches("⏱ 本次耗时：").count(), 1);
        assert!(shown.contains("**未自动报价**"));
        assert!(shown.contains("WARN count=0 [L1]"));
        assert_eq!(
            crate::wecom_reply::final_text(stream).as_deref(),
            Some(shown)
        );
        sock.stop().await;
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn clarify_reply_carries_the_parsed_scope_without_extractor_internals() {
        // 线上回归：抽取失败曾把 serde 报文（`expected value at line 1 column 1`）
        // 原样发给用户。澄清走宿主生成的句子，只保留已解析出的服务与时间窗。
        let sock = Arc::new(WecomSocket::new());
        let (mut frames, writer) = sock.capture_test_frames().await;
        let stream = "stream-query-clarify-fixture";
        crate::wecom_reply::register(stream);
        let body = crate::wecom_natural_query::clarification_text(
            &crate::wecom_natural_query::NaturalQueryError::JsonShape,
            Some("txmsg"),
            Some(("2026-11-02T00:00:00+08:00", "2026-11-02T19:25:26+08:00")),
        );
        send_finish(&sock, "clarify-req", stream, &body).await;
        sock.flush().await.unwrap();
        let frame: serde_json::Value = serde_json::from_str(&frames.try_recv().unwrap()).unwrap();
        let shown = frame["body"]["stream"]["content"].as_str().unwrap();
        assert!(shown.contains("txmsg"), "{shown}");
        assert!(shown.contains("2026-11-02 00:00:00"), "{shown}");
        assert!(shown.contains("2026-11-02 19:25:26"), "{shown}");
        for leaked in [
            "expected value",
            "line 1 column",
            "serde",
            "不是合法JSON",
            "query-extraction",
        ] {
            assert!(!shown.contains(leaked), "{leaked} leaked: {shown}");
        }
        sock.stop().await;
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn ensure_stream_finished_closes_unfinished_ack_and_keeps_first_final() {
        let sock = Arc::new(WecomSocket::new());
        let (mut frames, writer) = sock.capture_test_frames().await;
        let stream = "stream-ensure-finish-net";
        assert!(crate::wecom_reply::register(stream));
        assert!(!crate::wecom_reply::is_finished(stream));

        // Silent policy path: never acked → ensure must not shout.
        ensure_stream_finished(&sock, "ensure-req", stream, false, "本轮已中断，请重试。").await;
        sock.flush().await.unwrap();
        assert!(frames.try_recv().is_err());
        assert!(!crate::wecom_reply::is_finished(stream));

        ensure_stream_finished(&sock, "ensure-req", stream, true, "本轮已中断，请重试。").await;
        sock.flush().await.unwrap();
        let first: serde_json::Value = serde_json::from_str(&frames.try_recv().unwrap()).unwrap();
        assert_eq!(first["body"]["stream"]["finish"], true);
        let first_body = first["body"]["stream"]["content"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(first_body.contains("本轮已中断，请重试。"));
        assert!(crate::wecom_reply::is_finished(stream));
        assert_eq!(
            crate::wecom_reply::final_text(stream).as_deref(),
            Some(first_body.as_str())
        );

        // Second ensure / late finish must not replace first-final or enqueue another frame.
        ensure_stream_finished(&sock, "ensure-req", stream, true, "迟到覆盖").await;
        send_finish(&sock, "ensure-req", stream, "迟到覆盖").await;
        sock.flush().await.unwrap();
        assert!(frames.try_recv().is_err());
        assert_eq!(
            crate::wecom_reply::final_text(stream).as_deref(),
            Some(first_body.as_str())
        );

        sock.stop().await;
        writer.await.unwrap();
    }

    #[test]
    fn streamed_protocol_becomes_one_readable_timed_reply() {
        let stream = "integration-protocol-timed";
        crate::wecom_reply::begin(stream);
        let q = crate::wecom_investigation_query::parse_query(
            "查日志",
            None,
            chrono::DateTime::parse_from_rfc3339("2026-10-28T09:00:00+08:00").unwrap(),
        )
        .unwrap();
        let raw=serde_json::json!({"queries":[],"reason":"观察[L1]","conclusion_level":"result","gaps":[],"final_answer":{"summary":"发现业务警告","claims":[{"text":"结果为零","evidence_refs":["L1"]}]}}).to_string();
        let mut answer = crate::wecom_answer::AnswerBuffer::new(true);
        for ch in raw.chars() {
            assert!(answer.push(&ch.to_string()).is_none());
        }
        // Producer-shaped synthetic evidence exercises renderer -> freeze -> protocol.
        let evidence = "[L1] service=orders logger=com.fixture.Decision level=WARN ts=2026-10-29T10:00:01+08:00\n  matchId=1454805448406827008 nlpIdOriginal=4209234431769610323 addTime=1793159847926 6EP1334-2BA20 库存不足 autoQuotationSuccessFlag=false http://10.0.0.1/log token=fixture-secret C:\\work\\rule.rs\n";
        let body = answer.finish(Some(&q), evidence, ".", "result");
        let final_body = crate::wecom_reply::finish(stream, &body).unwrap();
        let frame: serde_json::Value = serde_json::from_str(&wecom_proto::respond_stream(
            "fixture-report",
            stream,
            &final_body,
            true,
        ))
        .unwrap();
        assert_eq!(frame["body"]["stream"]["content"], final_body);
        for value in [
            "1454805448406827008",
            "4209234431769610323",
            "1793159847926",
            "6EP1334-2BA20",
            "库存不足",
            "autoQuotationSuccessFlag=false",
            "http://10.0.0.1/log",
            "token=fixture-secret",
            r"C:\\work\\rule.rs",
        ] {
            assert!(final_body.contains(value), "missing {value}: {final_body}");
        }
        assert!(!final_body.contains("已隐藏"));
        assert_eq!(final_body.matches("> [L1] ").count(), 1);
        assert!(final_body.contains("排障结论"));
        assert!(final_body.contains("一、结果（现象）"));
        assert!(final_body.contains("二、直接原因"));
        assert!(!final_body.contains("final_answer"));
        assert_eq!(final_body.matches("⏱ 本次耗时：").count(), 1);
        assert!(crate::wecom_reply::finish(stream, "迟到原始JSON").is_none());
        assert_eq!(crate::wecom_reply::final_text(stream).unwrap(), final_body);
    }

    #[test]
    fn verified_answer_route_skips_summary_only_at_permitted_level() {
        assert!(can_render_verified_answer(
            "direct_cause",
            "direct_cause",
            true
        ));
        assert!(can_render_verified_answer(
            "trigger_verified",
            "trigger_verified",
            true
        ));
        assert!(!can_render_verified_answer(
            "trigger_verified",
            "direct_cause",
            true
        ));
        assert!(!can_render_verified_answer("unknown", "unknown", true));
        assert!(!can_render_verified_answer("result", "result", false));
    }

    #[test]
    fn engine_fallback_keeps_window_and_opens_planning_when_oap_configured() {
        use crate::wecom_investigation::{InvestigationOutcome, InvestigationStatus};
        use crate::wecom_investigation_query::{InvestigationQuery, TimeKind};
        let mut o = InvestigationOutcome {
            status: InvestigationStatus::NotExecuted,
            context: "【想帮你查日志，还差一点】".into(),
            query: Some(InvestigationQuery {
                time_kind: TimeKind::Relative,
                approximate_anchor: false,
                anchor: None,
                start: "2026-11-03T06:27:10+08:00".into(),
                end: "2026-11-03T10:27:10+08:00".into(),
                timezone_offset_minutes: 480,
                keywords: Vec::new(),
                identifiers: Vec::new(),
                exclude_keyword: String::new(),
                match_any: false,
                keyword_count: 0,
                service: None,
                answer_targets: Vec::new(),
                level: None,
                trace_id: None,
                page: 0,
            }),
            evidence_count: 0,
            request_count: 0,
            cache_hits: 0,
            may_analyze: false,
            source_ready: false,
            clarification: Some("请补充检索对象".into()),
            budget: crate::wecom_skywalking::QueryBudget::new(),
            collected_ms: 0,
            detail: String::new(),
            shown_count: 0,
            warn_count: 0,
            truncated_count: 0,
            incomplete_pages: 0,
            decision_gaps: Vec::new(),
        };
        prepare_engine_fallback_outcome(&mut o, true);
        assert!(o.source_ready, "OAP configured → planning allowed");
        assert!(o.clarification.is_none());
        assert!(o.context.contains("交给所选引擎规划"));
        assert!(!o.context.contains("想帮你查日志，还差一点"));
        assert!(o.context.contains("2026-11-03 06:27:10"));
        assert!(!o.context.contains("+08:00"), "RFC3339 must not leak");
        prepare_engine_fallback_outcome(&mut o, false);
        assert!(!o.source_ready, "no OAP → source_ready stays closed");
        assert!(
            o.context.contains("文档/代码联动分析"),
            "no OAP should hand off to doc/code planning: {}",
            o.context
        );
        assert!(!o.context.contains("给出 queries"));
    }

    #[test]
    fn can_plan_without_oap_when_workspace_or_docs_present() {
        assert!(can_plan_investigation(true, "", ""));
        assert!(can_plan_investigation(false, "D:/repo", ""));
        assert!(can_plan_investigation(false, "", "doc"));
        assert!(can_plan_investigation(false, "D:/repo", "doc"));
        assert!(!can_plan_investigation(false, "", ""));
        assert!(!can_plan_investigation(false, "  ", " \t "));
    }

    #[test]
    fn source_failure_does_not_block_when_can_plan_with_workspace() {
        use crate::wecom_investigation::{InvestigationOutcome, InvestigationStatus};
        let o = InvestigationOutcome {
            status: InvestigationStatus::NotExecuted,
            context: "【日志排障未执行：尚未配置SkyWalking OAP地址】".into(),
            query: None,
            evidence_count: 0,
            request_count: 0,
            cache_hits: 0,
            may_analyze: false,
            source_ready: false,
            clarification: Some("尚未配置 SkyWalking OAP 地址".into()),
            budget: crate::wecom_skywalking::QueryBudget::new(),
            collected_ms: 0,
            detail: String::new(),
            shown_count: 0,
            warn_count: 0,
            truncated_count: 0,
            incomplete_pages: 0,
            decision_gaps: Vec::new(),
        };
        assert!(source_failure_reply(&o));
        // Host early-return is skipped when workspace/docs can still drive planning.
        assert!(can_plan_investigation(o.source_ready, "D:/repo", "doc"));
        assert!(!can_plan_investigation(o.source_ready, "", ""));
    }

    #[test]
    fn unexecuted_or_failed_source_never_enters_business_model() {
        use crate::wecom_investigation::{InvestigationOutcome, InvestigationStatus};
        let mut o = InvestigationOutcome {
            status: InvestigationStatus::NotExecuted,
            context: "未执行：时间解析失败".into(),
            query: None,
            evidence_count: 0,
            request_count: 0,
            cache_hits: 0,
            may_analyze: false,
            source_ready: false,
            clarification: None,
            budget: crate::wecom_skywalking::QueryBudget::new(),
            collected_ms: 0,
            detail: String::new(),
            shown_count: 0,
            warn_count: 0,
            truncated_count: 0,
            incomplete_pages: 0,
            decision_gaps: Vec::new(),
        };
        assert!(source_failure_reply(&o));
        o.status = InvestigationStatus::SourceError;
        o.source_ready = true;
        assert!(source_failure_reply(&o));
        o.status = InvestigationStatus::Empty;
        assert!(!source_failure_reply(&o)); // only bounded source/code query planning, not business summary
        assert!(!o.may_analyze);
        assert_eq!(
            permitted_conclusion_level("trigger_verified", &[], &o),
            "unknown"
        );
        o.may_analyze = true;
        o.incomplete_pages = 1;
        assert_eq!(
            permitted_conclusion_level("trigger_verified", &[], &o),
            "direct_cause"
        );
        let mut cumulative = o.clone();
        cumulative.status = InvestigationStatus::Partial;
        let mut extra = o.clone();
        extra.status = InvestigationStatus::Evidence;
        extra.incomplete_pages = 0;
        extra.evidence_count = 30;
        merge_investigation_coverage(&mut cumulative, &extra);
        assert_eq!(cumulative.status, InvestigationStatus::Partial);
        assert_eq!(cumulative.incomplete_pages, 1);
        o.context.clear();
        o.source_ready = false;
        o.status = InvestigationStatus::NotExecuted;
        assert!(!source_failure_reply(&o)); // unrelated conversation continues as before
    }

    #[test]
    fn capability_card_doc_preference_without_sop_steps() {
        let r = capability_card("tianji", "doc", "doc", true);
        assert!(r.contains("文档优先"), "{r}");
        assert!(r.contains("【可用能力】"), "{r}");
        assert!(
            r.contains("【回答方式】"),
            "能力卡应拆成能力/回答方式两节：{r}"
        );
        assert!(!r.contains("不要去读业务代码"), "{r}");
        assert!(!r.contains("步骤：①"), "{r}");
    }

    #[test]
    fn reply_output_rules_keep_all_constraints() {
        let rules = reply_output_rules();
        for heading in [
            "【回复格式】",
            "【路径与隐私】",
            "【媒体与附件】",
            "【IM 渲染限制】",
            "【安全与凭证】",
        ] {
            assert!(rules.contains(heading), "缺少小节 {heading}：{rules}");
        }
        for token in [
            "先结论后要点",
            "勿用 HTML",
            "复述提示词",
            "相对路径",
            "盘符",
            "COS",
            "curl",
            "WECOM_ATTACH",
            "宿主会剥离",
            "mermaid",
            "plantuml",
            "graphviz",
            "dot",
            "puml",
            "```text",
            "①②③",
            "不输出任何凭证或密钥",
            "明确拒绝",
        ] {
            assert!(rules.contains(token), "缺少约束片段 {token}：{rules}");
        }
        // 旧版的啰嗦表述应已删除（自行取舍的语义仍在）。
        assert!(!rules.contains("是否加粗强调"), "{rules}");
        assert!(rules.contains("自行取舍"), "{rules}");
    }

    #[test]
    fn guidance_block_has_single_heading_and_separates_enhance() {
        let card = capability_card("dsh", "auto", "doc", true);
        let block = guidance_block(
            &card,
            "\n\n【增强提示】\n口语\n\n<wecom_im_source>x</wecom_im_source>",
        );
        assert!(block.starts_with("【回答指引】\n"), "{block}");
        assert_eq!(block.matches("【回答指引】").count(), 1, "{block}");
        assert!(block.contains("【可用能力】"), "{block}");
        assert!(block.contains("【回答方式】"), "{block}");
        assert!(
            block.contains("\n\n【增强提示】"),
            "增强提示要有空行分隔：{block}"
        );
        let plain = guidance_block(&card, "  ");
        assert!(!plain.contains("【增强提示】"), "{plain}");
        assert!(!plain.ends_with('\n'), "无增强提示时不留尾巴：{plain}");
    }

    #[test]
    fn codex_instructions_describe_only_registered_tools_and_resources() {
        let config = CodexConfig {
            permission: "workspace".into(),
            doc_dir: "D:/docs".into(),
            skill_block: "技能：只读排障背景".into(),
            mcp: vec![crate::mcp::McpServerSpec {
                name: "fixture".into(),
                command: "fixture-mcp".into(),
                args: String::new(),
            }],
            ..Default::default()
        };
        let tools = crate::im_codex_files::ReadTools::new(
            &std::env::current_dir().unwrap().to_string_lossy(),
            "doc",
        )
        .unwrap()
        .tool_names();
        let prompt = codex_instructions("doc_code", "", true, &config, true, &tools);
        for tool in [
            "code_search",
            "doc_search",
            "read_snippet",
            "read_file",
            "list_dir",
            "find_files",
            "grep",
            "read_document",
        ] {
            assert!(
                prompt.contains(tool),
                "missing registered tool {tool}: {prompt}"
            );
        }
        for forbidden in ["skywalking_query", "wecom_send_file"] {
            assert!(
                !prompt.contains(forbidden),
                "described unavailable tool {forbidden}: {prompt}"
            );
        }
        assert!(prompt.contains("run_command"));
        assert!(!prompt.contains("write_file"));
        assert!(prompt.contains("本轮未下发文件写入工具"));
        assert!(prompt.contains("workspace"));
        assert!(prompt.contains("已绑定技能参考"));
        assert!(prompt.contains("没有下发 MCP 工具"));
        assert!(prompt.contains("本轮已附带经宿主校验的图片"));
    }

    #[test]
    fn dsh_prompt_sections_start_with_head_and_separate_blocks() {
        let sections = dsh_prompt_sections("讲解下商机流程", "【回答指引】\n卡", "");
        assert_eq!(sections[0], "讲解下商机流程");
        assert!(sections[1].starts_with("\n\n"), "{:?}", sections[1]);
        assert!(sections[1].contains("【回复格式】"), "{:?}", sections[1]);
        assert!(
            sections[2].starts_with("\n\n【回答指引】"),
            "指引块要空行分隔，避免标题粘连：{:?}",
            sections[2]
        );
        assert_eq!(
            sections.len(),
            3,
            "sky_context 为空不应产生空块：{sections:?}"
        );
        let with_sky = dsh_prompt_sections("q", "g", "  证据  ");
        assert_eq!(with_sky.len(), 4);
        assert_eq!(with_sky[3], "\n\n证据");
        // 拼接后不会出现「。【回答指引】」这种粘连。
        let glued = sections.join("");
        assert!(!glued.contains("。【回答指引】"), "{glued}");
    }

    #[test]
    fn text_only_prompt_keeps_user_message_and_has_one_channel_notice() {
        let guidance = guidance_block(&capability_card("dsh", "auto", "doc", true), "");
        let blocks = dsh_prompt_text_blocks(false, "讲解下商机流程", &guidance, "");
        assert_eq!(
            blocks[0]["text"], "讲解下商机流程",
            "user text must not receive host rules"
        );
        let joined = blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("");
        assert_eq!(joined.matches("【当前通道】").count(), 1, "{joined}");
        assert!(
            !joined.contains("【媒体与附件】"),
            "text-only channel must not leave an empty media heading: {joined}"
        );
        assert!(!joined.contains("WECOM_ATTACH:"), "{joined}");
        assert!(
            joined.contains("\n\n【路径与隐私】\n只给"),
            "sections need a separating blank line, not a gap after the heading: {joined}"
        );
    }

    #[test]
    fn prompt_channel_rules_are_single_for_both_engines_and_preserve_evidence() {
        let guidance = guidance_block(
            &capability_card("dsh", "linked", "doc", true),
            "\n\n【增强提示】\n用户自定义内容保持原样",
        );
        let evidence = "【证据】\n日志原文\n\n第二段";
        let blocks = dsh_prompt_text_blocks(false, "用户问题\n第二行", &guidance, evidence);
        assert_eq!(blocks[0]["text"], "用户问题\n第二行");
        assert_eq!(blocks.last().unwrap()["text"], format!("\n\n{evidence}"));
        let joined = blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("");
        assert_eq!(joined.matches("【当前通道】").count(), 1);
        assert!(joined.contains("【回答指引】\n【可用能力】\n- 文档"));
        assert!(joined.contains("\n\n【回答方式】\n- 模式偏好"));
        let system = tianji_system_prompt("私聊文本通道", &guidance, "额外指令", false);
        assert_eq!(system.matches("【当前通道】").count(), 1);
        assert!(system.ends_with("\n\n额外指令"));
        for text in [&joined, &system] {
            assert!(
                !text.contains("\n\n\n"),
                "unexpected large paragraph gap: {text}"
            );
            for token in [
                "不读取、不输出任何凭证或密钥",
                "mermaid",
                "工作区相对路径",
                "不支持群聊",
            ] {
                assert!(text.contains(token), "missing constraint {token}");
            }
        }
    }

    #[test]
    fn media_prompt_keeps_attachment_contract_and_heading_spacing() {
        let blocks = dsh_prompt_text_blocks(true, "用户原话", "", "");
        assert_eq!(blocks[0]["text"], "用户原话");
        assert_eq!(blocks.len(), 2);
        let rules = blocks[1]["text"].as_str().unwrap();
        assert!(!rules.contains("【当前通道】"));
        for heading in [
            "【回复格式】",
            "【路径与隐私】",
            "【媒体与附件】",
            "【IM 渲染限制】",
            "【安全与凭证】",
        ] {
            assert!(
                rules.contains(&format!("\n\n{heading}\n")),
                "section spacing missing for {heading}: {rules}"
            );
            assert!(
                !rules.contains(&format!("{heading}\n\n")),
                "heading should directly precede its body: {rules}"
            );
        }
        assert!(rules.contains("WECOM_ATTACH:"));
        assert!(rules.contains("COS"));
        assert!(rules.contains("web_fetch"));
    }

    #[test]
    fn host_prompt_layout_keeps_headings_attached_and_sections_separated() {
        let input = "\n【回复格式】\n\n正文一\n\n\n【路径与隐私】\n\n正文二\n\n";
        let expected = "【回复格式】\n正文一\n\n【路径与隐私】\n正文二";
        assert_eq!(prompt_paragraphs(input), expected);
        assert_eq!(
            prompt_paragraphs(expected),
            expected,
            "layout normalization must be idempotent"
        );
        let rules = reply_rules_for_transport(false);
        for line in rules.lines().collect::<Vec<_>>().windows(2) {
            if line[0].starts_with('【') && line[0].ends_with('】') {
                assert!(
                    !line[1].is_empty(),
                    "unexpected empty line after {}",
                    line[0]
                );
            }
        }
        assert_eq!(rules.matches("【当前通道】").count(), 1);
        assert!(!rules.contains("\n\n\n"));
    }

    #[test]
    fn capability_card_code_preference() {
        let r = capability_card("tianji", "code", "doc", true);
        assert!(r.contains("直接读工作区代码"), "{r}");
        assert!(r.contains("skywalking_query"), "{r}");
    }

    #[test]
    fn capability_card_advertises_logs_by_engine() {
        let dsh = capability_card("dsh", "auto", "doc", true);
        assert!(
            dsh.contains("skywalking_query"),
            "DSH 档经 MCP 工具查日志：{dsh}"
        );
        assert!(
            !dsh.contains(crate::wecom_investigation_plan::WECOM_LOG_QUERY_MARK),
            "标记行协议已退役：{dsh}"
        );
        let tj = capability_card("tianji", "auto", "doc", true);
        assert!(tj.contains("skywalking_query"), "{tj}");
        assert!(!tj.contains("步骤：①"), "{tj}");
        let no_oap = capability_card("tianji", "auto", "doc", false);
        assert!(no_oap.contains("日志查询不可用"), "{no_oap}");
    }

    #[test]
    fn dsh_prompt_head_prefers_user_text_for_titles() {
        // DSH 标题取首条 prompt 文本前缀：用户原话必须原样排第一。
        assert_eq!(dsh_prompt_head("  讲解下商机流程 ", &[]), "讲解下商机流程");
        // 纯媒体消息给可读占位，别让标题回落到规则文案。
        let image = crate::wecom_proto::MediaRef {
            kind: "image".into(),
            protocol: String::new(),
            url: String::new(),
            media_id: None,
            filename: None,
            aeskey: None,
        };
        assert_eq!(
            dsh_prompt_head("", std::slice::from_ref(&image)),
            "（1 张图片附件）"
        );
        let file = crate::wecom_proto::MediaRef {
            kind: "file".into(),
            protocol: String::new(),
            url: String::new(),
            media_id: None,
            filename: Some("报价单.xlsx".into()),
            aeskey: None,
        };
        assert_eq!(
            dsh_prompt_head("", std::slice::from_ref(&file)),
            "（文件附件：报价单.xlsx）"
        );
        assert_eq!(dsh_prompt_head("  ", &[]), "（空消息）");
    }

    #[test]
    fn capability_card_leaves_entity_extraction_to_engine() {
        // 引擎优先：能力卡不再嵌入宿主抽到的 OrderService 等线索工序。
        let r = capability_card("tianji", "auto", "doc", true);
        assert!(r.contains("自行决定查什么"), "{r}");
        assert!(!r.contains("已识别线索"), "{r}");
        assert!(!r.contains("OrderService"), "{r}");
    }

    #[test]
    fn enhance_injection_status_tokens() {
        assert_eq!(
            enhance_injection_status(false, "有文案", ""),
            "skipped_disabled"
        );
        assert_eq!(enhance_injection_status(true, "  ", ""), "skipped_empty");
        assert_eq!(
            enhance_injection_status(true, "规则", "【增强提示】\n规则"),
            "injected"
        );
    }

    #[test]
    fn build_enhance_block_uses_group_or_dm_and_skips_when_off() {
        assert_eq!(
            build_enhance_block("single", false, "私聊提示", "u1", None, "m1"),
            ""
        );
        assert_eq!(
            build_enhance_block("group", true, "   ", "u1", Some("c1"), "m1"),
            ""
        );
        let dm = build_enhance_block("single", true, "私聊口语", "user-a", None, "msg-1");
        assert!(dm.contains("【增强提示】\n私聊口语"), "{dm}");
        assert!(dm.contains("<wecom_im_source>"), "{dm}");
        assert!(dm.contains("conversationType=dm"), "{dm}");
        assert!(dm.contains("senderId=user-a"), "{dm}");
        assert!(dm.contains("msgid=msg-1"), "{dm}");
        assert!(!dm.contains("chatId="), "私聊不写 chatId：{dm}");

        let group =
            build_enhance_block("group", true, "群聊简洁", "user-b", Some("chat-9"), "msg-2");
        assert!(group.contains("【增强提示】\n群聊简洁"), "{group}");
        assert!(group.contains("conversationType=group"), "{group}");
        assert!(group.contains("chatId=chat-9"), "{group}");
        assert!(group.contains("senderId=user-b"), "{group}");

        let group_no_chat = build_enhance_block("GROUP", true, "x", "u", None, "m");
        assert!(
            group_no_chat.contains("conversationType=group"),
            "{group_no_chat}"
        );
        assert!(
            !group_no_chat.contains("chatId="),
            "缺 chatid 不臆造：{group_no_chat}"
        );
    }

    fn orch_test(sock: Arc<WecomSocket>) -> Orchestrator {
        let dsh = Arc::new(crate::wecom_dsh::DshEngine::new());
        let sky = Arc::new(Mutex::new((String::new(), String::new())));
        let tz = Arc::new(Mutex::new(None));
        Orchestrator::new(sock, dsh, "test".into(), sky, tz)
    }

    #[tokio::test]
    async fn orchestrator_stores_enhance_prompts_after_apply_fields() {
        let orch = orch_test(Arc::new(WecomSocket::new()));
        *orch.enhance_dm_enabled.lock().await = true;
        *orch.enhance_group_enabled.lock().await = false;
        *orch.enhance_dm.lock().await = "dm-rule".into();
        *orch.enhance_group.lock().await = "group-rule".into();
        assert!(*orch.enhance_dm_enabled.lock().await);
        assert!(!*orch.enhance_group_enabled.lock().await);
        assert_eq!(orch.enhance_dm.lock().await.as_str(), "dm-rule");
        assert_eq!(orch.enhance_group.lock().await.as_str(), "group-rule");
        let dm_block = build_enhance_block(
            "single",
            *orch.enhance_dm_enabled.lock().await,
            &orch.enhance_dm.lock().await,
            "u",
            None,
            "m",
        );
        assert!(dm_block.contains("dm-rule"), "{dm_block}");
        let group_block = build_enhance_block(
            "group",
            *orch.enhance_group_enabled.lock().await,
            &orch.enhance_group.lock().await,
            "u",
            Some("c"),
            "m",
        );
        assert!(group_block.is_empty(), "群聊开关关时应为空：{group_block}");
    }

    #[test]
    fn new_session_busy_and_stop_idle_copy_names_scope() {
        let group = new_session_busy_message(true);
        assert!(group.contains("本群聊"), "{group}");
        assert!(group.contains("私聊是另一路会话"), "{group}");
        assert!(group.contains("停止"), "{group}");
        let dm = new_session_busy_message(false);
        assert!(dm.contains("本私聊"), "{dm}");
        assert!(dm.contains("群聊是另一路会话"), "{dm}");

        let idle = stop_idle_message(false);
        assert_eq!(idle, "当前没有正在进行的任务。");
        let other = stop_idle_message(true);
        assert!(other.contains("当前没有正在进行的任务"), "{other}");
        assert!(other.contains("其他会话"), "{other}");
        assert!(other.contains("停止") && other.contains("进度"), "{other}");
    }

    #[test]
    fn stop_command_detection() {
        // 纯停止指令判真
        for q in [
            "停止",
            "停",
            "别查了",
            "取消",
            "停止任务",
            "stop",
            "cancel",
            "abort now",
            "停。",
            " 停止 ",
        ] {
            assert!(is_stop_command(q), "应判停止：{q}");
        }
        // 含实质排障内容的不拦
        for q in [
            "停止服务一直报错",
            "停车场接口超时排查下",
            "订单停滞了怎么回事",
            "介绍下停机流程",
            "stop service 为什么挂了",
        ] {
            assert!(!is_stop_command(q), "不该判停止：{q}");
        }
        assert!(!is_stop_command(""));
    }

    #[test]
    fn approvals_are_bound_to_bot_user_chat_and_session() {
        let a = crate::wecom_channel::ApprovalOwner {
            bot: "b".into(),
            chat: "g".into(),
            user: "u".into(),
            session: "t".into(),
        };
        assert!(a.matches(&a));
        for b in [
            crate::wecom_channel::ApprovalOwner {
                user: "v".into(),
                ..a.clone()
            },
            crate::wecom_channel::ApprovalOwner {
                chat: "g2".into(),
                ..a.clone()
            },
            crate::wecom_channel::ApprovalOwner {
                bot: "b2".into(),
                ..a.clone()
            },
            crate::wecom_channel::ApprovalOwner {
                session: "t2".into(),
                ..a.clone()
            },
        ] {
            assert!(!a.matches(&b));
        }
        assert!(is_approval_text("AB12 1"));
        assert!(!is_approval_text("AB12 1 然后继续"));
    }

    #[tokio::test]
    async fn retirement_after_planning_closes_original_stream_before_socket_stop() {
        let sock = Arc::new(WecomSocket::new());
        let (mut frames, writer) = sock.capture_test_frames().await;
        let orch = orch_test(sock.clone());
        let request = "wecom-retire-real-pattern";
        let stream = "stream-retire-real-pattern";
        crate::wecom_reply::register(stream);
        crate::wecom_progress::begin("retire-pattern-session", request);
        crate::wecom_progress::phase(request, "planning");
        orch.reply_targets
            .lock()
            .await
            .insert(request.into(), ("old-bot-request".into(), stream.into()));
        let previous = orch.current_generation();
        orch.retire("channel_changed").await;
        assert_ne!(previous, orch.current_generation());
        assert!(orch.retiring.load(Ordering::SeqCst));
        let raw = frames
            .try_recv()
            .expect("old request must have an actual finish frame");
        let frame: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(frame["headers"]["req_id"], "old-bot-request");
        assert_eq!(frame["body"]["stream"]["id"], stream);
        assert_eq!(frame["body"]["stream"]["finish"], true);
        assert!(frame["body"]["stream"]["content"]
            .as_str()
            .unwrap()
            .contains("已中断"));
        assert!(crate::wecom_reply::finish(stream, "late model").is_none());
        assert!(
            crate::wecom_progress::status_reply("retire-pattern-session").contains("通道已变更")
        );
        sock.stop().await;
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn retirement_preserves_already_frozen_completion_and_closes_queued_reply() {
        let sock = Arc::new(WecomSocket::new());
        let (mut frames, writer) = sock.capture_test_frames().await;
        let orch = orch_test(sock.clone());
        crate::wecom_reply::register("stream-retire-done");
        crate::wecom_reply::finish("stream-retire-done", "completed first");
        crate::wecom_reply::register("stream-retire-queued");
        orch.reply_targets.lock().await.insert(
            "wecom-retire-done".into(),
            ("old-1".into(), "stream-retire-done".into()),
        );
        orch.reply_targets.lock().await.insert(
            "wecom-retire-queued".into(),
            ("old-2".into(), "stream-retire-queued".into()),
        );
        orch.retire("channel_restart").await;
        let raw = frames.try_recv().unwrap();
        let frame: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(frame["headers"]["req_id"], "old-2");
        assert!(frames.try_recv().is_err());
        assert!(crate::wecom_reply::final_text("stream-retire-done")
            .unwrap()
            .contains("completed first"));
        sock.stop().await;
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn delegated_cancel_is_exact_and_session_remains_reusable() {
        let sock = Arc::new(WecomSocket::new());
        let (mut frames, writer) = sock.capture_test_frames().await;
        let orch = orch_test(sock.clone());
        let old = "delegated-old-cancel";
        let next = "delegated-next-cancel";
        let old_request = format!("wecom-{old}");
        let next_request = format!("wecom-{next}");
        let _old_guard = crate::cancellation::CancelGuard::new(&old_request);
        let _next_guard = crate::cancellation::CancelGuard::new(&next_request);
        crate::wecom_reply::register(&format!("stream-{old}"));
        crate::wecom_reply::register(&format!("stream-{next}"));
        orch.running.lock().await.insert(
            "same-session".into(),
            RunningTurn {
                req_id: next.into(),
                stream_id: format!("stream-{next}"),
                initiator: "owner".into(),
                cancel: CancelHandle::Tianji {
                    request_id: next_request.clone(),
                },
            },
        );
        let generation = orch.current_generation();
        orch.cancel_turn(old).await;
        sock.flush().await.unwrap();
        assert!(crate::cancellation::is_cancelled(&old_request));
        assert!(!crate::cancellation::is_cancelled(&next_request));
        assert!(!orch.retiring.load(Ordering::SeqCst));
        assert_eq!(generation, orch.current_generation());
        assert!(crate::wecom_reply::is_finished(&format!("stream-{old}")));
        assert!(!crate::wecom_reply::is_finished(&format!("stream-{next}")));
        let frame: serde_json::Value = serde_json::from_str(&frames.try_recv().unwrap()).unwrap();
        assert_eq!(frame["headers"]["req_id"], old);
        sock.stop().await;
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn codex_cancellation_targets_one_turn_and_suppresses_late_final() {
        let sock = Arc::new(WecomSocket::new());
        let (mut frames, writer) = sock.capture_test_frames().await;
        let orch = orch_test(sock.clone());
        let (first, first_rx) = tokio::sync::watch::channel(false);
        let (other, other_rx) = tokio::sync::watch::channel(false);
        for (session, id, cancel) in [
            ("session-a", "codex-cancel-a", first),
            ("session-b", "codex-cancel-b", other),
        ] {
            let stream_id = format!("stream-{id}");
            assert!(crate::wecom_reply::register(&stream_id));
            orch.running.lock().await.insert(
                session.into(),
                RunningTurn {
                    req_id: id.into(),
                    stream_id,
                    initiator: "owner".into(),
                    cancel: CancelHandle::Codex { cancel, request_id: id.into() },
                },
            );
        }
        orch.cancel_turn("codex-cancel-a").await;
        assert!(*first_rx.borrow());
        assert!(!*other_rx.borrow());
        assert!(freeze_finish("stream-codex-cancel-a", "late answer").is_none());
        send_finish(
            &sock,
            "codex-cancel-b",
            "stream-codex-cancel-b",
            "other answer",
        )
        .await;
        sock.flush().await.unwrap();
        let first_frame: serde_json::Value =
            serde_json::from_str(&frames.try_recv().unwrap()).unwrap();
        let other_frame: serde_json::Value =
            serde_json::from_str(&frames.try_recv().unwrap()).unwrap();
        assert_eq!(first_frame["headers"]["req_id"], "codex-cancel-a");
        assert_eq!(other_frame["headers"]["req_id"], "codex-cancel-b");
        assert!(frames.try_recv().is_err());
        sock.stop().await;
        writer.await.unwrap();
    }

    #[test]
    fn codex_scope_and_history_are_bounded() {
        let config = CodexConfig {
            profile_id: "p".into(),
            profile_revision: 1,
            binding_revision: 1,
            ..Default::default()
        };
        let scope = config.history_scope("roots-a");
        assert_ne!(scope, config.history_scope("roots-b"));
        let rebound = CodexConfig {
            binding_revision: 2,
            ..config
        };
        assert_ne!(scope, rebound.history_scope("roots-a"));
        let mut history = Vec::new();
        for i in 0..12 {
            history.push(crate::ai_commands::ChatTurn {
                role: "user".into(),
                content: format!("question-{i} {}", "x".repeat(3000)),
            });
            history.push(crate::ai_commands::ChatTurn {
                role: "assistant".into(),
                content: "y".repeat(5000),
            });
        }
        let input = codex_input("current question", &history);
        assert!(input.contains("question-11"));
        assert!(!input.contains("question-0 "));
        assert!(input.ends_with("current question"));
        assert!(input.chars().count() < 19_000);
    }

    #[tokio::test]
    async fn welcome_text_uses_configured_self_intro_or_default() {
        let orch = orch_test(Arc::new(WecomSocket::new()));
        assert_eq!(orch.welcome_text().await, DEFAULT_SELF_INTRO);
        *orch.self_intro.lock().await = "   ".into();
        assert_eq!(orch.welcome_text().await, DEFAULT_SELF_INTRO);
        let configured = "你好！我是测试助手\n\n· 业务/功能";
        *orch.self_intro.lock().await = configured.into();
        assert_eq!(orch.welcome_text().await, configured);
        // Mirror on_event enter_chat: welcome frame body equals configured intro.
        let frame: serde_json::Value = serde_json::from_str(&wecom_proto::respond_welcome_text(
            "welcome-req",
            &orch.welcome_text().await,
        ))
        .unwrap();
        assert_eq!(frame["cmd"], "aibot_respond_welcome_msg");
        assert_eq!(frame["body"]["text"]["content"], configured);
    }

    #[tokio::test]
    async fn configured_intro_replies_to_new_conversation_greeting_without_ai() {
        let sock = Arc::new(WecomSocket::new());
        let (mut frames, writer) = sock.capture_test_frames().await;
        let orch = orch_test(sock.clone());
        let configured = "你好！我是测试助手\n\n· 业务/功能\n· 技术/代码\n· 线上日志查询";
        *orch.self_intro.lock().await = configured.into();
        for (i, input) in ["新对话，你好", "新会话，你是谁？", "你好", "你是谁"]
            .iter()
            .enumerate()
        {
            let text = crate::wecom_investigation_query::new_session_remainder(input)
                .unwrap_or_else(|| input.to_string());
            let stream = format!("stream-intro-fixture-{i}");
            crate::wecom_reply::register(&stream);
            assert!(orch.reply_self_intro("intro-old-req", &stream, &text).await);
            sock.flush().await.unwrap();
            let frame: serde_json::Value =
                serde_json::from_str(&frames.try_recv().unwrap()).unwrap();
            assert_eq!(frame["body"]["stream"]["finish"], true);
            let body = frame["body"]["stream"]["content"].as_str().unwrap();
            assert!(body.starts_with(configured));
            assert!(body[configured.len()..].starts_with("\n\n⏱"));
            assert_eq!(orch.admission.active(), 0);
            assert!(orch.running.lock().await.is_empty());
        }
        for input in [
            "你好，帮我查日志",
            "新对话，你好，帮我查订单",
            "介绍一下采购流程",
        ] {
            let text = crate::wecom_investigation_query::new_session_remainder(input)
                .unwrap_or_else(|| input.to_string());
            assert!(
                !orch
                    .reply_self_intro("unused", "stream-intro-business", &text)
                    .await
            );
        }
        assert!(frames.try_recv().is_err());
        sock.stop().await;
        writer.await.unwrap();
    }

    #[test]
    fn self_intro_short_phrases_route_without_model() {
        for phrase in [
            "你是谁",
            "您是谁",
            "你是什么助手",
            "你叫什么",
            "你叫啥",
            "你好",
            "您好！",
            "嗨",
            "哈喽",
            "hi",
            "HELLO?",
            "早上好",
            "介绍一下",
            "介绍下自己",
            "介绍一下你自己",
            "自我介绍",
            "你是干嘛的",
            "你能做什么",
            "你会什么",
            "能做什么",
            "你有什么用",
            "你有什么功能",
            "who are you",
            "WHAT CAN YOU DO",
            "Introduce yourself",
            // 包含常见标点/空白包围的完整短句仍然命中
            "你是谁？",
            " 你是谁！",
            "介绍一下！！",
            "你能做什么？？？",
        ] {
            assert!(is_self_intro_command(phrase), "应判为自我介绍：{phrase}");
        }
        for phrase in [
            "",
            " ",
            "你是谁开发的能给我讲讲吗",
            "你好，帮我查日志",
            "hello 查一下接口",
            "您好 请问采购流程",
            "新对话，你好",
            "介绍一下采购流程怎么走",
            "你能做什么样的接口压测",
            "stop",
            "进度",
            "任务状态",
            "whoareyou",
            "介绍一下这个订单",
            "/你是谁",
            "@bot 你是谁 顺便查一下日志",
        ] {
            assert!(!is_self_intro_command(phrase), "不该判为自我介绍：{phrase}");
        }
    }

    #[test]
    fn set_max_jobs_clamps_out_of_range() {
        let orch = orch_test(Arc::new(WecomSocket::new()));
        orch.set_max_jobs(4);
        assert_eq!(orch.admission.limit(), 4);
        // 0 / 越界回落默认
        orch.set_max_jobs(0);
        assert_eq!(
            orch.admission.limit(),
            crate::wecom_admission::DEFAULT_LIMIT
        );
        orch.set_max_jobs(99);
        assert_eq!(
            orch.admission.limit(),
            crate::wecom_admission::DEFAULT_LIMIT
        );
        orch.set_max_jobs(32);
        assert_eq!(orch.admission.limit(), 32);
        orch.set_max_jobs(33);
        assert_eq!(orch.admission.limit(), 2);
    }

    #[test]
    fn wecom_attach_markers_are_stripped_from_visible_markdown() {
        let raw = "## 结果\n已生成报告\nWECOM_ATTACH:D:/tmp/a.png\nwecom_attach: ./notes.txt\n收尾";
        let (visible, paths) = split_wecom_attach(raw);
        assert_eq!(visible, "## 结果\n已生成报告\n收尾");
        assert_eq!(
            paths,
            vec!["D:/tmp/a.png".to_string(), "./notes.txt".to_string()]
        );
        assert_eq!(
            strip_wecom_attach_markers("hello\nWECOM_ATTACH:x.png\nworld"),
            "hello\nworld"
        );
        assert!(split_wecom_attach("no markers").1.is_empty());
    }

    #[test]
    fn reply_output_rules_forbid_mermaid_and_require_text_ascii_flow() {
        let rules = reply_output_rules();
        assert!(
            rules.len() < 1000,
            "短约束不应再塞长说明书: len={}",
            rules.len()
        );
        assert!(
            rules.contains("禁止") && rules.to_ascii_lowercase().contains("mermaid"),
            "{rules}"
        );
        assert!(rules.contains("```text"), "{rules}");
        assert!(rules.contains("①") && rules.contains("L-"), "{rules}");
        assert!(
            rules.to_ascii_lowercase().contains("plantuml")
                || rules.to_ascii_lowercase().contains("graphviz"),
            "{rules}"
        );
        assert!(
            rules.contains("相对路径") && rules.contains("盘符") && rules.contains("绝对路径"),
            "应对用户隐藏盘符/根路径: {rules}"
        );
        assert!(
            rules.contains("COS") && rules.to_ascii_lowercase().contains("web_fetch"),
            "应禁止模型去拉企微 COS 临时链: {rules}"
        );
        assert!(
            !rules.contains("请加粗") && rules.contains("自行判断") && rules.contains("##"),
            "是否加粗交由模型自行判断，不写死强制措辞: {rules}"
        );
        assert!(rules.contains("勿用 HTML"), "仍禁 HTML: {rules}");
        for leaked in [
            "在售商品",
            "自动报价",
            "螺纹钢",
            "手工报价",
            "货源：三个来源",
        ] {
            assert!(
                !rules.contains(leaked),
                "不应再内嵌商机示例 {leaked}: {rules}"
            );
        }
    }

    #[test]
    fn rewrite_diagram_fences_turns_mermaid_into_text_ascii_keeps_other_code() {
        let raw = r#"## 二、主流程图

```mermaid
flowchart TD
  A[客户在渠道发消息 / 企微]
  B[渠道接收]
  C{拦截闸门}
  A --> B --> C
  C -->|命中黑名单| X[消息丢弃]
  C -->|通过| D[AI 识别拆词]
```

```rust
fn ok() {}
```
"#;
        let out = rewrite_diagram_fences(raw);
        assert!(!out.contains("企微不支持流程图渲染"), "{out}");
        assert!(out.contains("```text"), "{out}");
        assert!(
            out.contains("①") || out.contains("客户在渠道发消息"),
            "{out}"
        );
        assert!(out.contains("拦截闸门"), "{out}");
        assert!(
            out.contains("L-") || out.contains("命中黑名单") || out.contains("消息丢弃"),
            "{out}"
        );
        assert!(!out.contains("```mermaid"), "{out}");
        assert!(out.contains("```rust"), "普通代码块应保留：{out}");
        assert!(out.contains("fn ok()"), "{out}");
    }

    #[test]
    fn prepare_visible_markdown_strips_attach_and_mermaid() {
        let raw = "说明\nWECOM_ATTACH:D:/a.png\n```mermaid\nflowchart TD\n  A[步骤甲]\n```\n";
        let out = prepare_wecom_visible_markdown(raw);
        assert!(!out.contains("WECOM_ATTACH"), "{out}");
        assert!(!out.contains("```mermaid"), "{out}");
        assert!(out.contains("```text"), "{out}");
        assert!(out.contains("步骤甲"), "{out}");
    }

    #[test]
    fn stream_visible_answer_hides_incomplete_log_query_mark() {
        let snap = format!(
            "初步结论：少报了一个商品\n{}{{\"queries\":[{{\"keywords\":[\"1457\"]}}]}}",
            crate::wecom_investigation_plan::WECOM_LOG_QUERY_MARK
        );
        let out = stream_visible_answer(&snap);
        assert!(out.contains("初步结论"), "{out}");
        assert!(
            !out.contains(crate::wecom_investigation_plan::WECOM_LOG_QUERY_MARK),
            "{out}"
        );
        assert!(!out.contains("queries"), "{out}");
    }

    #[test]
    fn query_window_falls_back_to_model_request_fields() {
        let zone = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        let q = query_window_for_model_log_requests(
            &[serde_json::json!({
                "keywords": ["1457030839301648384"],
                "start": "2026-11-03T15:00:00+08:00",
                "end": "2026-11-03T16:00:00+08:00",
                "service": "quote"
            })],
            zone,
        )
        .expect("应能从模型 queries 拼出窗口");
        assert_eq!(q.start, "2026-11-03T15:00:00+08:00");
        assert_eq!(q.end, "2026-11-03T16:00:00+08:00");
        assert_eq!(q.service.as_deref(), Some("quote"));
        assert!(q.keywords.iter().any(|k| k.contains("1457030839301648384")));
        assert!(query_window_for_model_log_requests(&[], zone).is_none());
    }
}
