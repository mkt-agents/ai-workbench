//! Account-scoped IM lifecycle. Channel adapters share the mature IM orchestrator;
//! profile configuration is a snapshot, while cursors, approvals and jobs stay local.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, State};
use tokio::sync::{oneshot, Mutex};

use crate::wecom_channel::{BotRuntime, WecomApplyRequest, WecomState};
use crate::wecom_proto::MsgCallback;
use crate::wecom_ws::VirtualSender;
use crate::weixin_ilink::{IlinkClient, WeixinMessage};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeixinCredentials {
    pub bot_token: String,
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub base_url: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRequest {
    pub account_id: String,
    pub channel: String,
    pub profile_id: String,
    #[serde(default)]
    pub profile_revision: u64,
    pub config: WecomApplyRequest,
    #[serde(default)]
    pub weixin: Option<WeixinCredentials>,
}

#[derive(Debug, Deserialize)]
pub struct ApplyRequest {
    pub bots: Vec<BotRequest>,
    #[serde(default, rename = "workspaceRevision")]
    pub workspace_revision: Option<u64>,
}

struct PollHandle {
    stop: oneshot::Sender<()>,
    done: oneshot::Receiver<()>,
}
struct Account {
    request: BotRequest,
    runtime_id: String,
    bot: Arc<BotRuntime>,
    poll: Mutex<Option<PollHandle>>,
    error: Arc<Mutex<String>>,
    started: Instant,
}

pub struct ImRuntimeState {
    accounts: Mutex<HashMap<String, Arc<Account>>>,
    apply_lock: Mutex<()>,
    tasks: Mutex<HashMap<String, TaskRun>>,
    task_sessions: Mutex<HashMap<String, Arc<TaskSession>>>,
    task_start_lock: Mutex<()>,
}

impl ImRuntimeState {
    pub fn new() -> Self {
        Self {
            accounts: Mutex::new(HashMap::new()),
            apply_lock: Mutex::new(()),
            tasks: Mutex::new(HashMap::new()),
            task_sessions: Mutex::new(HashMap::new()),
            task_start_lock: Mutex::new(()),
        }
    }
}

pub(crate) fn reject_migrated_legacy_apply(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<crate::DbState>();
    let conn = state
        .conn
        .lock()
        .map_err(|_| "IM 数据库锁不可用".to_string())?;
    if crate::im_workspace::load(&conn)?.is_some() {
        return Err(
            "IM 配置已迁移，请在 IM 机器人平台保存并应用；旧通道配置不能覆盖新平台。".into(),
        );
    }
    Ok(())
}

pub(crate) async fn diagnostic_scope_for_bot(app: &AppHandle, bot_id: &str) -> Option<Value> {
    let state = app.try_state::<ImRuntimeState>()?;
    let account = state
        .accounts
        .lock()
        .await
        .values()
        .find(|account| account.runtime_id == bot_id)
        .cloned();
    if let Some(account) = account {
        return Some(
            json!({"channel":account.request.channel,"accountId":account.request.account_id,
            "profileId":account.request.profile_id,"profileRevision":account.request.profile_revision}),
        );
    }
    let task = state
        .tasks
        .lock()
        .await
        .values()
        .find(|run| scoped_identity("task", &run.origin_id) == bot_id)
        .map(|run| run.origin_id.clone());
    task.map(
        |origin| json!({"channel":"local","accountId":bot_id,"profileId":task_profile_id(&origin)}),
    )
}

pub(crate) async fn runtime_bot_for_skill(app: &AppHandle, bot_id: &str) -> Option<Arc<crate::wecom_channel::BotRuntime>> {
    let state = app.try_state::<ImRuntimeState>()?;
    let accounts = state.accounts.lock().await;
    accounts.values().find(|account| account.runtime_id == bot_id).map(|account| account.bot.clone())
}

fn task_profile_id(origin: &str) -> String {
    serde_json::from_str::<(String, String)>(origin)
        .map(|(profile, _)| profile)
        .unwrap_or_default()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotStatus {
    account_id: String,
    channel: String,
    profile_id: String,
    state: String,
    detail: String,
    last_error: String,
    active_jobs: usize,
    waiting_jobs: usize,
    max_jobs: usize,
    shared_tasks: usize,
    connected_ms: Option<u64>,
    engine: String,
}
#[derive(Debug, Serialize)]
pub struct RuntimeStatus {
    bots: Vec<BotStatus>,
}

fn scoped_identity(channel: &str, account: &str) -> String {
    let tuple = serde_json::to_vec(&(channel, account)).expect("string tuple");
    format!("im-{channel}-{:x}", Sha256::digest(tuple))
}

fn cursor_path(app: &AppHandle, account: &str) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("im-cursors")
        .join(format!("{}.txt", scoped_identity("weixin", account))))
}

/// Private Weixin text and media messages enter the shared engine. Message IDs
/// are account-scoped before entering global reply/progress/approval registries.
fn normalize_message(account: &str, msg: &WeixinMessage) -> Option<MsgCallback> {
    if msg.message_type.unwrap_or(1) != 1
        || msg
            .group_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    {
        return None;
    }
    let userid = msg.from_user_id.as_deref()?.trim();
    if userid.is_empty() || msg.context_token.as_deref()?.trim().is_empty() {
        return None;
    }
    let text = crate::weixin_ilink::extract_text(msg);
    let (media, media_error) = crate::weixin_ilink::extract_media(msg);
    if text.trim().is_empty() && media.is_empty() && media_error.is_none() {
        return None;
    }
    let raw_id = msg
        .message_id
        .as_ref()
        .map(Value::to_string)
        .or_else(|| msg.seq.map(|n| n.to_string()))?;
    let id = scoped_identity(
        "weixin-message",
        &serde_json::to_string(&(account, raw_id)).ok()?,
    );
    Some(MsgCallback {
        req_id: id.clone(),
        msgid: id,
        chattype: "single".into(),
        chatid: None,
        userid: userid.into(),
        msgtype: if media.is_empty() { "text" } else if text.trim().is_empty() { "media" } else { "mixed" }.into(),
        text,
        quote_text: None,
        media,
        voice_empty: false,
        media_error,
        body_mentioned: None,
    })
}

#[derive(Debug, PartialEq, Eq)]
struct TextReply {
    request: String,
    text: String,
    final_reply: bool,
    markdown: bool,
    feedback: Option<crate::weixin_feedback::FeedbackKind>,
}

/// The iLink sender consumes text, markdown, progress and approval frames here.
/// Binary media is sent through the registered media target after host checks.
fn text_reply(raw: &str) -> Result<Option<TextReply>, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let request = v
        .pointer("/headers/req_id")
        .and_then(Value::as_str)
        .ok_or("IM reply missing request id")?
        .to_string();
    let kind = v
        .pointer("/body/msgtype")
        .and_then(Value::as_str)
        .unwrap_or("");
    let feedback = v
        .pointer("/body/_imFeedback")
        .and_then(Value::as_str)
        .and_then(crate::weixin_feedback::FeedbackKind::parse);
    let (text, final_reply, markdown) = match kind {
        "stream" => {
            let text = v
                .pointer("/body/stream/content")
                .and_then(Value::as_str)
                .unwrap_or("");
            let finish = v
                .pointer("/body/stream/finish")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let approval = text.trim_start().starts_with('🔐');
            if !finish && !approval && feedback.is_none() {
                return Ok(None);
            }
            let approval_stream = v
                .pointer("/body/stream/id")
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("appr-"));
            (text, finish && !approval && !approval_stream, false)
        }
        "markdown" => (
            v.pointer("/body/markdown/content")
                .and_then(Value::as_str)
                .unwrap_or(""),
            false,
            true,
        ),
        "text" => (
            v.pointer("/body/text/content")
                .and_then(Value::as_str)
                .unwrap_or(""),
            true,
            false,
        ),
        _ => return Err("当前微信私聊支持文本、图片和文件，暂不支持卡片消息。".into()),
    };
    if text.is_empty() {
        return Ok(None);
    }
    Ok(Some(TextReply {
        request,
        text: text.replace("在企微里确认", "在当前聊天里确认"),
        final_reply,
        markdown,
        feedback,
    }))
}

type ReplyTargets = Arc<Mutex<HashMap<String, (String, String, Instant)>>>;
type WeixinTextSender = Arc<
    dyn Fn(
            String,
            String,
            String,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

fn weixin_sender(client: IlinkClient, targets: ReplyTargets, app: AppHandle) -> VirtualSender {
    weixin_sender_with(
        Arc::new(move |user, text, token| {
            let client = client.clone();
            Box::pin(async move {
                client
                    .send_text_chunked(&user, &text, &token)
                    .await
                    .map(|_| ())
            })
        }),
        targets,
        Some(app),
    )
}

fn weixin_sender_with(
    send: WeixinTextSender,
    targets: ReplyTargets,
    app: Option<AppHandle>,
) -> VirtualSender {
    use crate::weixin_feedback::{FeedbackKind, FeedbackState};
    let rich_sent = Arc::new(Mutex::new(HashSet::<String>::new()));
    let pending_rich = Arc::new(Mutex::new(HashMap::<String, String>::new()));
    let feedback_states = Arc::new(Mutex::new(
        HashMap::<String, (FeedbackState, Instant)>::new(),
    ));
    let epoch = Instant::now();
    Arc::new(move |raw| {
        let send = Arc::clone(&send);
        let targets = Arc::clone(&targets);
        let rich_sent = Arc::clone(&rich_sent);
        let pending_rich = Arc::clone(&pending_rich);
        let feedback_states = Arc::clone(&feedback_states);
        let app = app.clone();
        Box::pin(async move {
            let Some(reply) = text_reply(&raw)? else {
                return Ok(());
            };
            let target = targets
                .lock()
                .await
                .get(&reply.request)
                .cloned()
                .ok_or("微信回复目标已过期")?;
            {
                let mut states = feedback_states.lock().await;
                states.retain(|_, (_, seen)| seen.elapsed() < Duration::from_secs(3600));
                if states.len() >= 2048 && !states.contains_key(&reply.request) {
                    if let Some(oldest) = states
                        .iter()
                        .min_by_key(|(_, (_, at))| *at)
                        .map(|(k, _)| k.clone())
                    {
                        states.remove(&oldest);
                    }
                }
                states
                    .entry(reply.request.clone())
                    .or_insert_with(|| (FeedbackState::default(), Instant::now()))
                    .1 = Instant::now();
            }
            if let Some(kind) = reply.feedback {
                let request = format!("wecom-{}", reply.request);
                // A final may already have been prepared while this status sat
                // in the outbox. Never append "still working" after completion.
                if kind != FeedbackKind::Received
                    && crate::wecom_reply::is_finished(&format!("stream-{}", reply.request))
                {
                    return Ok(());
                }
                let waiting = if let Some(state) =
                    app.as_ref().and_then(|app| app.try_state::<WecomState>())
                {
                    state
                        .pending_approvals
                        .lock()
                        .await
                        .values()
                        .any(|pending| {
                            pending.request_id == request
                                || pending.request_id
                                    == format!("wecom-preflight-{}", reply.request)
                        })
                } else {
                    false
                };
                let text = feedback_states
                    .lock()
                    .await
                    .get(&reply.request)
                    .and_then(|(state, _)| state.message(kind, epoch.elapsed(), waiting));
                let Some(text) = text else {
                    return Ok(());
                };
                // A slow best-effort acknowledgement must not hold a final or
                // an approval behind the protocol's normal 20 second timeout.
                match tokio::time::timeout(Duration::from_secs(3), send(target.0, text, target.1))
                    .await
                {
                    Ok(Ok(())) => {
                        if let Some((state, _)) =
                            feedback_states.lock().await.get_mut(&reply.request)
                        {
                            state.delivered(kind, epoch.elapsed());
                        }
                    }
                    result => crate::wecom_diagnostics::record(
                        &request,
                        "feedback",
                        "failed",
                        Some(if result.is_err() {
                            "timeout"
                        } else {
                            "send_failed"
                        }),
                        None,
                        json!({}),
                    ),
                }
                return Ok(());
            }
            if reply.text.trim_start().starts_with('🔐') {
                if feedback_states
                    .lock()
                    .await
                    .get(&reply.request)
                    .is_some_and(|(state, _)| state.terminal())
                {
                    return Ok(());
                }
                send(target.0, reply.text, target.1).await?;
                if let Some((state, _)) = feedback_states.lock().await.get_mut(&reply.request) {
                    state.approval_delivered(epoch.elapsed());
                }
                return Ok(());
            }
            if reply.final_reply || reply.markdown {
                if let Some((state, _)) = feedback_states.lock().await.get_mut(&reply.request) {
                    state.finish();
                }
            }
            if reply.final_reply && rich_sent.lock().await.remove(&reply.request) {
                return Ok(());
            }
            if reply.markdown {
                pending_rich
                    .lock()
                    .await
                    .insert(reply.request.clone(), reply.text.clone());
            }
            let text = if reply.final_reply {
                pending_rich
                    .lock()
                    .await
                    .remove(&reply.request)
                    .unwrap_or(reply.text.clone())
            } else {
                reply.text.clone()
            };
            send(target.0, text, target.1).await?;
            if reply.markdown {
                pending_rich.lock().await.remove(&reply.request);
                rich_sent.lock().await.insert(reply.request);
            }
            Ok(())
        })
    })
}

async fn poll_weixin(
    app: AppHandle,
    account: Arc<Account>,
    client: IlinkClient,
    targets: ReplyTargets,
    path: PathBuf,
    mut stop: oneshot::Receiver<()>,
) {
    let mut cursor = std::fs::read_to_string(&path).unwrap_or_default();
    let mut backoff = Duration::from_millis(500);
    loop {
        let result = tokio::select! { biased; _ = &mut stop => break, value = client.get_updates(&cursor) => value };
        let batch = match result {
            Ok(batch) => batch,
            Err(e) => {
                *account.error.lock().await = e;
                tokio::select! { biased; _ = &mut stop => break, _ = tokio::time::sleep(backoff) => {} }
                backoff = (backoff * 2).min(Duration::from_secs(8));
                continue;
            }
        };
        let code = batch
            .errcode
            .filter(|n| *n != 0)
            .or(batch.ret.filter(|n| *n != 0));
        if let Some(code) = code {
            *account.error.lock().await = format!(
                "微信 getupdates 错误 {code}：{}",
                batch.errmsg.unwrap_or_default()
            );
            if code == -14 {
                break;
            }
            tokio::select! { biased; _ = &mut stop => break, _ = tokio::time::sleep(Duration::from_secs(2)) => {} }
            continue;
        }
        account.error.lock().await.clear();
        backoff = Duration::from_millis(500);
        for msg in batch.msgs.unwrap_or_default() {
            if account.request.weixin.as_ref().is_some_and(|creds| {
                !creds.user_id.is_empty()
                    && msg.from_user_id.as_deref() != Some(creds.user_id.as_str())
            }) {
                continue;
            }
            if let Some(inbound) = normalize_message(&account.request.account_id, &msg) {
                let mut map = targets.lock().await;
                map.retain(|_, (_, _, seen)| seen.elapsed() < Duration::from_secs(3600));
                if map.len() >= 2048 {
                    if let Some(oldest) = map
                        .iter()
                        .min_by_key(|(_, (_, _, t))| *t)
                        .map(|(k, _)| k.clone())
                    {
                        map.remove(&oldest);
                    }
                }
                map.insert(
                    inbound.req_id.clone(),
                    (
                        inbound.userid.clone(),
                        msg.context_token.clone().unwrap_or_default(),
                        Instant::now(),
                    ),
                );
                drop(map);
                let reply_request = format!("wecom-{}", inbound.msgid);
                // The target is only needed by Codex's attachment tools.  Do
                // not retain one for Tianji or DSH turns, where it cannot be
                // consumed and would unnecessarily occupy the bounded map.
                if account.bot.orch.engine.lock().await.eq_ignore_ascii_case("codex") {
                    crate::weixin_ilink::register_reply_target(
                        &account.runtime_id,
                        &reply_request,
                        client.clone(),
                        &inbound.userid,
                        msg.context_token.as_deref().unwrap_or_default(),
                    );
                }
                // handle_msg detaches execution; polling continues through model
                // work, queue waits and approvals without an additional task loop.
                account.bot.orch.handle_msg(app.clone(), inbound);
            }
        }
        if let Some(next) = batch.get_updates_buf.filter(|s| !s.is_empty()) {
            cursor = next;
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = std::fs::write(&path, &cursor) {
                *account.error.lock().await = format!("微信游标保存失败：{e}");
            }
        }
    }
}

async fn stop_account(app: &AppHandle, account: &Account) {
    if let Some(handle) = account.poll.lock().await.take() {
        let _ = handle.stop.send(());
        let _ = handle.done.await;
    }
    let state = app.state::<WecomState>();
    crate::wecom_channel::retire_channel(&state, &account.bot, "im_apply", "account_changed", &[])
        .await;
    account.bot.dsh.stop().await;
    account.bot.docgen_dsh.stop().await;
    *account.bot.applied.lock().await = None;
    state.bots.lock().await.remove(&account.runtime_id);
}

async fn start_account(app: &AppHandle, request: BotRequest) -> Result<Arc<Account>, String> {
    let mut config = request.config.clone();
    let mut prepared_weixin = None;
    if request.channel == "weixin" {
        let creds = request.weixin.as_ref().ok_or("缺少微信账号凭据")?;
        let token = crate::secret_protect::unprotect_secret(creds.bot_token.trim())
            .map_err(|_| "微信 Token 解密失败")?;
        if token.trim().is_empty() {
            return Err("缺少微信 Bot Token".into());
        }
        let client = IlinkClient::new(&creds.base_url, Some(token))?;
        config.bot_id = scoped_identity("weixin", &request.account_id);
        config.bot_secret = "virtual-private-text".into();
        config.group_policy = "disabled".into();
        prepared_weixin = Some(client);
    }
    let targets: ReplyTargets = Arc::new(Mutex::new(HashMap::new()));
    let sender = prepared_weixin
        .as_ref()
        .map(|client| weixin_sender(client.clone(), Arc::clone(&targets), app.clone()));
    let state = app.state::<WecomState>();
    let runtime_id = config.bot_id.clone();
    let bot = crate::wecom_channel::apply_bot_runtime_with_capabilities(app, &state, config, sender, true).await?;
    let account = Arc::new(Account {
        request,
        runtime_id,
        bot,
        poll: Mutex::new(None),
        error: Arc::new(Mutex::new(String::new())),
        started: Instant::now(),
    });
    if let Some(client) = prepared_weixin {
        let path = cursor_path(app, &account.request.account_id)?;
        let (stop, stopped) = oneshot::channel();
        let (done, completed) = oneshot::channel();
        let account_loop = Arc::clone(&account);
        let app_loop = app.clone();
        tauri::async_runtime::spawn(async move {
            poll_weixin(app_loop, account_loop, client, targets, path, stopped).await;
            let _ = done.send(());
        });
        *account.poll.lock().await = Some(PollHandle {
            stop,
            done: completed,
        });
    }
    Ok(account)
}

fn validate_request(request: &BotRequest) -> Result<(), String> {
    if !request.config.enabled {
        return Ok(());
    }
    let mut config = request.config.clone();
    if request.channel == "weixin" {
        let creds = request.weixin.as_ref().ok_or("缺少微信账号凭据")?;
        let token = crate::secret_protect::unprotect_secret(creds.bot_token.trim())
            .map_err(|_| "微信 Token 解密失败")?;
        if token.trim().is_empty() {
            return Err("缺少微信 Bot Token".into());
        }
        IlinkClient::new(&creds.base_url, Some(token))?;
        config.bot_id = scoped_identity("weixin", &request.account_id);
        config.bot_secret = "virtual-private-text".into();
    }
    let config = crate::wecom_channel_config::normalize_request(
        config,
        crate::secret_protect::unprotect_secret,
    )?;
    if config.bot_id.is_empty() || config.bot_secret.is_empty() {
        return Err("请填写 Bot ID 与 Secret".into());
    }
    if config
        .skywalking_timezone_offset_minutes
        .is_some_and(|v| !(-720..=840).contains(&v))
    {
        return Err("OAP时区偏移须在UTC-12至UTC+14之间".into());
    }
    if config.engine == "dsh" {
        if !std::path::Path::new(&config.workspace).is_absolute()
            || !std::path::Path::new(&config.workspace).is_dir()
        {
            return Err("DSH 工作区必须是已存在的绝对路径".into());
        }
        if crate::dsh_commands::dsh_installed_version().is_none() {
            return Err("未检测到 DeepSeek Harness".into());
        }
    } else if config.engine == "codex" {
        crate::im_codex::check_installation()?;
        crate::im_codex_files::ReadTools::new(&config.workspace, &config.doc_dir)?;
    } else if config.agent.is_none() {
        return Err("请先配置天玑模型".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn im_codex_probe() -> Result<crate::im_codex::CodexProbe, String> {
    crate::im_codex::probe().await
}

fn virtual_config(request: &BotRequest) -> WecomApplyRequest {
    let mut config = request.config.clone();
    config.bot_id = scoped_identity("weixin", &request.account_id);
    config.bot_secret = "virtual-private-text".into();
    config.group_policy = "disabled".into();
    config
}

fn keeps_polling(previous: &BotRequest, next: &BotRequest) -> bool {
    if previous.channel != "weixin"
        || next.channel != "weixin"
        || previous.account_id != next.account_id
    {
        return false;
    }
    if serde_json::to_value(&previous.weixin).ok() != serde_json::to_value(&next.weixin).ok() {
        return false;
    }
    let normalize = |r: &BotRequest| {
        crate::wecom_channel_config::normalize_request(
            virtual_config(r),
            crate::secret_protect::unprotect_secret,
        )
    };
    match (normalize(previous), normalize(next)) {
        (Ok(a), Ok(b)) => {
            !crate::wecom_channel_config::snapshot(&b)
                .delta(Some(&crate::wecom_channel_config::snapshot(&a)))
                .retire
        }
        _ => false,
    }
}

fn validate_workspace_revision(
    workspace: Option<&Value>,
    expected: Option<u64>,
) -> Result<(), String> {
    if let Some(workspace) = workspace {
        let actual = workspace["revision"].as_u64().ok_or("IM 配置版本无效")?;
        if expected != Some(actual) {
            return Err(format!(
                "IM_WORKSPACE_CONFLICT: 运行配置已更新（当前版本 {actual}），请重新加载后应用"
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProfileRefreshResult {
    pub applied: Vec<String>,
    pub failed: Vec<ProfileRefreshFailure>,
    pub not_running: Vec<String>,
}
#[derive(Debug, Serialize)]
pub(crate) struct ProfileRefreshFailure {
    pub id: String,
    pub message: String,
}

fn preserve_account_scope(next: &mut WecomApplyRequest, current: &WecomApplyRequest) {
    next.enabled = current.enabled;
    next.bot_id = current.bot_id.clone();
    next.bot_secret = current.bot_secret.clone();
    next.bot_display_name = current.bot_display_name.clone();
    next.dm_policy = current.dm_policy.clone();
    next.group_policy = current.group_policy.clone();
    next.require_mention = current.require_mention;
    next.allow_users = current.allow_users.clone();
    next.allow_groups = current.allow_groups.clone();
    next.paired_users = current.paired_users.clone();
}

fn capability_refresh_live(channel: &str, socket_state: &str, poll_alive: bool) -> bool {
    if channel == "weixin" {
        return poll_alive;
    }
    matches!(socket_state, "connected" | "connecting" | "reconnecting")
}

/// Capability saves never feed a complete enabled-account list into apply.
/// The existing lifecycle lock serializes refresh with apply/restart, and the
/// channel's own lifecycle lock retains its established hot/cold semantics.
pub(crate) async fn refresh_profiles(
    app: &AppHandle,
    profile_ids: &[String],
) -> Result<ProfileRefreshResult, String> {
    let state = app.state::<ImRuntimeState>();
    let _lock = state.apply_lock.lock().await;
    let workspace = {
        let db = app.state::<crate::DbState>();
        let conn = db.conn.lock().map_err(|_| "IM 数据库锁不可用")?;
        crate::im_workspace::load(&conn)?.ok_or("IM 配置尚未初始化")?
    };
    let accounts = state.accounts.lock().await.clone();
    let mut result = ProfileRefreshResult::default();
    for account in workspace["accounts"].as_array().into_iter().flatten() {
        if profile_ids
            .iter()
            .any(|p| account["profileId"] == p.as_str())
        {
            if let Some(id) = account["id"]
                .as_str()
                .filter(|id| !accounts.contains_key(*id))
            {
                result.not_running.push(id.into());
            }
        }
    }
    for (id, old) in accounts
        .iter()
        .filter(|(_, account)| profile_ids.contains(&account.request.profile_id))
    {
        // Saved account state is authoritative; a stale runtime must never
        // restart an account disabled, deleted or rebound in another window.
        if !workspace["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|account| {
                account["id"] == id.as_str()
                    && account["enabled"] == true
                    && account["profileId"] == old.request.profile_id
            })
        {
            result.not_running.push(id.clone());
            continue;
        }
        let socket_state = old.bot.sock.status().await.0;
        let poll_alive = old.poll.lock().await.as_mut().is_some_and(|poll| {
            matches!(
                poll.done.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            )
        });
        if !capability_refresh_live(&old.request.channel, &socket_state, poll_alive) {
            result.not_running.push(id.clone());
            continue;
        }
        let applied = async {
            let mut request = old.request.clone();
            let mut config =
                crate::im_config::build_profile_request(app, &workspace, &request.profile_id)?;
            preserve_account_scope(&mut config, &request.config);
            config.codex_binding_revision = account_binding_revision(&workspace, id);
            config.paired_users = old.bot.orch.policy.lock().await.paired_users.clone();
            request.config = config;
            request.profile_revision = workspace["profiles"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|p| p["id"] == request.profile_id)
                .and_then(|p| p["revision"].as_u64())
                .ok_or("能力方案不存在")?;
            validate_request(&request)?;
            if request.channel == "wecom" {
                let shared = app.state::<WecomState>();
                let config = if request.channel == "weixin" {
                    virtual_config(&request)
                } else {
                    request.config.clone()
                };
                let bot =
                    crate::wecom_channel::apply_bot_runtime(app, &shared, config, None).await?;
                request.config.paired_users = bot.orch.policy.lock().await.paired_users.clone();
                let poll = old.poll.lock().await.take();
                state.accounts.lock().await.insert(
                    id.clone(),
                    Arc::new(Account {
                        request,
                        runtime_id: old.runtime_id.clone(),
                        bot,
                        poll: Mutex::new(poll),
                        error: Arc::clone(&old.error),
                        started: old.started,
                    }),
                );
            } else {
                // Keep a failed restart represented by the existing stopped
                // account; never leave an untracked live transport behind.
                stop_account(app, old).await;
                let next = match start_account(app, request).await {
                    Ok(next) => next,
                    Err(message) => {
                        // apply_bot_runtime can allocate its scoped channel
                        // before a later start step fails. Retire that channel
                        // while retaining the stopped Account for diagnostics.
                        let shared = app.state::<WecomState>();
                        let orphan = shared.bots.lock().await.get(&old.runtime_id).cloned();
                        if let Some(bot) = orphan {
                            crate::wecom_channel::retire_channel(
                                &shared,
                                &bot,
                                "capability_refresh",
                                "restart_failed",
                                &[],
                            )
                            .await;
                            bot.dsh.stop().await;
                            bot.docgen_dsh.stop().await;
                            *bot.applied.lock().await = None;
                            shared.bots.lock().await.remove(&old.runtime_id);
                        }
                        return Err(message);
                    }
                };
                state.accounts.lock().await.insert(id.clone(), next);
            }
            Ok::<(), String>(())
        }
        .await;
        match applied {
            Ok(()) => result.applied.push(id.clone()),
            Err(_) => {
                let message =
                    "能力已保存，运行配置更新失败，请到 BOT 运行记录检查后重试".to_string();
                *old.error.lock().await = message.clone();
                result.failed.push(ProfileRefreshFailure {
                    id: id.clone(),
                    message,
                });
            }
        }
    }
    result.applied.sort();
    result.not_running.sort();
    result.failed.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(result)
}

fn account_binding_revision(workspace: &serde_json::Value, account_id: &str) -> u64 {
    workspace["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|account| account["id"] == account_id)
        .and_then(|account| account["bindingRevision"].as_u64())
        .unwrap_or(0)
}

#[tauri::command]
pub async fn im_runtime_apply(
    app: AppHandle,
    mut req: ApplyRequest,
) -> Result<RuntimeStatus, String> {
    let state = app.state::<ImRuntimeState>();
    let _lock = state.apply_lock.lock().await;
    let workspace = {
        let db = app.state::<crate::DbState>();
        let conn = db
            .conn
            .lock()
            .map_err(|_| "IM 数据库锁不可用".to_string())?;
        crate::im_workspace::load(&conn)?
    };
    validate_workspace_revision(workspace.as_ref(), req.workspace_revision)?;
    if let Some(workspace) = workspace {
        for request in &mut req.bots {
            if !request.config.enabled {
                continue;
            }
            let incoming = &request.config;
            let mut resolved =
                crate::im_config::build_profile_request(&app, &workspace, &request.profile_id)?;
            resolved.codex_binding_revision =
                account_binding_revision(&workspace, &request.account_id);
            resolved.enabled = incoming.enabled;
            resolved.bot_id = incoming.bot_id.clone();
            resolved.bot_secret = incoming.bot_secret.clone();
            resolved.bot_display_name = incoming.bot_display_name.clone();
            resolved.dm_policy = incoming.dm_policy.clone();
            resolved.group_policy = incoming.group_policy.clone();
            resolved.require_mention = incoming.require_mention;
            resolved.allow_users = incoming.allow_users.clone();
            resolved.allow_groups = incoming.allow_groups.clone();
            resolved.paired_users = incoming.paired_users.clone();
            request.config = resolved;
        }
    }
    let mut ids = HashSet::new();
    let mut wecom_ids = HashSet::new();
    for request in &req.bots {
        if request.account_id.trim().is_empty() || !ids.insert(request.account_id.clone()) {
            return Err("BOT 账号 ID 为空或重复".into());
        }
        if !matches!(request.channel.as_str(), "wecom" | "weixin") {
            return Err("当前仅支持企业微信与微信私聊通道".into());
        }
        if request.channel == "wecom"
            && request.config.enabled
            && !wecom_ids.insert(request.config.bot_id.clone())
        {
            return Err("同一企业微信 BOT 不能重复绑定到多个账号".into());
        }
        validate_request(request)?;
    }
    let previous = state.accounts.lock().await.clone();
    let wanted: HashMap<_, _> = req
        .bots
        .iter()
        .filter(|r| r.config.enabled)
        .map(|r| (r.account_id.as_str(), r))
        .collect();
    for (id, account) in &previous {
        if account.request.channel == "wecom"
            && wanted.get(id.as_str()).is_some_and(|next| {
                next.channel == "wecom" && next.config.bot_id == account.runtime_id
            })
        {
            continue;
        }
        if wanted
            .get(id.as_str())
            .is_some_and(|next| keeps_polling(&account.request, next))
        {
            continue;
        }
        let unchanged = wanted.get(id.as_str()).is_some_and(|next| {
            serde_json::to_value(*next).ok() == serde_json::to_value(&account.request).ok()
        });
        if !unchanged {
            stop_account(&app, account).await;
            state.accounts.lock().await.remove(id);
        }
    }
    for request in req.bots {
        if !request.config.enabled {
            continue;
        }
        let id = request.account_id.clone();
        let existing = state.accounts.lock().await.get(&id).cloned();
        if let Some(old) = existing {
            if request.channel == "wecom" {
                let shared = app.state::<WecomState>();
                let bot = crate::wecom_channel::apply_bot_runtime(
                    &app,
                    &shared,
                    request.config.clone(),
                    None,
                )
                .await?;
                // Live pairing may be newer than a persisted frontend snapshot;
                // carry it across later cold lifecycle changes as well.
                let mut request = request;
                request.config.paired_users = bot.orch.policy.lock().await.paired_users.clone();
                let next = Arc::new(Account {
                    runtime_id: old.runtime_id.clone(),
                    request,
                    bot,
                    poll: Mutex::new(None),
                    error: Arc::clone(&old.error),
                    started: old.started,
                });
                state.accounts.lock().await.insert(id, next);
            } else if keeps_polling(&old.request, &request) {
                let shared = app.state::<WecomState>();
                let bot = crate::wecom_channel::apply_bot_runtime(
                    &app,
                    &shared,
                    virtual_config(&request),
                    None,
                )
                .await?;
                let mut request = request;
                request.config.paired_users = bot.orch.policy.lock().await.paired_users.clone();
                let poll = old.poll.lock().await.take();
                let next = Arc::new(Account {
                    runtime_id: old.runtime_id.clone(),
                    request,
                    bot,
                    poll: Mutex::new(poll),
                    error: Arc::clone(&old.error),
                    started: old.started,
                });
                state.accounts.lock().await.insert(id, next);
            }
            continue;
        }
        let account = start_account(&app, request).await?;
        state.accounts.lock().await.insert(id, account);
    }
    im_runtime_status(app.clone()).await
}

#[tauri::command]
pub async fn im_runtime_status(app: AppHandle) -> Result<RuntimeStatus, String> {
    let accounts = app.state::<ImRuntimeState>().accounts.lock().await.clone();
    let mut bots = Vec::new();
    for account in accounts.values() {
        let (mut state, mut detail) = account.bot.sock.status().await;
        let (mut last_error, mut connected_ms) = account.bot.sock.detail().await;
        if account.request.channel == "weixin" {
            let poll_error = account.error.lock().await.clone();
            if !poll_error.is_empty() {
                last_error = poll_error;
            }
            let stopped = account.poll.lock().await.as_mut().is_none_or(|p| {
                !matches!(p.done.try_recv(), Err(oneshot::error::TryRecvError::Empty))
            });
            state = if stopped {
                "stopped"
            } else if last_error.is_empty() {
                "connected"
            } else {
                "degraded"
            }
            .into();
            detail = if last_error.is_empty() {
                "微信私聊长轮询".into()
            } else {
                last_error.clone()
            };
            connected_ms = (!stopped).then(|| account.started.elapsed().as_millis() as u64);
        }
        let db = app.state::<crate::DbState>().conn.clone();
        let runtime_id = account.runtime_id.clone();
        let shared_tasks = tokio::task::spawn_blocking(move || {
            let conn = db.lock().map_err(|_| "任务数据库锁不可用".to_string())?;
            crate::wecom_tasks::active_count(
                &conn,
                &runtime_id,
                chrono::Utc::now().timestamp_millis(),
            )
        })
        .await
        .map_err(|e| e.to_string())??;
        bots.push(BotStatus {
            account_id: account.request.account_id.clone(),
            channel: account.request.channel.clone(),
            profile_id: account.request.profile_id.clone(),
            state,
            detail,
            last_error,
            active_jobs: account.bot.orch.admission.active(),
            waiting_jobs: account.bot.orch.admission.waiting(),
            max_jobs: account.bot.orch.admission.limit(),
            shared_tasks,
            connected_ms,
            engine: account.bot.orch.engine.lock().await.clone(),
        });
    }
    bots.sort_by(|a, b| a.account_id.cmp(&b.account_id));
    Ok(RuntimeStatus { bots })
}

#[tauri::command]
pub async fn im_runtime_restart(
    app: AppHandle,
    account_id: String,
) -> Result<RuntimeStatus, String> {
    let state = app.state::<ImRuntimeState>();
    let _lock = state.apply_lock.lock().await;
    let old = state
        .accounts
        .lock()
        .await
        .get(&account_id)
        .cloned()
        .ok_or("BOT 未启用")?;
    stop_account(&app, &old).await;
    let next = start_account(&app, old.request.clone()).await?;
    state.accounts.lock().await.insert(account_id, next);
    im_runtime_status(app.clone()).await
}

fn catalog_workspace(
    workspace: &Value,
    profile_id: &str,
    override_path: Option<&str>,
) -> Result<String, String> {
    let saved = workspace["profiles"]
        .as_array()
        .and_then(|profiles| profiles.iter().find(|p| p["id"] == profile_id))
        .and_then(|profile| profile["config"]["repoPath"].as_str())
        .unwrap_or("");
    let root = override_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(saved.trim());
    if root.is_empty()
        || !std::path::Path::new(root).is_absolute()
        || !std::path::Path::new(root).is_dir()
    {
        return Err("请先为能力方案选择已存在的绝对工作区目录，再读取 DSH 模型目录。".into());
    }
    Ok(root.into())
}

#[tauri::command]
pub async fn im_dsh_models(
    app: AppHandle,
    profile_id: String,
    refresh: Option<bool>,
    workspace_path: Option<String>,
) -> Result<crate::wecom_dsh::DshModelCatalog, String> {
    static CATALOG_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let workspace = {
        let state = app.state::<crate::DbState>();
        let conn = state
            .conn
            .lock()
            .map_err(|_| "IM 数据库锁不可用".to_string())?;
        crate::im_workspace::load(&conn)?.unwrap_or(json!({"profiles":[]}))
    };
    let root = catalog_workspace(&workspace, &profile_id, workspace_path.as_deref())?;
    let _lock = CATALOG_LOCK.lock().await;
    let engine = crate::wecom_dsh::DshEngine::with_tag(scoped_identity("catalog", &profile_id));
    engine
        .configure(
            crate::wecom_dsh::Tier::Read,
            root,
            String::new(),
            String::new(),
        )
        .await;
    if !refresh.unwrap_or(false) {
        if let Some(catalog) = engine.cached_models().await {
            return Ok(catalog);
        }
    }
    let result = match engine.ensure_ready().await {
        // Exact-workspace disk cache was handled above. On a cache miss never
        // let models(false) hydrate a probe belonging to an older workspace.
        Ok(()) => engine.models(true).await,
        Err(error) => Err(error),
    };
    engine.stop().await;
    result
}

#[tauri::command]
pub async fn im_dsh_model_capabilities(
    app: AppHandle,
    profile_id: String,
    model: String,
    workspace_path: Option<String>,
) -> Result<crate::wecom_dsh::DshModelCapabilities, String> {
    static PROBE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    if model.trim().is_empty() || model.len() > 4096 {
        return Err("需要明确的 DSH 模型，且标识不得超过4096字节".into());
    }
    let workspace = {
        let state = app.state::<crate::DbState>();
        let conn = state.conn.lock().map_err(|_| "IM 数据库锁不可用")?;
        crate::im_workspace::load(&conn)?.unwrap_or(json!({"profiles":[]}))
    };
    let root = catalog_workspace(&workspace, &profile_id, workspace_path.as_deref())?;
    let _lock = PROBE_LOCK.lock().await;
    let engine =
        crate::wecom_dsh::DshEngine::with_tag(scoped_identity("model-capability", &profile_id));
    engine
        .configure(
            crate::wecom_dsh::Tier::Read,
            root,
            String::new(),
            String::new(),
        )
        .await;
    let result = match engine.ensure_ready().await {
        Ok(()) => engine.model_capabilities(&model).await,
        Err(error) => Err(error),
    };
    engine.stop().await;
    result
}

/// The ACP profile is global to the local DSH installation. Synchronization is
/// explicit and independent from bot transport lifecycle; running turns retain
/// their process and adopt the mirror on their next normal engine startup.
#[tauri::command]
pub async fn im_dsh_sync() -> Result<crate::wecom_dsh_profile::MirrorReport, String> {
    static SYNC_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _lock = SYNC_LOCK.lock().await;
    let root =
        crate::wecom_dsh_profile::dsh_profiles_root().ok_or("找不到用户目录（USERPROFILE）")?;
    tokio::task::spawn_blocking(move || crate::wecom_dsh_profile::mirror_profiles(&root))
        .await
        .map_err(|e| format!("同步任务失败：{e}"))?
}

/// Compatibility commands address only their legacy account and cannot replace
/// the new platform's other accounts.
pub(crate) async fn legacy_weixin_apply(app: AppHandle, request: BotRequest) -> Result<(), String> {
    reject_migrated_legacy_apply(&app)?;
    validate_request(&request)?;
    let state = app.state::<ImRuntimeState>();
    let _lock = state.apply_lock.lock().await;
    let id = request.account_id.clone();
    let old = state.accounts.lock().await.remove(&id);
    if let Some(old) = old {
        stop_account(&app, &old).await;
    }
    if request.config.enabled {
        let account = start_account(&app, request).await?;
        state.accounts.lock().await.insert(id, account);
    }
    Ok(())
}

pub(crate) async fn legacy_weixin_status(app: &AppHandle) -> Result<Value, String> {
    let account = app
        .state::<ImRuntimeState>()
        .accounts
        .lock()
        .await
        .get("legacy-weixin")
        .cloned();
    if let Some(account) = account {
        let creds = account.request.weixin.as_ref().ok_or("微信账号凭据缺失")?;
        let running =
            account.poll.lock().await.as_mut().is_some_and(|p| {
                matches!(p.done.try_recv(), Err(oneshot::error::TryRecvError::Empty))
            });
        let last_error = account.error.lock().await.clone();
        Ok(
                json!({"state":if running {if last_error.is_empty(){"connected"}else{"degraded"}}else{"stopped"},"detail":if last_error.is_empty(){"微信私聊长轮询"}else{&last_error},"enabled":true,"botId":creds.bot_id,"userId":creds.user_id,"baseUrl":creds.base_url,"lastError":last_error,"running":running}),
        )
    } else {
        Ok(
            json!({"state":"off","detail":"未启用","enabled":false,"botId":"","userId":"","baseUrl":"","lastError":"","running":false}),
        )
    }
}

#[tauri::command]
pub async fn im_pairings(
    state: State<'_, ImRuntimeState>,
    account_id: String,
) -> Result<Value, String> {
    let account = state
        .accounts
        .lock()
        .await
        .get(&account_id)
        .cloned()
        .ok_or("BOT 未启用")?;
    let mut policy = account.bot.orch.policy.lock().await;
    policy.prune_pending();
    Ok(json!(policy.pending))
}
#[tauri::command]
pub async fn im_pairing_approve(
    state: State<'_, ImRuntimeState>,
    account_id: String,
    code: String,
) -> Result<String, String> {
    let _lifecycle = state.apply_lock.lock().await;
    let mut accounts = state.accounts.lock().await;
    let account = accounts.get(&account_id).cloned().ok_or("BOT 未启用")?;
    let result = account.bot.orch.policy.lock().await.approve_pair(&code);
    if result.is_ok() {
        let paired = account.bot.orch.policy.lock().await.paired_users.clone();
        let next = Arc::new(Account {
            request: {
                let mut request = account.request.clone();
                request.config.paired_users = paired;
                request
            },
            runtime_id: account.runtime_id.clone(),
            bot: Arc::clone(&account.bot),
            poll: Mutex::new(account.poll.lock().await.take()),
            error: Arc::clone(&account.error),
            started: account.started,
        });
        accounts.insert(account_id, next);
    }
    result
}
#[tauri::command]
pub async fn im_pairing_revoke(
    state: State<'_, ImRuntimeState>,
    account_id: String,
    userid: String,
) -> Result<(), String> {
    let _lifecycle = state.apply_lock.lock().await;
    let mut accounts = state.accounts.lock().await;
    let account = accounts.get(&account_id).cloned().ok_or("BOT 未启用")?;
    account
        .bot
        .orch
        .policy
        .lock()
        .await
        .revoke_user(userid.trim());
    let paired = account.bot.orch.policy.lock().await.paired_users.clone();
    let next = Arc::new(Account {
        request: {
            let mut request = account.request.clone();
            request.config.paired_users = paired;
            request
        },
        runtime_id: account.runtime_id.clone(),
        bot: Arc::clone(&account.bot),
        poll: Mutex::new(account.poll.lock().await.take()),
        error: Arc::clone(&account.error),
        started: account.started,
    });
    accounts.insert(account_id, next);
    Ok(())
}

struct TaskRun {
    bot: Arc<BotRuntime>,
    output: Arc<Mutex<Value>>,
    started: Instant,
    origin_id: String,
}

struct TaskSession {
    bot: Arc<BotRuntime>,
    outputs: Arc<Mutex<HashMap<String, Arc<Mutex<Value>>>>>,
    sender: VirtualSender,
    active: AtomicUsize,
    touched: Mutex<Instant>,
}

fn update_task_output(value: &mut Value, raw: &str, run_id: &str) -> Result<(), String> {
    if matches!(
        value["state"].as_str(),
        Some("completed" | "failed" | "cancelled")
    ) {
        return Ok(());
    }
    let Some(reply) = text_reply(raw)? else {
        return Ok(());
    };
    if reply.text.trim_start().starts_with('🔐') {
        value["state"] = json!("waiting_approval");
        value["approval"] = json!(reply.text);
    } else if reply.markdown {
        value["text"] = json!(reply.text);
    } else if reply.final_reply
        && serde_json::from_str::<Value>(raw)
            .ok()
            .and_then(|v| {
                v.pointer("/body/stream/id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .as_deref()
            == Some(format!("stream-{run_id}").as_str())
    {
        if value["text"].as_str().unwrap_or("").is_empty() {
            value["text"] = json!(reply.text);
        }
        let text = value["text"].as_str().unwrap_or("").to_string();
        let failed = text.starts_with("出错了：")
            || text.starts_with("**本轮中断**")
            || text.starts_with("**响应意外结束**")
            || text.starts_with("**本轮已超时**");
        value["state"] = json!(if failed { "failed" } else { "finalizing" });
        if failed {
            value["error"] = json!(text);
        }
        value.as_object_mut().map(|m| m.remove("approval"));
    }
    Ok(())
}

fn finalize_task_output(status: &mut Value, terminal: Option<&str>) {
    if status["state"] == "cancelled" {
        return;
    }
    match terminal {
        Some("completed") => status["state"] = json!("completed"),
        Some("cancelled") => status["state"] = json!("cancelled"),
        Some(code) => {
            status["state"] = json!("failed");
            status["error"] = json!(code);
        }
        None if status["state"] == "finalizing" => status["state"] = json!("completed"),
        _ => {}
    }
    if matches!(
        status["state"].as_str(),
        Some("running" | "waiting_approval" | "finalizing")
    ) {
        status["state"] = json!("failed");
        status["error"] = json!("任务结束但没有完整终稿");
    }
}

pub async fn start_task(
    app: AppHandle,
    mut config: WecomApplyRequest,
    prompt: String,
    origin_id: String,
) -> Result<String, String> {
    if prompt.trim().is_empty() {
        return Err("任务内容不能为空".into());
    }
    let state = app.state::<ImRuntimeState>();
    let _start = state.task_start_lock.lock().await;
    {
        let mut tasks = state.tasks.lock().await;
        let mut ended = Vec::new();
        for (id, task) in tasks.iter() {
            let output = task.output.lock().await;
            if matches!(
                output["state"].as_str(),
                Some("completed" | "failed" | "cancelled")
            ) {
                ended.push((id.clone(), task.started));
            }
        }
        ended.sort_by_key(|(_, started)| *started);
        while tasks.len() >= 200 {
            let Some((id, _)) = ended.first().cloned() else {
                return Err("委托任务已达并发上限".into());
            };
            ended.remove(0);
            tasks.remove(&id);
        }
    }
    let run_id = format!("im-task-{:x}", rand::random::<u128>());
    let output = Arc::new(Mutex::new(
        json!({"runId":run_id,"state":"running","text":""}),
    ));
    let runtime_id = scoped_identity("task", &origin_id);
    let mut session = state.task_sessions.lock().await.get(&runtime_id).cloned();
    if session.is_none() {
        let mut pool = state.task_sessions.lock().await;
        if pool.len() >= 200 {
            let mut idle = Vec::new();
            for (id, s) in pool.iter() {
                if s.active.load(Ordering::SeqCst) == 0 {
                    idle.push((id.clone(), *s.touched.lock().await));
                }
            }
            idle.sort_by_key(|(_, t)| *t);
            let Some((oldest, _)) = idle.first() else {
                return Err("委托任务会话已达上限".into());
            };
            if let Some(old) = pool.remove(oldest) {
                old.bot.dsh.stop().await;
                old.bot.sock.stop().await;
                app.state::<WecomState>().bots.lock().await.remove(oldest);
            }
        }
    }
    let outputs = session
        .as_ref()
        .map(|s| Arc::clone(&s.outputs))
        .unwrap_or_else(|| Arc::new(Mutex::new(HashMap::<String, Arc<Mutex<Value>>>::new())));
    let sender: VirtualSender = session
        .as_ref()
        .map(|s| Arc::clone(&s.sender))
        .unwrap_or_else(|| {
            let outputs = Arc::clone(&outputs);
            Arc::new(move |raw: String| {
                let outputs = Arc::clone(&outputs);
                Box::pin(async move {
                    let parsed: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
                    let request = parsed
                        .pointer("/headers/req_id")
                        .and_then(Value::as_str)
                        .ok_or("任务回复缺少请求 ID")?;
                    let sink = outputs.lock().await.get(request).cloned();
                    if let Some(sink) = sink {
                        update_task_output(&mut *sink.lock().await, &raw, request)?;
                    }
                    Ok(())
                })
                    as std::pin::Pin<
                        Box<dyn std::future::Future<Output = Result<(), String>> + Send>,
                    >
            }) as VirtualSender
        });
    config.enabled = true;
    config.bot_id = runtime_id.clone();
    config.bot_secret = "virtual-local-task".into();
    config.dm_policy = "allowlist".into();
    config.allow_users = vec![origin_id.clone()];
    config.group_policy = "disabled".into();
    let shared = app.state::<WecomState>();
    let bot =
        crate::wecom_channel::apply_bot_runtime(&app, &shared, config, Some(Arc::clone(&sender)))
            .await?;
    if session.is_none() {
        let new = Arc::new(TaskSession {
            bot: Arc::clone(&bot),
            outputs: Arc::clone(&outputs),
            sender,
            active: AtomicUsize::new(0),
            touched: Mutex::new(Instant::now()),
        });
        state
            .task_sessions
            .lock()
            .await
            .insert(runtime_id, new.clone());
        session = Some(new);
    }
    let session = session.expect("task session initialized");
    session.active.fetch_add(1, Ordering::SeqCst);
    outputs
        .lock()
        .await
        .insert(run_id.clone(), Arc::clone(&output));
    let msg = MsgCallback {
        req_id: run_id.clone(),
        msgid: run_id.clone(),
        chattype: "single".into(),
        chatid: None,
        userid: origin_id.clone(),
        msgtype: "text".into(),
        text: prompt,
        quote_text: None,
        media: vec![],
        voice_empty: false,
        media_error: None,
        body_mentioned: None,
    };
    state.tasks.lock().await.insert(
        run_id.clone(),
        TaskRun {
            bot: Arc::clone(&bot),
            output: Arc::clone(&output),
            started: Instant::now(),
            origin_id,
        },
    );
    let app_run = app.clone();
    let run_cleanup = run_id.clone();
    tauri::async_runtime::spawn(async move {
        bot.orch.handle_msg_wait(app_run.clone(), msg).await;
        let _ = bot.sock.flush().await;
        session.outputs.lock().await.remove(&run_cleanup);
        session.active.fetch_sub(1, Ordering::SeqCst);
        *session.touched.lock().await = Instant::now();
        let mut status = output.lock().await;
        finalize_task_output(
            &mut status,
            crate::wecom_progress::terminal_status(&format!("wecom-{run_cleanup}")),
        );
    });
    Ok(run_id)
}
pub async fn task_status(app: AppHandle, run_id: String) -> Result<Value, String> {
    let output = app
        .state::<ImRuntimeState>()
        .tasks
        .lock()
        .await
        .get(&run_id)
        .map(|t| Arc::clone(&t.output))
        .ok_or("任务不存在或已过期")?;
    let mut result = output.lock().await.clone();
    if let Some(state) = app.try_state::<WecomState>() {
        let owner = state
            .approval_owners
            .lock()
            .await
            .get(&format!("wecom-{run_id}"))
            .cloned();
        if let Some(owner) = owner {
            let waiting = state
                .pending_approvals
                .lock()
                .await
                .values()
                .any(|p| p.owner == owner);
            if result["state"] == "waiting_approval" && !waiting {
                result["state"] = json!("running");
                result.as_object_mut().map(|m| m.remove("approval"));
            }
        }
    }
    Ok(result)
}
pub async fn cancel_task(app: AppHandle, run_id: String) -> Result<(), String> {
    let (bot, output) = app
        .state::<ImRuntimeState>()
        .tasks
        .lock()
        .await
        .get(&run_id)
        .map(|t| (Arc::clone(&t.bot), Arc::clone(&t.output)))
        .ok_or("任务不存在或已过期")?;
    {
        let mut status = output.lock().await;
        if matches!(
            status["state"].as_str(),
            Some("completed" | "failed" | "cancelled")
        ) {
            return Ok(());
        }
        status["state"] = json!("cancelled");
    }
    bot.orch.cancel_turn(&run_id).await;
    Ok(())
}

pub async fn task_respond(app: AppHandle, run_id: String, text: String) -> Result<(), String> {
    let (bot, origin_id, output) = app
        .state::<ImRuntimeState>()
        .tasks
        .lock()
        .await
        .get(&run_id)
        .map(|t| {
            (
                Arc::clone(&t.bot),
                t.origin_id.clone(),
                Arc::clone(&t.output),
            )
        })
        .ok_or("任务不存在或已过期")?;
    if matches!(
        output.lock().await["state"].as_str(),
        Some("completed" | "failed" | "cancelled")
    ) {
        return Err("该任务已经结束".into());
    }
    // Restrict this API to control/approval responses; never create arbitrary
    // work under the original task's authorization through a status endpoint.
    let parts: Vec<_> = text.split_whitespace().collect();
    let approval = parts.len() == 2 && parts[0].len() == 4 && matches!(parts[1], "1" | "2" | "3");
    if !approval {
        return Err("请使用原任务给出的审批码和选择".into());
    }
    let shared = app.state::<WecomState>();
    let bot_id = bot.orch.bot_id.lock().await.clone();
    if !shared
        .pending_approvals
        .lock()
        .await
        .get(&parts[0].to_uppercase())
        .is_some_and(|p| {
            (p.request_id == format!("wecom-{run_id}")
                || p.request_id == format!("wecom-preflight-{run_id}"))
                && p.owner.bot == bot_id
                && p.owner.user == origin_id
                && p.created.elapsed() < crate::wecom_channel::APPROVAL_TTL
        })
    {
        return Err("审批码不属于此任务或已过期".into());
    }
    let msgid = format!("im-task-control-{:x}", rand::random::<u128>());
    bot.orch.handle_msg(
        app.clone(),
        MsgCallback {
            req_id: run_id,
            msgid,
            chattype: "single".into(),
            chatid: None,
            userid: origin_id,
            msgtype: "text".into(),
            text,
            quote_text: None,
            media: vec![],
            voice_empty: false,
            media_error: None,
            body_mentioned: None,
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capability_refresh_skips_stopped_poll_and_never_changes_account_authority() {
        assert!(!capability_refresh_live("weixin", "connected", false));
        assert!(capability_refresh_live("weixin", "stopped", true));
        assert!(!capability_refresh_live("wecom", "stopped", false));
        assert!(capability_refresh_live("wecom", "reconnecting", false));
        let current:WecomApplyRequest=serde_json::from_value(json!({"enabled":true,"botId":"live-id","botSecret":"live-secret","botDisplayName":"Live","dmPolicy":"allowlist","groupPolicy":"disabled","requireMention":true,"allowUsers":["u"],"allowGroups":["g"],"pairedUsers":["paired"]})).unwrap();
        let mut next = current.clone();
        next.bot_secret = "stale".into();
        next.dm_policy = "open".into();
        next.allow_users.clear();
        next.self_intro = "fresh resource behavior".into();
        preserve_account_scope(&mut next, &current);
        assert_eq!(next.bot_secret, "live-secret");
        assert_eq!(next.dm_policy, "allowlist");
        assert_eq!(next.allow_users, ["u"]);
        assert_eq!(next.paired_users, ["paired"]);
        assert_eq!(next.self_intro, "fresh resource behavior");
    }
    #[test]
    fn stale_or_unversioned_apply_is_rejected_before_lifecycle_mutation() {
        let workspace = json!({"revision":5});
        assert!(validate_workspace_revision(Some(&workspace), Some(5)).is_ok());
        for expected in [None, Some(4), Some(6)] {
            assert!(validate_workspace_revision(Some(&workspace), expected)
                .unwrap_err()
                .starts_with("IM_WORKSPACE_CONFLICT"));
        }
        assert!(validate_workspace_revision(None, None).is_ok());
    }
    #[test]
    fn catalog_root_uses_saved_profile_or_explicit_draft_without_bot_fallback() {
        let root = std::env::temp_dir().to_string_lossy().to_string();
        let workspace = json!({"profiles":[{"id":"weixin-only","config":{"repoPath":root}}]});
        assert_eq!(
            catalog_workspace(&workspace, "weixin-only", None).unwrap(),
            root
        );
        assert!(catalog_workspace(&workspace, "missing", None).is_err());
        assert_eq!(
            catalog_workspace(&workspace, "new-draft", Some(&root)).unwrap(),
            root
        );
        assert!(catalog_workspace(&workspace, "weixin-only", Some("relative")).is_err());
    }
    #[test]
    fn identities_are_channel_and_account_scoped() {
        assert_ne!(
            scoped_identity("wecom", "same"),
            scoped_identity("weixin", "same")
        );
        assert_ne!(
            scoped_identity("weixin", "a/b"),
            scoped_identity("weixin", "a_b")
        );
    }
    #[test]
    fn local_task_scope_preserves_profile_ids_with_colons() {
        let origin = serde_json::to_string(&("legacy:bot:profile", "session:a:b")).unwrap();
        assert_eq!(task_profile_id(&origin), "legacy:bot:profile");
        assert!(task_profile_id("unscoped-old-origin").is_empty());
    }
    #[test]
    fn task_session_identity_stays_stable_while_output_routes_are_independent() {
        assert_eq!(
            scoped_identity("task", "profile:p:session:s"),
            scoped_identity("task", "profile:p:session:s")
        );
        assert_ne!(
            scoped_identity("task", "profile:p:session:s"),
            scoped_identity("task", "profile:q:session:s")
        );
        let mut status = json!({"state":"running","text":""});
        update_task_output(
            &mut status,
            &crate::wecom_proto::respond_stream("run", "appr-run", "🔐 确认", true),
            "run",
        )
        .unwrap();
        assert_eq!(status["state"], "waiting_approval");
        update_task_output(
            &mut status,
            &crate::wecom_proto::respond_stream("run", "stream-control", "已同意", true),
            "run",
        )
        .unwrap();
        assert_eq!(status["state"], "waiting_approval");
        update_task_output(
            &mut status,
            &crate::wecom_proto::respond_stream("run", "stream-run", "完成", true),
            "run",
        )
        .unwrap();
        assert_eq!(status["state"], "finalizing");
        assert_eq!(status["text"], "完成");
        let mut cancelled = json!({"state":"cancelled","text":""});
        update_task_output(
            &mut cancelled,
            &crate::wecom_proto::respond_markdown("run", "late content"),
            "run",
        )
        .unwrap();
        update_task_output(
            &mut cancelled,
            &crate::wecom_proto::respond_stream("run", "stream-run", "已停止，本轮已取消", true),
            "run",
        )
        .unwrap();
        assert_eq!(cancelled["state"], "cancelled");
        assert_eq!(cancelled["text"], "");
    }
    #[test]
    fn task_completion_uses_structured_timeout_and_admission_outcome() {
        for terminal in ["timeout", "busy", "failed", "ended"] {
            let mut output = json!({"state":"finalizing","text":"本轮达到期限，已停止"});
            finalize_task_output(&mut output, Some(terminal));
            assert_eq!(output["state"], "failed");
            assert_eq!(output["error"], terminal);
        }
        let mut completed = json!({"state":"finalizing","text":"done"});
        finalize_task_output(&mut completed, Some("completed"));
        assert_eq!(completed["state"], "completed");
    }
    #[test]
    fn unchanged_and_hot_config_keep_poll_while_cold_or_credential_changes_retire() {
        let mut a:BotRequest=serde_json::from_value(json!({"accountId":"a","channel":"weixin","profileId":"p","config":{"enabled":true,"botId":"ignored","botSecret":"","engine":"dsh","workspace":"D:/fixture"},"weixin":{"botToken":"fixture","userId":"u"}})).unwrap();
        let mut b = a.clone();
        assert!(keeps_polling(&a, &b));
        b.config.self_intro = "new intro".into();
        b.profile_revision = 2;
        assert!(keeps_polling(&a, &b));
        b.config.permission = "full".into();
        assert!(!keeps_polling(&a, &b));
        b = a.clone();
        b.weixin.as_mut().unwrap().bot_token = "changed".into();
        assert!(!keeps_polling(&a, &b));
        a.channel = "wecom".into();
        assert!(!keeps_polling(&a, &b));
    }
    #[test]
    fn only_finished_text_and_approval_prompts_are_delivered() {
        use crate::wecom_proto::respond_stream;
        assert!(text_reply(&respond_stream("r", "s", "正在思考", false))
            .unwrap()
            .is_none());
        let approval = text_reply(&respond_stream("r", "s", "🔐 需要确认", false))
            .unwrap()
            .unwrap();
        assert!(!approval.final_reply);
        let final_reply = text_reply(&respond_stream("r", "s", "完成", true))
            .unwrap()
            .unwrap();
        assert!(final_reply.final_reply);
        let dsh_approval = text_reply(&respond_stream("r", "appr-msg", "🔐 同意？", true))
            .unwrap()
            .unwrap();
        assert!(!dsh_approval.final_reply);
    }
    #[test]
    fn weixin_adapter_accepts_explicit_receipt_and_progress_but_not_answer_fragments() {
        for (kind, text) in [
            ("received", crate::wecom_progress::ACK_PLACEHOLDER),
            ("queued", "上一条还在处理，本条已排队"),
            ("working", "正在思考 · 已用时 30秒…"),
            ("engine_start", "正在启动 AI 引擎…"),
        ] {
            let mut frame: Value = serde_json::from_str(&crate::wecom_proto::respond_stream(
                "feedback-request",
                "stream-feedback",
                text,
                false,
            ))
            .unwrap();
            frame["body"]["_imFeedback"] = json!(kind);
            let reply = text_reply(&frame.to_string()).unwrap();
            assert!(reply.is_some(), "微信必须显示宿主状态：{kind}");
            assert!(!reply.unwrap().final_reply);
        }
        assert!(text_reply(&crate::wecom_proto::respond_stream(
            "feedback-request",
            "stream-feedback",
            "模型尚未完成的正文片段",
            false
        ))
        .unwrap()
        .is_none());
    }
    #[tokio::test]
    async fn weixin_sender_delivers_receipt_before_result_and_drops_late_status() {
        let sent = Arc::new(Mutex::new(Vec::<String>::new()));
        let captured = Arc::clone(&sent);
        let send: WeixinTextSender = Arc::new(move |user, text, token| {
            let captured = Arc::clone(&captured);
            Box::pin(async move {
                assert_eq!(user, "bound-user");
                assert_eq!(token, "request-context");
                captured.lock().await.push(text);
                Ok(())
            })
        });
        let targets = Arc::new(Mutex::new(HashMap::from([(
            "wx-feedback-integration".into(),
            (
                "bound-user".into(),
                "request-context".into(),
                Instant::now(),
            ),
        )])));
        let sender = weixin_sender_with(send, targets, None);
        let status = |kind: &str, text: &str| {
            let mut frame: Value = serde_json::from_str(&crate::wecom_proto::respond_stream(
                "wx-feedback-integration",
                "stream-wx-feedback-integration",
                text,
                false,
            ))
            .unwrap();
            frame["body"]["_imFeedback"] = json!(kind);
            frame.to_string()
        };
        sender(status("received", "收到")).await.unwrap();
        sender(status("received", "收到")).await.unwrap();
        sender(status("working", "不应过早发送")).await.unwrap();
        assert_eq!(sent.lock().await.len(), 1);
        assert!(sent.lock().await[0].contains("已收到"));
        sender(status("queued", "排队")).await.unwrap();
        sender(status("queued", "排队")).await.unwrap();
        sender(crate::wecom_proto::respond_stream(
            "wx-feedback-integration",
            "appr-wx-feedback-integration",
            "🔐 回复「AB12 1」同意",
            true,
        ))
        .await
        .unwrap();
        sender(crate::wecom_proto::respond_markdown(
            "wx-feedback-integration",
            "## 最终结果\n已完成",
        ))
        .await
        .unwrap();
        sender(crate::wecom_proto::respond_stream(
            "wx-feedback-integration",
            "stream-wx-feedback-integration",
            "结果已发送",
            true,
        ))
        .await
        .unwrap();
        sender(status("engine_start", "不应在结果后出现"))
            .await
            .unwrap();
        let messages = sent.lock().await;
        assert_eq!(messages.len(), 4);
        assert!(messages[1].contains("排队"));
        assert!(messages[2].starts_with('🔐'));
        assert_eq!(messages[3], "## 最终结果\n已完成");
    }
    #[tokio::test]
    async fn weixin_feedback_delivery_error_never_prevents_final_result() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let first = Arc::new(AtomicBool::new(true));
        let captured = Arc::new(Mutex::new(vec![]));
        let first_send = Arc::clone(&first);
        let sent = Arc::clone(&captured);
        let send: WeixinTextSender = Arc::new(move |_, text, _| {
            let first = Arc::clone(&first_send);
            let sent = Arc::clone(&sent);
            Box::pin(async move {
                if first.swap(false, Ordering::SeqCst) {
                    return Err("fixture send failed".into());
                }
                sent.lock().await.push(text);
                Ok(())
            })
        });
        let targets = Arc::new(Mutex::new(HashMap::from([(
            "wx-feedback-failed".into(),
            ("u".into(), "ctx".into(), Instant::now()),
        )])));
        let sender = weixin_sender_with(send, targets, None);
        let mut frame: Value = serde_json::from_str(&crate::wecom_proto::respond_stream(
            "wx-feedback-failed",
            "stream-wx-feedback-failed",
            "收到",
            false,
        ))
        .unwrap();
        frame["body"]["_imFeedback"] = json!("received");
        sender(frame.to_string()).await.unwrap();
        sender(crate::wecom_proto::respond_stream(
            "wx-feedback-failed",
            "stream-wx-feedback-failed",
            "最终结果",
            true,
        ))
        .await
        .unwrap();
        assert_eq!(*captured.lock().await, vec!["最终结果"]);
    }
    #[test]
    fn message_conversion_scopes_ids_and_rejects_unsupported_ingress() {
        let msg: WeixinMessage = serde_json::from_value(json!({"message_id":"m1","from_user_id":"u","context_token":"c","message_type":1,"item_list":[{"type":1,"text_item":{"text":"hello"}}]})).unwrap();
        let a = normalize_message("a", &msg).unwrap();
        let b = normalize_message("b", &msg).unwrap();
        assert_ne!(a.msgid, b.msgid);
        assert_eq!(a.text, "hello");
        let mut echo = msg.clone();
        echo.message_type = Some(2);
        assert!(normalize_message("a", &echo).is_none());
        let mut group = msg;
        group.group_id = Some("group".into());
        assert!(normalize_message("a", &group).is_none());
    }
}
