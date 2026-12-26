//! Local MCP bridge. The GUI owns all configuration and task execution. A tiny
//! early executable mode only forwards JSON-RPC over a current-user-only pipe.
//! Per-client grants are checked on *every* request, including already open pipes.
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tauri::Manager;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};

const TOOL_NAMES: &[&str] = &[
    "profiles_list",
    "bots_status",
    "diagnostics_query",
    "skills_list",
    "doc_search",
    "code_search",
    "log_query",
    "wecom_business",
    "task_start",
    "task_status",
    "task_cancel",
    "task_respond",
    "reverse_doc_start",
    "reverse_doc_status",
    "reverse_doc_cancel",
];
const FRAME_CAP: usize = 1024 * 1024;
static RUNNING: AtomicBool = AtomicBool::new(false);
static CLIENTS: AtomicUsize = AtomicUsize::new(0);
static DETAIL: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
// A task can only be inspected/cancelled by the grant which started it.
static DOC_OWNERS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, (String, String)>>,
> = std::sync::LazyLock::new(Default::default);
static TASK_OWNERS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, String>>,
> = std::sync::LazyLock::new(Default::default);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImMcpGrant {
    pub id: String,
    pub name: String,
    pub profile_ids: Vec<String>,
    pub connector_ids: Vec<String>,
    pub tools: Vec<String>,
    pub allow_write: bool,
    pub created_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<i64>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateGrantRequest {
    pub name: String,
    #[serde(default)]
    pub profile_ids: Vec<String>,
    #[serde(default)]
    pub connector_ids: Vec<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub allow_write: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GrantFile {
    grant_id: String,
    secret: String,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn random_hex() -> String {
    use rand::RngCore;
    let mut buf = [0u8; 32];
    rand::rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}
fn digest(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}
fn error(code: i32, message: &str) -> Value {
    json!({"code":code,"message":message})
}
fn allowed(grant: &ImMcpGrant, name: &str) -> Result<(), Value> {
    if grant.revoked_at.is_some() || !grant.tools.iter().any(|s| s == name) {
        Err(error(-32003, "此客户端未获授权使用该能力"))
    } else {
        Ok(())
    }
}
fn profile_allowed(grant: &ImMcpGrant, id: &str) -> Result<(), String> {
    if !id.is_empty() && grant.profile_ids.iter().any(|s| s == id) {
        Ok(())
    } else {
        Err("必须显式选择已授权的能力方案".into())
    }
}
fn str_arg<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("缺少参数 {name}"))
}
fn read_workspace(app: &tauri::AppHandle) -> Result<Value, String> {
    let state = app.state::<crate::DbState>();
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    crate::im_workspace::load(&conn)?.ok_or_else(|| "请先初始化 IM 配置".into())
}

#[tauri::command]
pub fn im_mcp_grants(state: tauri::State<'_, crate::DbState>) -> Result<Vec<ImMcpGrant>, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT document FROM im_mcp_grants ORDER BY rowid DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.map(|r| serde_json::from_str(&r.map_err(|e| e.to_string())?).map_err(|e| e.to_string()))
        .collect()
}

#[tauri::command]
pub fn im_mcp_create_grant(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::DbState>,
    req: CreateGrantRequest,
) -> Result<Value, String> {
    if req.name.trim().is_empty() || req.name.len() > 160 {
        return Err("请输入 160 字符内的客户端名称".into());
    }
    let workspace = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        crate::im_workspace::load(&conn)?.ok_or("请先初始化 IM 配置")?
    };
    for (ids, field) in [
        (&req.profile_ids, "profiles"),
        (&req.connector_ids, "connectors"),
    ] {
        let resources = workspace[field].as_array().ok_or("IM 配置损坏")?;
        if ids
            .iter()
            .any(|id| !resources.iter().any(|v| v["id"].as_str() == Some(id)))
        {
            return Err("授权资源不存在，请刷新配置".into());
        }
    }
    if req
        .tools
        .iter()
        .any(|name| !TOOL_NAMES.contains(&name.as_str()))
    {
        return Err("包含未知的 MCP 能力".into());
    }
    if req.profile_ids.is_empty()
        && req.tools.iter().any(|s| {
            matches!(
                s.as_str(),
                "doc_search"
                    | "code_search"
                    | "task_start"
                    | "reverse_doc_start"
                    | "bots_status"
                    | "diagnostics_query"
            )
        })
    {
        return Err("请为检索和委托任务选择能力方案".into());
    }
    if req
        .tools
        .iter()
        .any(|s| matches!(s.as_str(), "log_query" | "wecom_business"))
        && req.connector_ids.is_empty()
    {
        return Err("日志检索需要显式授权连接器".into());
    }
    let id = format!("grant-{}", &random_hex()[..24]);
    let token = random_hex();
    let grant = ImMcpGrant {
        id: id.clone(),
        name: req.name.trim().into(),
        profile_ids: req.profile_ids,
        connector_ids: req.connector_ids,
        tools: req.tools,
        allow_write: req.allow_write,
        created_at: now(),
        revoked_at: None,
    };
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("im-mcp/grants");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{id}.json"));
    let contents = serde_json::to_vec(&GrantFile {
        grant_id: id.clone(),
        secret: crate::secret_protect::protect_secret(&token)?,
    })
    .map_err(|e| e.to_string())?;
    // Ciphertext is bound to this Windows user. A copied file cannot authenticate
    // under another account; the pipe DACL independently excludes that account.
    std::fs::write(&path, contents).map_err(|e| e.to_string())?;
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    if let Err(e) = conn.execute(
        "INSERT INTO im_mcp_grants (id,document,token_hash) VALUES (?1,?2,?3)",
        params![
            id,
            serde_json::to_string(&grant).map_err(|e| e.to_string())?,
            digest(&token)
        ],
    ) {
        let _ = std::fs::remove_file(path);
        return Err(e.to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut servers = serde_json::Map::new();
    servers.insert(
        format!("ai-workbench-{}", &id[6..]),
        json!({"command":exe,"args":["--im-mcp","--grant-file",path]}),
    );
    Ok(json!({"grant":grant,"clientConfig":{"mcpServers":servers}}))
}

/// Reconstruct client configuration without returning or reissuing a secret.
#[tauri::command]
pub fn im_mcp_client_config(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::DbState>,
    id: String,
) -> Result<Value, String> {
    if !id.starts_with("grant-")
        || id.len() != 30
        || !id[6..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("授权 id 无效".into());
    }
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    let active: i64 = conn
        .query_row(
            "SELECT count(*) FROM im_mcp_grants WHERE id=?1 AND revoked_at IS NULL",
            [&id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if active != 1 {
        return Err("授权不存在或已撤销".into());
    }
    let path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("im-mcp/grants")
        .join(format!("{id}.json"));
    if !path.is_file() {
        return Err("授权文件已丢失，请撤销后重新创建客户端授权".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut servers = serde_json::Map::new();
    servers.insert(
        format!("ai-workbench-{}", &id[6..]),
        json!({"command":exe,"args":["--im-mcp","--grant-file",path]}),
    );
    Ok(json!({"mcpServers":servers}))
}

#[tauri::command]
pub async fn im_mcp_revoke_grant(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::DbState>,
    id: String,
) -> Result<(), String> {
    {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let raw: String = conn
            .query_row(
                "SELECT document FROM im_mcp_grants WHERE id=?1",
                [&id],
                |r| r.get(0),
            )
            .map_err(|_| "授权不存在")?;
        let mut grant: ImMcpGrant = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        grant.revoked_at = Some(now());
        conn.execute(
            "UPDATE im_mcp_grants SET document=?2, revoked_at=?3 WHERE id=?1",
            params![
                id,
                serde_json::to_string(&grant).map_err(|e| e.to_string())?,
                grant.revoked_at
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    let runs: Vec<String> = TASK_OWNERS
        .lock()
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|(_, owner)| **owner == id)
        .map(|(run, _)| run.clone())
        .collect();
    for run in runs {
        let _ = crate::im_runtime::cancel_task(app.clone(), run).await;
    }
    let docs: Vec<(String, String)> = DOC_OWNERS
        .lock()
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|(_, (owner, _))| owner == &id)
        .map(|(run, (_, project))| (run.clone(), project.clone()))
        .collect();
    for (run, project) in docs {
        let _ = crate::reverse_doc::scoped_preview_cancel(app.clone(), project, run).await;
    }
    if let Ok(dir) = app.path().app_data_dir() {
        // id comes from the DB, and is never interpreted as a relative path.
        if id.starts_with("grant-") && id[6..].bytes().all(|b| b.is_ascii_hexdigit()) {
            let _ = std::fs::remove_file(dir.join("im-mcp/grants").join(format!("{id}.json")));
        }
    }
    Ok(())
}

/// Revocation blocks new requests; deletion only cleans up an already revoked record.
fn delete_revoked_grant(
    conn: &mut rusqlite::Connection,
    credential_dir: &std::path::Path,
    id: &str,
) -> Result<(), String> {
    let suffix = id.strip_prefix("grant-").ok_or("授权 id 无效")?;
    if suffix.len() != 24 || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("授权 id 无效".into());
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let row: Option<(String, Option<i64>)> = tx
        .query_row(
            "SELECT document,revoked_at FROM im_mcp_grants WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let (document, revoked_at) = row.ok_or("授权记录不存在，请刷新列表")?;
    let grant: ImMcpGrant = serde_json::from_str(&document).map_err(|_| "授权记录损坏")?;
    if revoked_at.is_none() || grant.revoked_at.is_none() {
        return Err("请先撤销授权，再删除记录".into());
    }
    if grant.id != id {
        return Err("授权记录 id 不一致".into());
    }
    // Revoke normally removes this file. Retry deletion after a partial cleanup
    // without requiring it to exist; all other filesystem failures keep the row.
    match std::fs::remove_file(credential_dir.join(format!("{id}.json"))) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("无法清理本机授权文件，记录已保留：{error}")),
    }
    tx.execute(
        "DELETE FROM im_mcp_grants WHERE id=?1 AND revoked_at IS NOT NULL",
        [id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn im_mcp_delete_grant(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::DbState>,
    id: String,
) -> Result<(), String> {
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("im-mcp/grants");
    let mut conn = state.conn.lock().map_err(|e| e.to_string())?;
    delete_revoked_grant(&mut conn, &directory, &id)
}

#[tauri::command]
pub fn im_mcp_status(state: tauri::State<'_, crate::DbState>) -> Result<Value, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM im_mcp_grants WHERE revoked_at IS NULL",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(
        json!({"running":RUNNING.load(Ordering::Relaxed),"transport":"named-pipe","grantCount":count,"clients":CLIENTS.load(Ordering::Relaxed),"detail":DETAIL.lock().map_err(|e|e.to_string())?.clone()}),
    )
}

fn authenticate(app: &tauri::AppHandle, grant_id: &str, token: &str) -> Result<ImMcpGrant, String> {
    let state = app.state::<crate::DbState>();
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT document,token_hash FROM im_mcp_grants WHERE id=?1 AND revoked_at IS NULL",
            [grant_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let (document, expected) = row.ok_or("授权不存在或已撤销")?;
    // Equal length hashes and constant-work comparison; never log token material.
    let actual = digest(token);
    let diff = expected
        .bytes()
        .zip(actual.bytes())
        .fold(0u8, |a, (x, y)| a | (x ^ y));
    if expected.len() != actual.len() || diff != 0 {
        return Err("客户端认证失败".into());
    }
    serde_json::from_str(&document).map_err(|_| "授权记录损坏".into())
}

fn tool_schema(name: &str) -> Value {
    let (description, props, required) = match name {
        "profiles_list" => (
            "列出已授权方案的名称与版本；不返回凭据或配置。",
            json!({}),
            vec![],
        ),
        "bots_status" => (
            "只读查看已授权方案绑定 BOT 的连接状态与并发计数；不启动通道、不返回凭据。",
            json!({"profileId":{"type":"string"}}),
            vec![],
        ),
        "diagnostics_query" => (
            "读取指定已授权方案的元数据诊断；旧的无作用域记录不会返回。最多200条、扫描1MiB。",
            json!({"profileId":{"type":"string"},"accountId":{"type":"string"},"channel":{"type":"string","enum":["wecom","weixin","local"]},"requestId":{"type":"string"},"phase":{"type":"string"},"status":{"type":"string"},"from":{"type":"string"},"to":{"type":"string"},"cursor":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":200}}),
            vec!["profileId"],
        ),
        "skills_list" => (
            "读取已授权方案启用的技能。",
            json!({"profileId":{"type":"string"}}),
            vec!["profileId"],
        ),
        "doc_search" => (
            "在指定授权方案的文档目录中只读检索。",
            json!({"profileId":{"type":"string"},"query":{"type":"string"}}),
            vec!["profileId", "query"],
        ),
        "code_search" => (
            "在指定授权方案的工作区内按字面量只读搜索源码。",
            json!({"profileId":{"type":"string"},"query":{"type":"string"}}),
            vec!["profileId", "query"],
        ),
        "log_query" => (
            "对显式授权的 SkyWalking 连接器执行只读查询。",
            json!({"connectorId":{"type":"string"},"query":{"type":"object"}}),
            vec!["connectorId", "query"],
        ),
        "wecom_business" => (
            "通过显式授权的企微业务连接器查询文档、日程、表格；写入要求 allowWrite。",
            json!({"connectorId":{"type":"string"},"operation":{"type":"string","enum":["wecom_doc_list","wecom_doc_read","wecom_calendar_list","wecom_sheet_list","wecom_doc_create","wecom_calendar_create","wecom_sheet_create","wecom_sheet_add_row"]},"arguments":{"type":"object"}}),
            vec!["connectorId", "operation", "arguments"],
        ),
        "reverse_doc_start" => (
            "在独立 Git 工作树中生成逆向文档预览；需要写授权，不推送、不通知。",
            json!({"profileId":{"type":"string"}}),
            vec!["profileId"],
        ),
        "reverse_doc_status" | "reverse_doc_cancel" => (
            "读取或停止本客户端生成的逆向文档预览。",
            json!({"runId":{"type":"string"}}),
            vec!["runId"],
        ),
        "task_respond" => (
            "回应本客户端任务正在等待的审批；审批范围仍遵守方案权限。",
            json!({"runId":{"type":"string"},"text":{"type":"string"}}),
            vec!["runId", "text"],
        ),
        "task_start" => (
            "把任务委托给显式授权的能力方案；返回 runId，后续轮询状态。",
            json!({"profileId":{"type":"string"},"text":{"type":"string"},"sessionId":{"type":"string"}}),
            vec!["profileId", "text"],
        ),
        _ => (
            "读取或取消本客户端自己发起的任务。",
            json!({"runId":{"type":"string"}}),
            vec!["runId"],
        ),
    };
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false},"annotations":{"readOnlyHint":!matches!(name,"task_start"|"task_cancel"|"task_respond"|"wecom_business"|"reverse_doc_start"|"reverse_doc_cancel"),"destructiveHint":false,"openWorldHint":matches!(name,"log_query"|"task_start")}})
}

fn scoped_workspace(mut workspace: Value, grant: &ImMcpGrant) -> Value {
    // Passing a narrowed document to the shared builder prevents a granted
    // profile's other connector bindings from becoming ambient authority.
    if let Some(connectors) = workspace["connectors"].as_array_mut() {
        connectors.retain(|v| {
            v["id"]
                .as_str()
                .is_some_and(|id| grant.connector_ids.iter().any(|s| s == id))
        });
    }
    if let Some(profiles) = workspace["profiles"].as_array_mut() {
        profiles.retain(|v| {
            v["id"]
                .as_str()
                .is_some_and(|id| grant.profile_ids.iter().any(|s| s == id))
        });
        for profile in profiles {
            if let Some(ids) = profile["connectorIds"].as_array_mut() {
                ids.retain(|v| {
                    v.as_str()
                        .is_some_and(|id| grant.connector_ids.iter().any(|s| s == id))
                });
            }
            // External tasks cannot recursively acquire arbitrary MCP authority.
            profile["mcpServerIds"] = json!([]);
            if profile["config"]["permission"] == "full" {
                profile["config"]["permission"] = json!("workspace");
            }
            if let Some(config) = profile["config"].as_object_mut() {
                for key in [
                    "corpId",
                    "corpSecret",
                    "skywalkingAddr",
                    "skywalkingHeader",
                    "webhookUrl",
                    "webhookFeishu",
                    "webhookDingtalk",
                ] {
                    config.remove(key);
                }
            }
        }
    }
    workspace
}

async fn invoke_tool(
    app: &tauri::AppHandle,
    grant: &ImMcpGrant,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    let workspace = scoped_workspace(read_workspace(app)?, grant);
    if name == "profiles_list" {
        return Ok(Value::Array(
            workspace["profiles"]
                .as_array()
                .unwrap_or(&Vec::new())
                .iter()
                .map(|p| json!({"id":p["id"],"name":p["name"],"revision":p["revision"]}))
                .collect(),
        ));
    }
    if name == "bots_status" {
        let profile = args.get("profileId").and_then(Value::as_str);
        if let Some(profile) = profile {
            profile_allowed(grant, profile)?;
        }
        let status = serde_json::to_value(crate::im_runtime::im_runtime_status(app.clone()).await?)
            .map_err(|e| e.to_string())?;
        return Ok(scoped_bot_status(&workspace, &status, profile));
    }
    if name == "diagnostics_query" {
        let filter = scoped_diagnostic_filter(&workspace, grant, &args)?;
        let cursor = args
            .get("cursor")
            .and_then(Value::as_str)
            .map(str::to_string);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(50)
            .clamp(1, 200) as usize;
        return tokio::task::spawn_blocking(move||{
            let page=crate::wecom_diagnostics::query(filter,cursor,Some(limit))?;
            // Health is a process-wide writer diagnostic; do not expose it to a
            // client with authority over only a subset of profiles.
            Ok(json!({"events":page.events,"nextCursor":page.next_cursor,"partial":page.partial,"scannedBytes":page.scanned_bytes,"readErrors":page.read_errors}))
        }).await.map_err(|_|"诊断查询任务失败".to_string())?;
    }
    if matches!(name, "reverse_doc_status" | "reverse_doc_cancel") {
        let run = str_arg(&args, "runId")?.to_string();
        let project = {
            let owners = DOC_OWNERS.lock().map_err(|e| e.to_string())?;
            let (owner, project) = owners.get(&run).ok_or("文档任务不存在")?;
            if owner != &grant.id {
                return Err("只能访问本客户端发起的文档任务".into());
            }
            project.clone()
        };
        return if name == "reverse_doc_status" {
            crate::reverse_doc::scoped_preview_status(app, &project, &run)
        } else {
            crate::reverse_doc::scoped_preview_cancel(app.clone(), project, run).await?;
            Ok(json!({"cancelled":true}))
        };
    }
    if matches!(name, "task_status" | "task_cancel" | "task_respond") {
        let run = str_arg(&args, "runId")?.to_string();
        if TASK_OWNERS.lock().map_err(|e| e.to_string())?.get(&run) != Some(&grant.id) {
            return Err("只能访问本客户端发起的任务".into());
        }
        return match name {
            "task_status" => crate::im_runtime::task_status(app.clone(), run).await,
            "task_respond" => {
                crate::im_runtime::task_respond(app.clone(), run, str_arg(&args, "text")?.into())
                    .await?;
                Ok(json!({"accepted":true}))
            }
            _ => {
                crate::im_runtime::cancel_task(app.clone(), run).await?;
                Ok(json!({"cancelled":true}))
            }
        };
    }
    if name == "wecom_business" {
        let id = str_arg(&args, "connectorId")?;
        if !grant.connector_ids.iter().any(|s| s == id) {
            return Err("企微业务连接器未授权".into());
        }
        let connector = workspace["connectors"]
            .as_array()
            .and_then(|v| v.iter().find(|c| c["id"] == id))
            .ok_or("连接器已删除")?;
        if !crate::im_connector_route::enabled(connector) {
            return Err("连接器已停用".into());
        }
        if connector["kind"] != "wecom-business" {
            return Err("请选择企业微信业务连接器".into());
        }
        let operation = str_arg(&args, "operation")?;
        let read_ops = [
            "wecom_doc_list",
            "wecom_doc_read",
            "wecom_calendar_list",
            "wecom_sheet_list",
        ];
        let write_ops = [
            "wecom_doc_create",
            "wecom_calendar_create",
            "wecom_sheet_create",
            "wecom_sheet_add_row",
        ];
        if !read_ops.contains(&operation) && !(grant.allow_write && write_ops.contains(&operation))
        {
            return Err("该企微操作未授权；写入需要显式开启客户端写权限".into());
        }
        let corp = connector["config"]["corpId"]
            .as_str()
            .ok_or("连接器缺少 Corpid")?;
        let secret = crate::secret_protect::unprotect_secret(
            connector["config"]["corpSecret"].as_str().unwrap_or(""),
        )?;
        let arguments = args
            .get("arguments")
            .filter(|a| a.is_object())
            .ok_or("arguments 必须是对象")?;
        return crate::wecom_biz::run_with_credentials(corp, &secret, operation, arguments)
            .await
            .map(Value::String);
    }
    if name == "log_query" {
        let id = str_arg(&args, "connectorId")?;
        if !grant.connector_ids.iter().any(|s| s == id) {
            return Err("日志连接器未授权".into());
        }
        let connector = workspace["connectors"]
            .as_array()
            .and_then(|v| v.iter().find(|c| c["id"] == id))
            .ok_or("连接器已删除")?;
        if !crate::im_connector_route::enabled(connector) {
            return Err("连接器已停用".into());
        }
        if connector["kind"] != "skywalking" {
            return Err("仅支持 SkyWalking 日志连接器".into());
        }
        let addr = connector["config"]["addr"]
            .as_str()
            .ok_or("日志连接器缺少地址")?;
        let header = crate::secret_protect::unprotect_secret(
            connector["config"]["header"].as_str().unwrap_or(""),
        )?;
        let mut query = args
            .get("query")
            .filter(|v| v.is_object())
            .cloned()
            .ok_or("query 必须为对象")?;
        if let Some(offset) = connector["config"]["timezoneOffsetMinutes"].as_i64() {
            query["timezone_offset_minutes"] = json!(offset);
        }
        return crate::wecom_skywalking::run(addr, &header, &query)
            .await
            .map(Value::String);
    }
    let id = str_arg(&args, "profileId")?;
    profile_allowed(grant, id)?;
    let profile = workspace["profiles"]
        .as_array()
        .and_then(|v| v.iter().find(|p| p["id"] == id))
        .ok_or("方案已删除")?;
    if name == "reverse_doc_start" {
        if !grant.allow_write {
            return Err("逆向文档生成需要显式开启客户端写权限".into());
        }
        if DOC_OWNERS.lock().map_err(|e| e.to_string())?.len() >= 1000 {
            return Err("文档任务记录已满，请重启应用后重试".into());
        }
        let config = crate::im_config::build_profile_request(app, &workspace, id)?;
        let result = crate::reverse_doc::start_scoped_preview(app.clone(), config).await?;
        let run = result["runId"]
            .as_str()
            .ok_or("文档任务缺少 runId")?
            .to_string();
        let project = result["projectId"]
            .as_str()
            .ok_or("文档任务缺少 projectId")?
            .to_string();
        DOC_OWNERS
            .lock()
            .map_err(|e| e.to_string())?
            .insert(run.clone(), (grant.id.clone(), project.clone()));
        let active = {
            let state = app.state::<crate::DbState>();
            let conn = state.conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                "SELECT count(*) FROM im_mcp_grants WHERE id=?1 AND revoked_at IS NULL",
                [&grant.id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(|e| e.to_string())?
                > 0
        };
        if !active {
            let _ = crate::reverse_doc::scoped_preview_cancel(app.clone(), project, run).await;
            return Err("授权已撤销，文档任务已取消".into());
        }
        return Ok(result);
    }
    if name == "skills_list" {
        let root = profile["config"]["repoPath"].as_str();
        let names = profile["skillNames"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        return Ok(json!(crate::im_services::list_skills(
            Some(&workspace),
            root
        )
        .into_iter()
        .filter(|s| s.enabled && names.iter().any(|n| n.as_str() == Some(&s.name)))
        .collect::<Vec<_>>()));
    }
    if name == "task_start" {
        if profile["config"]["repoPath"]
            .as_str()
            .is_none_or(|root| root.trim().is_empty())
        {
            return Err("外部委托任务必须在能力方案中显式绑定工作区".into());
        }
        // External MCP grants continue to authorize only the profile's workspace.
        // Codex IM itself permits a separately configured document root.
        if profile["config"]["engine"] == "codex" {
            let config = &profile["config"];
            let root = std::fs::canonicalize(config["repoPath"].as_str().unwrap_or_default())
                .map_err(|_| "外部委托任务工作区不存在")?;
            let doc = std::path::Path::new(config["docDir"].as_str().unwrap_or("doc"));
            if doc.is_absolute()
                && !std::fs::canonicalize(doc).is_ok_and(|path| path.starts_with(&root))
            {
                return Err("外部 MCP 授权不包含工作区之外的 Codex 文档目录".into());
            }
        }
        let mut req: crate::im_services::TaskRequest =
            serde_json::from_value(args).map_err(|e| e.to_string())?;
        // Client supplied session ids cannot collide across grants.
        req.session_id = Some(format!(
            "mcp:{}:{}",
            grant.id,
            req.session_id.unwrap_or_else(random_hex)
        ));
        if TASK_OWNERS.lock().map_err(|e| e.to_string())?.len() >= 10_000 {
            return Err("MCP 任务记录已满，请重启应用后重试".into());
        }
        let result =
            crate::im_services::start_task(app, req, &workspace, !grant.allow_write).await?;
        if let Some(run) = result["runId"].as_str() {
            let mut owners = TASK_OWNERS.lock().map_err(|e| e.to_string())?;
            owners.insert(run.to_string(), grant.id.clone());
        }
        // Close the revoke/start race: ownership is visible before rechecking,
        // so either revoke cancels it or this post-start check does.
        let active = {
            let state = app.state::<crate::DbState>();
            let conn = state.conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                "SELECT count(*) FROM im_mcp_grants WHERE id=?1 AND revoked_at IS NULL",
                [&grant.id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(|e| e.to_string())?
                > 0
        };
        if !active {
            if let Some(run) = result["runId"].as_str() {
                let _ = crate::im_runtime::cancel_task(app.clone(), run.into()).await;
            }
            return Err("客户端授权已撤销，任务已取消".into());
        }
        return Ok(result);
    }
    let query = str_arg(&args, "query")?.to_string();
    if query.len() > 512 {
        return Err("检索词最多 512 字节".into());
    }
    let root = profile["config"]["repoPath"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("方案未绑定工作区")?
        .to_string();
    if name == "doc_search" {
        let doc = profile["config"]["docDir"]
            .as_str()
            .unwrap_or("doc")
            .to_string();
        return tokio::task::spawn_blocking(move || doc_search(&root, &doc, &query))
            .await
            .map_err(|e| e.to_string())?;
    }
    if name == "code_search" {
        return tokio::task::spawn_blocking(move || code_search(&root, &query))
            .await
            .map_err(|e| e.to_string())?;
    }
    Err("未知能力".into())
}

fn scoped_bot_status(workspace: &Value, status: &Value, profile: Option<&str>) -> Value {
    let mut result = Vec::new();
    for account in workspace["accounts"].as_array().into_iter().flatten() {
        if !workspace["profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| p["id"] == account["profileId"])
        {
            continue;
        }
        if profile.is_some_and(|id| account["profileId"].as_str() != Some(id)) {
            continue;
        }
        let active = status["bots"].as_array().into_iter().flatten().find(|b| {
            b["accountId"] == account["id"]
                && b["profileId"] == account["profileId"]
                && b["channel"] == account["channel"]
        });
        let mut view = json!({"accountId":account["id"],"name":account["name"],"channel":account["channel"],"profileId":account["profileId"],"enabled":account["enabled"],"state":"stopped","activeJobs":0,"waitingJobs":0,"maxJobs":0,"sharedTasks":0,"connectedMs":null,"engine":"","hasError":false});
        if let Some(active) = active {
            for key in [
                "state",
                "activeJobs",
                "waitingJobs",
                "maxJobs",
                "sharedTasks",
                "connectedMs",
                "engine",
            ] {
                if let Some(value) = active.get(key) {
                    view[key] = value.clone();
                }
            }
            view["hasError"] = json!(active["lastError"].as_str().is_some_and(|s| !s.is_empty()));
        }
        result.push(view);
    }
    json!({"bots":result})
}

fn scoped_diagnostic_filter(
    workspace: &Value,
    grant: &ImMcpGrant,
    args: &Value,
) -> Result<crate::wecom_diagnostics::QueryFilter, String> {
    let profile = str_arg(args, "profileId")?;
    profile_allowed(grant, profile)?;
    if !workspace["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|p| p["id"] == profile)
    {
        return Err("能力方案已删除".into());
    }
    let string = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_string);
    let channel = string("channel");
    if channel
        .as_ref()
        .is_some_and(|c| !matches!(c.as_str(), "wecom" | "weixin" | "local"))
    {
        return Err("未知诊断通道".into());
    }
    let account_id = string("accountId");
    if let Some(id) = &account_id {
        if !workspace["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|a| {
                a["id"] == id.as_str()
                    && a["profileId"] == profile
                    && channel.as_ref().is_none_or(|c| a["channel"] == c.as_str())
            })
        {
            return Err("该 BOT 不属于已授权方案或通道".into());
        }
    }
    Ok(crate::wecom_diagnostics::QueryFilter {
        profile_id: Some(profile.into()),
        account_id,
        channel,
        request_id: string("requestId"),
        phase: string("phase"),
        status: string("status"),
        from: string("from"),
        to: string("to"),
    })
}

fn doc_search(workspace: &str, doc_dir: &str, needle: &str) -> Result<Value, String> {
    let workspace = std::fs::canonicalize(workspace).map_err(|_| "工作区不存在")?;
    let root = std::fs::canonicalize(workspace.join(doc_dir)).map_err(|_| "文档目录不存在")?;
    if !root.starts_with(&workspace) {
        return Err("文档目录必须位于已授权工作区内".into());
    }
    let mut stack = vec![root.clone()];
    let mut visited = std::collections::HashSet::new();
    let mut hits = Vec::new();
    let mut scanned = 0usize;
    let mut partial = false;
    let folded = needle.to_lowercase();
    'walk: while let Some(dir) = stack.pop() {
        if !visited.insert(dir.clone()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            partial = true;
            continue;
        };
        for entry in entries.flatten() {
            scanned += 1;
            if scanned > 3000 || hits.len() >= 30 {
                partial = true;
                break 'walk;
            }
            let Ok(path) = std::fs::canonicalize(entry.path()) else {
                continue;
            };
            if !path.starts_with(&root) || path.components().any(|c| c.as_os_str() == ".git") {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                if !matches!(
                    path.file_name().and_then(|s| s.to_str()),
                    Some("node_modules" | "target" | "dist" | ".ai-workbench")
                ) {
                    stack.push(path);
                }
                continue;
            }
            if meta.len() > 4 * 1024 * 1024 {
                partial = true;
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let text = match ext.as_str() {
                "md" | "markdown" | "txt" | "rst" | "adoc" => std::fs::read_to_string(&path)
                    .unwrap_or_default()
                    .chars()
                    .take(80_000)
                    .collect::<String>(),
                "docx" | "pdf" => {
                    crate::agent_docs::read_document(&path, 80_000).unwrap_or_default()
                }
                _ => continue,
            };
            let matches:Vec<Value>=text.lines().enumerate().filter(|(_,line)|line.to_lowercase().contains(&folded)).take(5)
                .map(|(i,line)|json!({"line":i+1,"text":line.chars().take(600).collect::<String>()})).collect();
            if !matches.is_empty() {
                hits.push(json!({"path":path.strip_prefix(&workspace).unwrap_or(&path).to_string_lossy().replace('\\',"/"),"matches":matches}));
            }
        }
    }
    Ok(json!({"hits":hits,"scanned":scanned,"partial":partial}))
}

fn code_search(root: &str, needle: &str) -> Result<Value, String> {
    let root = std::fs::canonicalize(root).map_err(|_| "工作区不存在")?;
    let mut hits = Vec::new();
    let mut scanned = 0usize;
    let mut partial = false;
    crate::agent_fs::walk(&root, "", false, |path| {
        scanned += 1;
        if scanned > 5000 || hits.len() >= 100 {
            partial = true;
            return false;
        }
        let Ok(real) = std::fs::canonicalize(path) else {
            return true;
        };
        if !real.starts_with(&root) || real.components().any(|c| c.as_os_str() == ".git") {
            return true;
        }
        let name = real
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        if name == ".env"
            || name.starts_with(".env.")
            || matches!(
                name.as_str(),
                "credentials.json" | "secrets.json" | "id_rsa" | "id_ed25519"
            )
        {
            return true;
        }
        if std::fs::metadata(&real).map_or(true, |m| m.len() > 512_000) {
            return true;
        }
        let Ok(text) = std::fs::read_to_string(&real) else {
            return true;
        };
        for (line, text) in text.lines().enumerate() {
            if text.contains(needle) {
                hits.push(json!({"path":path.strip_prefix(&root).unwrap_or(path).to_string_lossy().replace('\\',"/"),"line":line+1,"text":text.chars().take(500).collect::<String>()}));
                if hits.len() >= 100 {
                    partial = true;
                    break;
                }
            }
        }
        true
    })?;
    Ok(json!({"hits":hits,"scanned":scanned,"partial":partial}))
}

fn redact_configured_secrets(app: &tauri::AppHandle, value: Value) -> Value {
    fn collect(value: &Value, secrets: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    if matches!(
                        key.as_str(),
                        "botSecret"
                            | "botToken"
                            | "corpSecret"
                            | "apiKey"
                            | "api_key"
                            | "header"
                            | "skywalkingHeader"
                            | "webSearchKey"
                            | "webhookUrl"
                            | "webhookFeishu"
                            | "webhookDingtalk"
                            | "url"
                    ) {
                        if let Some(text) = value.as_str().filter(|s| s.len() >= 4) {
                            secrets.push(text.into());
                            if let Ok(plain) = crate::secret_protect::unprotect_secret(text) {
                                if plain.len() >= 4 {
                                    secrets.push(plain);
                                }
                            }
                        }
                    } else {
                        collect(value, secrets);
                    }
                }
            }
            Value::Array(values) => {
                for value in values {
                    collect(value, secrets);
                }
            }
            _ => {}
        }
    }
    fn scrub(value: &mut Value, secrets: &[String]) {
        match value {
            Value::String(text) => {
                for secret in secrets {
                    *text = text.replace(secret, "[credential redacted]");
                }
            }
            Value::Object(map) => {
                for child in map.values_mut() {
                    scrub(child, secrets);
                }
            }
            Value::Array(values) => {
                for child in values {
                    scrub(child, secrets);
                }
            }
            _ => {}
        }
    }
    let mut secrets = Vec::new();
    if let Ok(workspace) = read_workspace(app) {
        collect(&workspace, &mut secrets);
    }
    let state = app.state::<crate::DbState>();
    if let Ok(conn) = state.conn.lock() {
        if let Ok(mut stmt) = conn.prepare("SELECT api_key FROM ai_models") {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for raw in rows.flatten() {
                    collect(&json!({"api_key":raw}), &mut secrets);
                }
            }
        }
    }
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    secrets.dedup();
    let mut value = value;
    scrub(&mut value, &secrets);
    value
}

async fn dispatch(
    app: &tauri::AppHandle,
    grant: &ImMcpGrant,
    request: &Value,
) -> Result<Value, Value> {
    let method = request["method"]
        .as_str()
        .ok_or_else(|| error(-32600, "Invalid Request"))?;
    match method {
        "initialize" => Ok(
            json!({"protocolVersion":"2024-11-05","serverInfo":{"name":"AI Workbench IM","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{},"resources":{},"prompts":{}}}),
        ),
        "ping" | "notifications/initialized" | "notifications/cancelled" => Ok(json!({})),
        "tools/list" => {
            Ok(json!({"tools":grant.tools.iter().map(|n|tool_schema(n)).collect::<Vec<_>>()}))
        }
        "tools/call" => {
            let name = request["params"]["name"]
                .as_str()
                .ok_or_else(|| error(-32602, "Missing tool name"))?;
            allowed(grant, name)?;
            let args = request["params"]
                .get("arguments")
                .cloned()
                .unwrap_or(json!({}));
            match invoke_tool(app, grant, name, args).await {
                Ok(result) => {
                    let result = redact_configured_secrets(app, result);
                    Ok(
                        json!({"content":[{"type":"text","text":serde_json::to_string(&result).unwrap_or_default()}],"isError":false}),
                    )
                }
                Err(message) => {
                    let message = redact_configured_secrets(app, Value::String(message));
                    Ok(json!({"content":[{"type":"text","text":message}],"isError":true}))
                }
            }
        }
        "resources/list" => Ok(
            json!({"resources":grant.profile_ids.iter().map(|id|json!({"uri":format!("im://profiles/{id}"),"name":format!("能力方案 {id}"),"mimeType":"application/json"})).collect::<Vec<_>>()}),
        ),
        "resources/read" => {
            let uri = request["params"]["uri"]
                .as_str()
                .ok_or_else(|| error(-32602, "Missing resource URI"))?;
            let id = uri
                .strip_prefix("im://profiles/")
                .ok_or_else(|| error(-32003, "Resource not allowed"))?;
            profile_allowed(grant, id).map_err(|m| error(-32003, &m))?;
            let workspace = read_workspace(app).map_err(|m| error(-32603, &m))?;
            let profile = workspace["profiles"]
                .as_array()
                .and_then(|v| v.iter().find(|p| p["id"] == id))
                .ok_or_else(|| error(-32002, "方案已删除"))?;
            let body = json!({"id":profile["id"],"name":profile["name"],"revision":profile["revision"],"skillNames":profile["skillNames"]});
            Ok(
                json!({"contents":[{"uri":uri,"mimeType":"application/json","text":body.to_string()}]}),
            )
        }
        "prompts/list" => Ok(json!({"prompts":[]})),
        _ => Err(error(-32601, "Method not found")),
    }
}

pub(crate) async fn read_frame<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<Option<Vec<u8>>, String> {
    let mut frame = Vec::new();
    loop {
        let bytes = reader.fill_buf().await.map_err(|e| e.to_string())?;
        if bytes.is_empty() {
            return if frame.is_empty() {
                Ok(None)
            } else {
                Err("不完整的 JSON-RPC 消息".into())
            };
        }
        let end = bytes.iter().position(|b| *b == b'\n').map(|n| n + 1);
        let count = end.unwrap_or(bytes.len());
        if frame.len() + count > FRAME_CAP {
            return Err("JSON-RPC 消息超过 1MB".into());
        }
        frame.extend_from_slice(&bytes[..count]);
        reader.consume(count);
        if end.is_some() {
            return Ok(Some(frame));
        }
    }
}

#[cfg(windows)]
pub(crate) mod pipe {
    use super::*;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    fn sid() -> Result<String, String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
                .map_err(|e| e.to_string())?;
            let result = (|| {
                let mut size = 0u32;
                let _ = GetTokenInformation(token, TokenUser, None, 0, &mut size);
                let mut buf = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
                GetTokenInformation(
                    token,
                    TokenUser,
                    Some(buf.as_mut_ptr().cast()),
                    size,
                    &mut size,
                )
                .map_err(|e| e.to_string())?;
                let user = &*(buf.as_ptr().cast::<TOKEN_USER>());
                let mut string = PWSTR::null();
                ConvertSidToStringSidW(user.User.Sid, &mut string).map_err(|e| e.to_string())?;
                let result = string.to_string().map_err(|e| e.to_string());
                let _ = LocalFree(Some(HLOCAL(string.0.cast())));
                result
            })();
            let _ = CloseHandle(token);
            result
        }
    }
    pub fn name() -> Result<String, String> {
        Ok(format!(
            r"\\.\pipe\ai-workbench-im-{}",
            &digest(&sid()?)[..32]
        ))
    }
    pub fn create(first: bool) -> Result<tokio::net::windows::named_pipe::NamedPipeServer, String> {
        create_named(&name()?, first)
    }
    pub(crate) fn create_named(
        pipe_name: &str,
        first: bool,
    ) -> Result<tokio::net::windows::named_pipe::NamedPipeServer, String> {
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{})", sid()?)
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| e.to_string())?;
            let mut attrs = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };
            let result = tokio::net::windows::named_pipe::ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    pipe_name,
                    (&mut attrs as *mut SECURITY_ATTRIBUTES).cast(),
                )
                .map_err(|e| e.to_string());
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            result
        }
    }
}

/// Called after the app DB has been managed. This never launches a second GUI.
pub fn start(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    {
        let runtime = tauri::async_runtime::handle();
        let runtime_guard = runtime.inner().enter();
        let server = match pipe::create(true) {
            Ok(server) => server,
            Err(message) => {
                if let Ok(mut detail) = DETAIL.lock() {
                    *detail = message.clone();
                }
                return Err(message);
            }
        };
        drop(runtime_guard);
        RUNNING.store(true, Ordering::Relaxed);
        *DETAIL.lock().map_err(|e| e.to_string())? =
            "仅当前 Windows 用户可访问；应用退出后桥接不可用".into();
        tauri::async_runtime::spawn(async move {
            let mut server = server;
            loop {
                if let Err(e) = server.connect().await {
                    if let Ok(mut detail) = DETAIL.lock() {
                        *detail = e.to_string();
                    }
                    break;
                }
                let next = match pipe::create(false) {
                    Ok(next) => next,
                    Err(e) => {
                        if let Ok(mut detail) = DETAIL.lock() {
                            *detail = e;
                        }
                        break;
                    }
                };
                let connected = std::mem::replace(&mut server, next);
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let previous = CLIENTS.fetch_add(1, Ordering::Relaxed);
                    if previous < 32 {
                        let _ = serve(app, connected).await;
                    }
                    CLIENTS.fetch_sub(1, Ordering::Relaxed);
                });
            }
            RUNNING.store(false, Ordering::Relaxed);
        });
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err("本地 MCP 桥接仅支持 Windows".into())
    }
}

#[cfg(windows)]
async fn serve(
    app: tauri::AppHandle,
    stream: tokio::net::windows::named_pipe::NamedPipeServer,
) -> Result<(), String> {
    let (read, mut write) = tokio::io::split(stream);
    let mut reader = BufReader::new(read);
    // One envelope authenticates each forwarded message; revoking a grant takes
    // effect on open connections without restarting the pipe server.
    while let Some(line) =
        tokio::time::timeout(std::time::Duration::from_secs(900), read_frame(&mut reader))
            .await
            .map_err(|_| "MCP 连接空闲超时")??
    {
        let envelope: Value = serde_json::from_slice(&line).map_err(|_| "无效桥接消息")?;
        let request = &envelope["request"];
        let id = request.get("id").cloned();
        let response = match authenticate(
            &app,
            envelope["grantId"].as_str().unwrap_or(""),
            envelope["token"].as_str().unwrap_or(""),
        ) {
            Ok(grant) => match dispatch(&app, &grant, request).await {
                Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
                Err(err) => json!({"jsonrpc":"2.0","id":id,"error":err}),
            },
            Err(message) => json!({"jsonrpc":"2.0","id":id,"error":error(-32003,&message)}),
        };
        // Acknowledge forwarded notifications internally; bridge never writes
        // that acknowledgement to its MCP stdout.
        let mut bytes = serde_json::to_vec(&response).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        write.write_all(&bytes).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `main` invokes this before Tauri/single-instance initialization. Stdout is
/// exclusively newline-delimited MCP JSON-RPC; diagnostics go to stderr.
pub fn run_stdio_bridge() -> Result<(), String> {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        let path = args
            .windows(2)
            .find(|v| v[0] == "--grant-file")
            .map(|v| v[1].clone())
            .ok_or("缺少 --grant-file")?;
        let meta = std::fs::metadata(&path)
            .map_err(|_| "授权文件不存在；请在 AI Workbench 中创建客户端授权")?;
        if meta.len() > 16_384 {
            return Err("授权文件无效".into());
        }
        let grant: GrantFile =
            serde_json::from_slice(&std::fs::read(&path).map_err(|e| e.to_string())?)
                .map_err(|_| "授权文件格式无效")?;
        let token = crate::secret_protect::unprotect_secret(&grant.secret)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async move {
            let mut client = None;
            for attempt in 0..20 {
                match tokio::net::windows::named_pipe::ClientOptions::new().open(pipe::name()?) {
                    Ok(pipe)=>{client=Some(pipe);break;},
                    Err(e) if e.raw_os_error()==Some(231) && attempt<19 => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                    Err(_)=>return Err("AI Workbench 后台未运行；请先打开应用".into()),
                }
            }
            let stream = client.ok_or("后台桥接繁忙")?;
            let (read,mut write) = tokio::io::split(stream);
            let mut pipe_reader = BufReader::new(read);
            // Rust's cached stdio can be null in a windows_subsystem GUI exe.
            // MCP launches us with inherited pipe handles; use those directly.
            use std::os::windows::io::FromRawHandle;
            use windows::Win32::System::Console::{GetStdHandle,STD_INPUT_HANDLE,STD_OUTPUT_HANDLE};
            let input_handle=unsafe{GetStdHandle(STD_INPUT_HANDLE)}.map_err(|_|"MCP stdin 不可用；请由 MCP 客户端启动")?;
            let output_handle=unsafe{GetStdHandle(STD_OUTPUT_HANDLE)}.map_err(|_|"MCP stdout 不可用；请由 MCP 客户端启动")?;
            if input_handle.is_invalid() || output_handle.is_invalid(){return Err("MCP 需要客户端提供 stdin/stdout 管道".into());}
            let input_file=unsafe{std::fs::File::from_raw_handle(input_handle.0)};
            let output_file=unsafe{std::fs::File::from_raw_handle(output_handle.0)};
            let mut input = BufReader::new(tokio::fs::File::from_std(input_file));
            let mut output = tokio::fs::File::from_std(output_file);
            while let Some(line) = read_frame(&mut input).await? {
                let request: Value = match serde_json::from_slice(&line) {
                    Ok(v)=>v,
                    Err(_)=>{output.write_all(format!("{}\n",json!({"jsonrpc":"2.0","id":null,"error":error(-32700,"Parse error")})).as_bytes()).await.map_err(|e|e.to_string())?;output.flush().await.map_err(|e|e.to_string())?;continue;}
                };
                let notification = request.get("id").is_none();
                let mut frame=serde_json::to_vec(&json!({"grantId":grant.grant_id,"token":token,"request":request})).map_err(|e|e.to_string())?;frame.push(b'\n');
                write.write_all(&frame).await.map_err(|e|e.to_string())?;
                let response=read_frame(&mut pipe_reader).await?.ok_or("AI Workbench 后台连接已关闭")?;
                if !notification { output.write_all(&response).await.map_err(|e|e.to_string())?;output.flush().await.map_err(|e|e.to_string())?; }
            }
            Ok(())
        })
    }
    #[cfg(not(windows))]
    {
        Err("本地 MCP 桥接仅支持 Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn deletion_fixture(revoked: bool) -> (rusqlite::Connection, std::path::PathBuf, String) {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::im_workspace::init(&conn).unwrap();
        let id = format!("grant-{}", &random_hex()[..24]);
        let mut record = grant();
        record.id = id.clone();
        record.revoked_at = revoked.then_some(42);
        conn.execute("INSERT INTO im_mcp_grants (id,document,token_hash,revoked_at) VALUES (?1,?2,'hash',?3)", params![id, serde_json::to_string(&record).unwrap(), record.revoked_at]).unwrap();
        let dir = std::env::temp_dir().join(format!("aw-grant-delete-{}", random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.json")), "encrypted fixture").unwrap();
        (conn, dir, id)
    }
    #[test]
    fn delete_revoked_grant_removes_only_its_record_and_credential() {
        let (mut conn, dir, id) = deletion_fixture(true);
        conn.execute(
            "INSERT INTO im_mcp_grants (id,document,token_hash) VALUES ('other','{}','other-hash')",
            [],
        )
        .unwrap();
        delete_revoked_grant(&mut conn, &dir, &id).unwrap();
        assert!(!dir.join(format!("{id}.json")).exists());
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM im_mcp_grants WHERE id=?1",
                [&id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM im_mcp_grants WHERE id='other'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert!(delete_revoked_grant(&mut conn, &dir, &id).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn delete_revoked_grant_rejects_active_and_invalid_ids_without_mutation() {
        let (mut conn, dir, id) = deletion_fixture(false);
        assert!(delete_revoked_grant(&mut conn, &dir, &id)
            .unwrap_err()
            .contains("先撤销"));
        for invalid in [
            "../escape",
            "grant-../escape",
            "grant-",
            "grant-测试测试测试测试测试测试测试测试",
        ] {
            assert!(delete_revoked_grant(&mut conn, &dir, invalid).is_err());
        }
        assert!(dir.join(format!("{id}.json")).is_file());
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM im_mcp_grants WHERE id=?1 AND revoked_at IS NULL",
                [&id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn delete_revoked_grant_accepts_missing_file_and_preserves_record_on_cleanup_failure() {
        let (mut conn, dir, id) = deletion_fixture(true);
        let path = dir.join(format!("{id}.json"));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(delete_revoked_grant(&mut conn, &dir, &id).is_err());
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM im_mcp_grants WHERE id=?1",
                [&id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        std::fs::remove_dir(&path).unwrap();
        delete_revoked_grant(&mut conn, &dir, &id).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn delete_revoked_grant_checks_document_revocation_and_rolls_back_database_failure() {
        let (mut conn, dir, id) = deletion_fixture(false);
        conn.execute("UPDATE im_mcp_grants SET revoked_at=42 WHERE id=?1", [&id])
            .unwrap();
        assert!(delete_revoked_grant(&mut conn, &dir, &id).is_err());
        assert!(dir.join(format!("{id}.json")).is_file());
        let mut record = grant();
        record.id = id.clone();
        record.revoked_at = Some(42);
        conn.execute(
            "UPDATE im_mcp_grants SET document=?2 WHERE id=?1",
            params![id, serde_json::to_string(&record).unwrap()],
        )
        .unwrap();
        conn.execute_batch("CREATE TRIGGER deny_grant_delete BEFORE DELETE ON im_mcp_grants BEGIN SELECT RAISE(ABORT,'delete blocked'); END").unwrap();
        assert!(delete_revoked_grant(&mut conn, &dir, &id).is_err());
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM im_mcp_grants WHERE id=?1",
                [&id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        conn.execute_batch("DROP TRIGGER deny_grant_delete")
            .unwrap();
        delete_revoked_grant(&mut conn, &dir, &id).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
    fn grant() -> ImMcpGrant {
        ImMcpGrant {
            id: "g".into(),
            name: "test".into(),
            profile_ids: vec!["p1".into()],
            connector_ids: vec!["c1".into()],
            tools: vec!["doc_search".into()],
            allow_write: false,
            created_at: 0,
            revoked_at: None,
        }
    }
    #[test]
    fn scopes_do_not_fall_back_to_other_profiles_or_connectors() {
        let grant = grant();
        assert!(profile_allowed(&grant, "p2").is_err());
        assert!(profile_allowed(&grant, "").is_err());
        assert!(allowed(&grant, "task_start").is_err());
        let workspace = json!({"profiles":[{"id":"p1","mcpServerIds":["self"],"connectorIds":["c1","c2"],"config":{"corpSecret":"secret","permission":"full"}},{"id":"p2"}],"connectors":[{"id":"c1"},{"id":"c2"}]});
        let scoped = scoped_workspace(workspace, &grant);
        assert_eq!(scoped["profiles"].as_array().unwrap().len(), 1);
        assert_eq!(scoped["profiles"][0]["connectorIds"], json!(["c1"]));
        assert_eq!(scoped["profiles"][0]["mcpServerIds"], json!([]));
        assert_eq!(scoped["profiles"][0]["config"]["permission"], "workspace");
        assert!(scoped["profiles"][0]["config"].get("corpSecret").is_none());
        assert_eq!(scoped["connectors"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn runtime_inspection_is_profile_scoped_and_never_returns_credentials_or_raw_errors() {
        let grant = grant();
        let workspace = scoped_workspace(
            json!({"profiles":[{"id":"p1"},{"id":"p2"}],"accounts":[{"id":"a1","profileId":"p1","channel":"weixin","name":"one","credentials":{"botToken":"secret"}},{"id":"a2","profileId":"p2","channel":"wecom","credentials":{"botSecret":"secret-two"}}],"connectors":[]}),
            &grant,
        );
        let status = json!({"bots":[{"accountId":"a1","profileId":"p1","channel":"weixin","state":"connected","activeJobs":2,"lastError":"sensitive error","credentials":{"botToken":"leak"}},{"accountId":"a2","profileId":"p2","channel":"wecom","state":"connected"}]});
        let projected = scoped_bot_status(&workspace, &status, None);
        assert_eq!(projected["bots"].as_array().unwrap().len(), 1);
        assert_eq!(projected["bots"][0]["activeJobs"], 2);
        assert_eq!(projected["bots"][0]["hasError"], true);
        assert!(
            !projected.to_string().contains("secret")
                && !projected.to_string().contains("sensitive")
                && !projected.to_string().contains("credentials")
        );
        assert!(scoped_diagnostic_filter(&workspace, &grant, &json!({"profileId":"p2"})).is_err());
        assert!(scoped_diagnostic_filter(
            &workspace,
            &grant,
            &json!({"profileId":"p1","accountId":"a2"})
        )
        .is_err());
        let filter = scoped_diagnostic_filter(
            &workspace,
            &grant,
            &json!({"profileId":"p1","accountId":"a1","channel":"weixin"}),
        )
        .unwrap();
        assert_eq!(filter.profile_id.as_deref(), Some("p1"));
        assert_eq!(filter.account_id.as_deref(), Some("a1"));
        assert!(TOOL_NAMES.contains(&"bots_status") && TOOL_NAMES.contains(&"diagnostics_query"));
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn current_user_pipe_accepts_inherited_client_and_json_frame() {
        let name = format!(r"\\.\pipe\ai-workbench-im-test-{}", random_hex());
        let mut server = pipe::create_named(&name, true).unwrap();
        assert!(pipe::create_named(&name, true).is_err());
        let mut client = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(&name)
            .unwrap();
        server.connect().await.unwrap();
        client
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":7}\n")
            .await
            .unwrap();
        let received = read_frame(&mut BufReader::new(&mut server))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&received).unwrap()["id"], 7);
        server
            .write_all(b"{\"id\":7,\"result\":{}}\n")
            .await
            .unwrap();
        let reply = read_frame(&mut BufReader::new(&mut client))
            .await
            .unwrap()
            .unwrap();
        assert!(serde_json::from_slice::<Value>(&reply)
            .unwrap()
            .get("result")
            .is_some());
    }
    #[test]
    fn document_search_rejects_directory_escape_and_reads_granted_docs() {
        let temp = std::env::temp_dir().join(format!("aw-im-doc-search-{}", random_hex()));
        std::fs::create_dir_all(temp.join("repo/docs")).unwrap();
        std::fs::create_dir_all(temp.join("outside")).unwrap();
        std::fs::write(temp.join("repo/docs/order.md"), "order entry point").unwrap();
        std::fs::write(temp.join("outside/secret.md"), "order private token").unwrap();
        let repo = temp.join("repo").to_string_lossy().into_owned();
        let result = doc_search(&repo, "docs", "order").unwrap();
        assert_eq!(result["hits"].as_array().unwrap().len(), 1);
        assert!(doc_search(&repo, "../outside", "order").is_err());
        assert!(doc_search(&repo, &temp.join("outside").to_string_lossy(), "order").is_err());
        let _ = std::fs::remove_dir_all(temp);
    }
    #[test]
    fn code_search_omits_env_and_git_internal_files() {
        let temp = std::env::temp_dir().join(format!("aw-im-code-search-{}", random_hex()));
        std::fs::create_dir_all(temp.join("src")).unwrap();
        std::fs::create_dir_all(temp.join(".git")).unwrap();
        std::fs::write(temp.join("src/app.rs"), "fn public_needle() {}").unwrap();
        std::fs::write(temp.join(".env"), "token=public_needle").unwrap();
        std::fs::write(temp.join(".git/config"), "public_needle").unwrap();
        let result = code_search(&temp.to_string_lossy(), "public_needle").unwrap();
        assert_eq!(result["hits"].as_array().unwrap().len(), 1);
        assert_eq!(result["hits"][0]["path"], "src/app.rs");
        let _ = std::fs::remove_dir_all(temp);
    }
    #[tokio::test]
    async fn framing_accepts_newline_json_and_rejects_oversized_frames() {
        let mut reader = BufReader::new(&b"{\"id\":1}\n"[..]);
        assert_eq!(
            read_frame(&mut reader).await.unwrap().unwrap(),
            b"{\"id\":1}\n"
        );
        assert!(read_frame(&mut reader).await.unwrap().is_none());
        let huge = vec![b'x'; FRAME_CAP + 1];
        assert!(read_frame(&mut BufReader::new(&huge[..])).await.is_err());
    }
}
