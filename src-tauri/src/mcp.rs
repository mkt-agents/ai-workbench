//! Minimal MCP (Model Context Protocol) client over stdio.
//!
//! Speaks newline-delimited JSON-RPC 2.0 to `cmd /c <command> <args>`. Sessions are
//! **pooled per server name** for the life of the process (idle timeout recycles them),
//! so a turn that calls the same server three times does not pay three cold starts.
//! A crashed server is dropped from the pool and the next call starts fresh.
//!
//! Also supports `resources/list` + `resources/read` (exposed as `list_mcp_resources` /
//! `read_mcp_resource`). No prompts / sampling / HTTP transport yet.
//!
//! Tools are exposed to the model as `mcp_<server>_<tool>`; the mapping back to
//! (server, tool) is a lookup in the list built for this turn, never a string split
//! (server names may contain `_`).

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// A server the user configured (settings → 天玑 → MCP 服务).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerSpec {
    pub name: String,
    pub command: String,
    /// Argument line as typed by the user; split by [`split_args`].
    #[serde(default)]
    pub args: String,
}

#[derive(Debug, Clone)]
pub(crate) struct McpTool {
    pub name: String,
    pub description: String,
    pub schema: Value,
    /// Server-declared read-only hint. It is advisory and is rechecked on
    /// every call by call_readonly_tool before the tool is executed.
    pub read_only: bool,
}

const INIT_TIMEOUT: Duration = Duration::from_secs(20);
const LIST_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_TOOLS: usize = 1000;
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const PROTOCOL_VERSION: &str = "2024-11-05";

struct Pooled {
    session: Session,
    last_used: Instant,
    /// Fingerprint of command+args so a settings edit invalidates the pool entry.
    fingerprint: String,
}

fn fingerprint(spec: &McpServerSpec) -> String {
    format!(
        "{}|{}\0{}",
        sanitize_name(&spec.name),
        spec.command.trim(),
        spec.args
    )
}

fn with_pool<R>(f: impl FnOnce(&mut HashMap<String, Pooled>) -> R) -> R {
    static POOL: Mutex<Option<HashMap<String, Pooled>>> = Mutex::new(None);
    let mut guard = POOL.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(HashMap::new());
    }
    let map = guard.as_mut().expect("pool just initialized");
    let now = Instant::now();
    map.retain(|_, p| {
        if now.duration_since(p.last_used) > IDLE_TIMEOUT {
            return false;
        }
        matches!(p.session.child.try_wait(), Ok(None))
    });
    f(map)
}

fn take_or_start(spec: &McpServerSpec) -> Result<Session, String> {
    let key = sanitize_name(&spec.name);
    if key.is_empty() {
        return Err("服务名无效".into());
    }
    let fp = fingerprint(spec);
    let existing = with_pool(|map| {
        if let Some(p) = map.remove(&key) {
            if p.fingerprint == fp {
                return Some(p.session);
            }
        }
        None
    });
    if let Some(session) = existing {
        return Ok(session);
    }
    let mut session = Session::start(spec)?;
    session.handshake()?;
    Ok(session)
}

fn put_back(spec: &McpServerSpec, session: Session) {
    let key = sanitize_name(&spec.name);
    if key.is_empty() {
        return;
    }
    let fp = fingerprint(spec);
    with_pool(|map| {
        map.insert(
            key,
            Pooled {
                session,
                last_used: Instant::now(),
                fingerprint: fp,
            },
        );
    });
}

/// `npx -y @modelcontextprotocol/server-filesystem "D:\my work"` → argv without quotes.
/// Backslash is literal on purpose (Windows paths are the common argument).
pub(crate) fn split_args(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
                has = true;
            }
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                has = true;
            }
            None if ch.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            None => cur.push(ch),
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Server name as it appears inside a tool name: lower-case, `[a-z0-9_]` only.
pub(crate) fn sanitize_name(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// The name the model sees.
pub(crate) fn full_name(server: &str, tool: &str) -> String {
    format!("mcp_{}_{}", sanitize_name(server), sanitize_name(tool))
}

/// One MCP tool, in the shape the chosen provider expects.
pub(crate) fn provider_spec(server: &str, tool: &McpTool, anthropic: bool) -> Value {
    let name = full_name(server, &tool.name);
    let description = if tool.description.trim().is_empty() {
        format!("MCP 工具 {}（来自 {}）", tool.name, sanitize_name(server))
    } else {
        format!(
            "{}（MCP: {}）",
            tool.description.trim(),
            sanitize_name(server)
        )
    };
    let schema = if tool.schema.is_object() {
        tool.schema.clone()
    } else {
        json!({ "type": "object" })
    };
    if anthropic {
        json!({ "name": name, "description": description, "input_schema": schema })
    } else {
        json!({ "type": "function", "function": { "name": name, "description": description, "parameters": schema } })
    }
}

/// A child process talking JSON-RPC over stdin/stdout.
struct Session {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next_id: u64,
    im_request: Option<String>,
}

impl Session {
    fn start(spec: &McpServerSpec) -> Result<Self, String> {
        if spec.command.trim().is_empty() {
            return Err("没有填启动命令".into());
        }
        let mut cmd = if crate::im_skill_runtime::is_bridge(spec) {
            Command::new(spec.command.trim())
        } else {
            let mut cmd = Command::new("cmd");
            cmd.arg("/c").arg(spec.command.trim());
            cmd
        };
        cmd.args(split_args(&spec.args))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| format!("启动失败: {e}"))?;
        let stdin = child.stdin.take().ok_or("拿不到标准输入")?;
        let stdout = child.stdout.take().ok_or("拿不到标准输出")?;
        let (tx, lines) = mpsc::channel();
        // 服务端会往 stdout 打印日志，非 JSON 行直接丢；通道关闭即进程结束
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
            next_id: 1,
            im_request: None,
        })
    }

    fn write(&mut self, msg: &Value) -> Result<(), String> {
        let mut text = msg.to_string();
        text.push('\n');
        self.stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("写入失败: {e}"))?;
        self.stdin.flush().map_err(|e| format!("写入失败: {e}"))
    }

    /// Send a request and wait for the response with the same id.
    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.check_im_cancelled()?;
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let deadline = Instant::now() + timeout;
        loop {
            self.check_im_cancelled()?;
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("{method} 超时（{}s）", timeout.as_secs()));
            }
            let wait = if self.im_request.is_some() { left.min(Duration::from_millis(200)) } else { left };
            let line = match self.lines.recv_timeout(wait) {
                Ok(line) => line,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(format!("{method}：MCP 服务已关闭连接")),
            };
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if msg.get("id").and_then(|v| v.as_u64()) == Some(id) && msg.get("method").is_none() {
                if let Some(err) = msg.get("error") {
                    let text = err
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("未知错误");
                    return Err(format!("{method} 失败: {text}"));
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
            // 服务端反向请求（sampling 等）：我们什么都不支持，明确拒绝，别让它干等
            if let (Some(method), Some(their_id)) =
                (msg.get("method").and_then(|v| v.as_str()), msg.get("id"))
            {
                let _ = self.write(&json!({
                    "jsonrpc": "2.0",
                    "id": their_id,
                    "error": { "code": -32601, "message": format!("{method} 不支持") }
                }));
            }
        }
    }

    fn check_im_cancelled(&self) -> Result<(), String> {
        if self.im_request.as_deref().is_some_and(crate::cancellation::is_cancelled) {
            return Err("本轮已取消".into());
        }
        Ok(())
    }

    fn handshake(&mut self) -> Result<(), String> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "ai-workbench", "version": env!("CARGO_PKG_VERSION") }
            }),
            INIT_TIMEOUT,
        )?;
        // 通知没有 id，也没有回复
        self.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The server's tool list. Blocking: call it from spawn_blocking.
pub(crate) fn list_tools(spec: &McpServerSpec) -> Result<Vec<McpTool>, String> {
    let mut session = take_or_start(spec)?;
    let result = session.request("tools/list", json!({}), LIST_TIMEOUT)?;
    let tools = parse_tools(&result)?;
    put_back(spec, session);
    Ok(tools)
}

/// IM turns use dedicated connections. A tool must still be present (and
/// read-only when required) on the connection that executes it.
pub(crate) fn im_tools(spec: &McpServerSpec, request_id: &str) -> Result<Vec<McpTool>, String> {
    let mut session = Session::start(spec)?;
    session.im_request = Some(request_id.to_owned());
    session.handshake()?;
    parse_tools(&list_document_tools(&mut session)?)
}

pub(crate) fn call_im_tool(
    spec: &McpServerSpec,
    tool: &str,
    args: &Value,
    read_only: bool,
    request_id: &str,
) -> Result<String, String> {
    let mut session = Session::start(spec)?;
    session.im_request = Some(request_id.to_owned());
    session.handshake()?;
    let listed = parse_tools(&list_document_tools(&mut session)?)?;
    if listed.iter().filter(|item| item.name == tool).count() != 1
        || !listed.iter().any(|item| item.name == tool && (!read_only || item.read_only))
    {
        return Err("MCP 工具已变更或不符合本轮权限".into());
    }
    if crate::cancellation::is_cancelled(request_id) {
        return Err("本轮已取消".into());
    }
    tool_result(session.request("tools/call", json!({"name":tool,"arguments":args}), CALL_TIMEOUT)?)
}

/// Resource authorizations are tied to this bound server and its current
/// resource directory. Never borrow a desktop pooled connection or blindly
/// pass a model-supplied URI to a server.
pub(crate) fn im_resource(
    spec: &McpServerSpec,
    uri: Option<&str>,
    request_id: &str,
) -> Result<String, String> {
    let mut session = Session::start(spec)?;
    session.im_request = Some(request_id.to_owned());
    session.handshake()?;
    let mut resources = Vec::new();
    let mut seen = HashSet::new();
    let mut params = json!({});
    let deadline = Instant::now() + LIST_TIMEOUT;
    loop {
        let page = session.request("resources/list", params, deadline.saturating_duration_since(Instant::now()))?;
        let batch = page["resources"].as_array().ok_or("MCP 资源列表格式无效")?;
        if resources.len() + batch.len() > MAX_TOOLS {
            return Err("MCP 资源数量超过上限".into());
        }
        resources.extend(batch.iter().cloned());
        if page["nextCursor"].is_null() {
            break;
        }
        let cursor = page["nextCursor"].as_str().filter(|cursor| !cursor.is_empty() && cursor.len() <= 2048).ok_or("MCP 资源分页无效")?;
        if seen.len() >= 100 || !seen.insert(cursor.to_owned()) {
            return Err("MCP 资源分页未结束".into());
        }
        params = json!({"cursor":cursor});
    }
    if let Some(uri) = uri {
        if !resources.iter().any(|entry| entry["uri"].as_str() == Some(uri)) {
            return Err("MCP 资源不在当前绑定服务的目录内".into());
        }
        let result = session.request("resources/read", json!({"uri":uri}), CALL_TIMEOUT)?;
        return format_resource_contents(&result);
    }
    Ok(format_resource_list(spec, &resources))
}

fn parse_tools(result: &Value) -> Result<Vec<McpTool>, String> {
    let list = result["tools"]
        .as_array()
        .ok_or("MCP tools/list 返回格式无效")?;
    if list.len() > MAX_TOOLS {
        return Err("MCP 工具数超过上限".into());
    }
    list.iter()
        .map(|tool| {
            let name = tool["name"]
                .as_str()
                .filter(|name| !name.is_empty() && name.len() <= 256)
                .ok_or("MCP 工具名称无效")?;
            Ok(McpTool {
                name: name.into(),
                description: tool["description"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(2000)
                    .collect(),
                schema: tool
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type":"object"})),
                read_only: tool["annotations"]["readOnlyHint"].as_bool() == Some(true),
            })
        })
        .collect()
}

fn list_document_tools(session: &mut Session) -> Result<Value, String> {
    let deadline = Instant::now() + LIST_TIMEOUT;
    let mut cursors = HashSet::new();
    let mut params = json!({});
    let mut tools = Vec::new();
    loop {
        let mut page = session.request(
            "tools/list",
            params,
            deadline.saturating_duration_since(Instant::now()),
        )?;
        let batch = page["tools"]
            .as_array_mut()
            .ok_or("MCP tools/list 返回格式无效")?;
        if tools.len() + batch.len() > MAX_TOOLS {
            return Err("MCP 工具数超过上限".into());
        }
        tools.append(batch);
        if page["nextCursor"].is_null() {
            return Ok(json!({"tools": tools}));
        }
        let cursor = page["nextCursor"]
            .as_str()
            .filter(|cursor| !cursor.is_empty())
            .ok_or("MCP 工具分页游标无效")?;
        if cursors.len() >= MAX_TOOLS || !cursors.insert(cursor.to_owned()) {
            return Err("MCP 工具分页未结束".into());
        }
        params = json!({"cursor": cursor});
    }
}

/// Explicit capability-center check: never populate the runtime pool.
pub(crate) fn probe_tools(spec: &McpServerSpec) -> Result<(Vec<McpTool>, Vec<String>), String> {
    let mut session = Session::start(spec)?;
    session.handshake()?;
    let result = list_document_tools(&mut session)?;
    let available = if document_server_allowed(spec) {
        readonly_tools(&result)?
            .into_iter()
            .map(|tool| tool.name)
            .collect()
    } else {
        Vec::new()
    };
    Ok((parse_tools(&result)?, available))
}

/// Document calls use a dedicated session. Recheck the exact tool on the same
/// connection as tools/call, including after reconnects or changes to the server.
fn readonly_tools(result: &Value) -> Result<Vec<McpTool>, String> {
    let tools = parse_tools(result)?;
    let mut counts = HashMap::new();
    for tool in &tools {
        *counts.entry(sanitize_name(&tool.name)).or_insert(0) += 1;
    }
    Ok(tools
        .into_iter()
        .zip(result["tools"].as_array().unwrap())
        .filter_map(|(tool, raw)| {
            let key = sanitize_name(&tool.name);
            let valid = !key.is_empty()
                && counts[&key] == 1
                && !tool.name.contains("__")
                && tool
                    .name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c));
            (valid && raw["annotations"]["readOnlyHint"].as_bool() == Some(true)).then_some(tool)
        })
        .collect())
}

pub(crate) fn document_server_allowed(spec: &McpServerSpec) -> bool {
    let name = sanitize_name(&spec.name);
    !name.is_empty()
        && !matches!(name.as_str(), "docgen_git" | "docgen_research")
        && !spec.args.contains("--docgen-readonly-mcp")
}

fn document_session(spec: &McpServerSpec) -> Result<Session, String> {
    if !document_server_allowed(spec) {
        return Err("MCP 服务名称无效或与文档内置服务冲突".into());
    }
    let mut session = Session::start(spec)?;
    session.handshake()?;
    Ok(session)
}

fn list_readonly(session: &mut Session) -> Result<Vec<McpTool>, String> {
    readonly_tools(&list_document_tools(session)?)
}

pub(crate) fn docgen_tools(spec: &McpServerSpec) -> Result<Vec<McpTool>, String> {
    if let Some(key) = crate::reverse_doc::research::key(spec) {
        let result = crate::reverse_doc::research::send(key, &json!({"method":"tools/list"}))?;
        return Ok(result["tools"]
            .as_array()
            .ok_or("项目工具不可用")?
            .iter()
            .map(|v| McpTool {
                name: v["name"].as_str().unwrap_or_default().into(),
                description: v["description"].as_str().unwrap_or_default().into(),
                schema: v["inputSchema"].clone(),
                read_only: v["annotations"]["readOnlyHint"].as_bool() == Some(true),
            })
            .collect());
    }
    list_readonly(&mut document_session(spec)?)
}

pub(crate) fn docgen_tool_names(spec: &McpServerSpec) -> Result<Vec<String>, String> {
    docgen_tools(spec).map(|tools| tools.into_iter().map(|tool| tool.name).collect())
}

fn readonly_call(session: &mut Session, tool: &str, args: &Value) -> Result<Value, String> {
    if !list_readonly(session)?.iter().any(|t| t.name == tool) {
        return Err("该工具未明确声明只读，文档任务已拒绝".into());
    }
    session.request(
        "tools/call",
        json!({ "name": tool, "arguments": args }),
        CALL_TIMEOUT,
    )
}

pub(crate) fn call_docgen_tool(
    spec: &McpServerSpec,
    tool: &str,
    args: &Value,
) -> Result<String, String> {
    if let Some(key) = crate::reverse_doc::research::key(spec) {
        return tool_result(crate::reverse_doc::research::send(
            key,
            &json!({
                "method":"tools/call", "params":{"name":tool,"arguments":args}
            }),
        )?);
    }
    tool_result(readonly_call(&mut document_session(spec)?, tool, args)?)
}

/// Call a server-declared read-only tool. The declaration is fetched again
/// on the same session immediately before the call so a stale tools/list
/// result cannot turn a mutable MCP method into a read-only one.
pub(crate) fn call_readonly_tool(
    spec: &McpServerSpec,
    tool: &str,
    args: &Value,
) -> Result<String, String> {
    let mut session = take_or_start(spec)?;
    let allowed = list_readonly(&mut session)?
        .iter()
        .any(|item| item.name == tool);
    if !allowed {
        return Err("该 MCP 工具未明确声明只读，当前 Codex 回合已拒绝".into());
    }
    let result = session.request(
        "tools/call",
        json!({ "name": tool, "arguments": args }),
        CALL_TIMEOUT,
    )?;
    put_back(spec, session);
    tool_result(result)
}

/// Call one tool; the text parts of the result are joined. Blocking.
pub(crate) fn call_tool(spec: &McpServerSpec, tool: &str, args: &Value) -> Result<String, String> {
    let mut session = take_or_start(spec)?;
    let result = session.request(
        "tools/call",
        json!({ "name": tool, "arguments": args }),
        CALL_TIMEOUT,
    )?;
    put_back(spec, session);
    tool_result(result)
}

fn tool_result(result: Value) -> Result<String, String> {
    let is_error = result
        .get("isError")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let text = result
        .get("content")
        .and_then(|v| v.as_array())
        .map(|parts| {
            parts
                .iter()
                .filter_map(|p| match p.get("type").and_then(|v| v.as_str()) {
                    Some("text") => p.get("text").and_then(|v| v.as_str()).map(str::to_string),
                    // 图片 / 资源：只留一句占位，工具结果是文本进上下文的
                    Some(other) => Some(format!("[{other} 内容已省略]")),
                    None => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(if is_error {
            format!("工具返回错误：{result}")
        } else {
            "（工具没有返回文本）".into()
        });
    }
    Ok(if is_error {
        format!("工具返回错误：{text}")
    } else {
        text
    })
}

/// Opaque, config-bound identifier. ACP arguments and logs must never contain
/// the upstream service's arguments (which may contain credentials).
pub(crate) fn docgen_key(spec: &McpServerSpec) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(spec).expect("string fields"))
    )
}

fn enabled_docgen_server(key: &str) -> Option<McpServerSpec> {
    use rusqlite::{Connection, OpenFlags};
    let path = crate::wecom_dsh::engine_dir()?
        .parent()?
        .join("ai-workbench.db");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let mut query = db
        .prepare("SELECT trim(name),trim(command),args FROM mcp_servers WHERE enabled=1")
        .ok()?;
    let rows = query
        .query_map([], |row| {
            Ok(McpServerSpec {
                name: row.get(0)?,
                command: row.get(1)?,
                args: row.get(2)?,
            })
        })
        .ok()?;
    let found = rows.flatten().find(|spec| docgen_key(spec) == key);
    found
}

/// Downstream sees only tools, and cannot forward arbitrary JSON-RPC methods.
fn bridge_request(key: &str, request: &Value) -> Result<Value, String> {
    match request["method"].as_str() {
        Some("initialize") => Ok(json!({
            "protocolVersion":PROTOCOL_VERSION, "capabilities":{"tools":{}},
            "serverInfo":{"name":"document-readonly", "version":env!("CARGO_PKG_VERSION")}
        })),
        Some("ping") => Ok(json!({})),
        Some("tools/list" | "tools/call") if key.starts_with("research.") => {
            crate::reverse_doc::research::send(key, request)
        }
        Some("tools/list") => {
            let tools = enabled_docgen_server(key)
                .and_then(|spec| docgen_tools(&spec).ok())
                .unwrap_or_default()
                .into_iter()
                .map(|tool| {
                    json!({
                        "name":tool.name, "description":tool.description, "inputSchema":tool.schema,
                        "annotations":{"readOnlyHint":true}
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({"tools":tools}))
        }
        Some("tools/call") => {
            let spec = enabled_docgen_server(key).ok_or("MCP 已失效")?;
            let tool = request["params"]["name"].as_str().ok_or("缺少工具名")?;
            readonly_call(
                &mut document_session(&spec)?,
                tool,
                &request["params"]["arguments"],
            )
        }
        _ => Err("文档任务未授权此方法".into()),
    }
}

pub fn run_docgen_stdio_bridge(key: &str) -> Result<(), String> {
    #[cfg(windows)]
    let (input, mut output) = {
        use std::os::windows::io::FromRawHandle;
        use windows::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
        // A GUI binary must use the handles inherited from the ACP launcher.
        let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) }.map_err(|_| "缺少标准输入")?;
        let output = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }.map_err(|_| "缺少标准输出")?;
        if input.is_invalid() || output.is_invalid() {
            return Err("缺少 MCP 管道".into());
        }
        unsafe {
            (
                std::fs::File::from_raw_handle(input.0),
                std::fs::File::from_raw_handle(output.0),
            )
        }
    };
    #[cfg(not(windows))]
    let (input, mut output) = (std::io::stdin(), std::io::stdout());
    for line in BufReader::new(input).lines().map_while(Result::ok) {
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(id) = request.get("id") else {
            continue;
        };
        let response = match bridge_request(key, &request) {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(_) => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"文档 MCP 不可用或未授权"}})
            }
        };
        writeln!(output, "{response}")
            .and_then(|_| output.flush())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// List resources exposed by one MCP server.
pub(crate) fn list_resources(spec: &McpServerSpec) -> Result<String, String> {
    let mut session = take_or_start(spec)?;
    let result = match session.request("resources/list", json!({}), LIST_TIMEOUT) {
        Ok(r) => r,
        Err(e) => return Err(e),
    };
    put_back(spec, session);
    let resources = result
        .get("resources")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(format_resource_list(spec, &resources))
}

fn format_resource_list(spec: &McpServerSpec, resources: &[Value]) -> String {
    if resources.is_empty() {
        return format!("MCP 服务 {} 没有暴露资源。", spec.name);
    }
    let mut lines = vec![format!("MCP 服务 {} 的资源：", spec.name)];
    for r in resources.iter().take(50) {
        let uri = r.get("uri").and_then(|v| v.as_str()).unwrap_or("");
        let name = r.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let desc = r.get("description").and_then(|v| v.as_str()).unwrap_or("");
        lines.push(format!("- {name}  {uri}  {desc}"));
    }
    lines.join("\n")
}

/// Read one MCP resource by URI.
pub(crate) fn read_resource(spec: &McpServerSpec, uri: &str) -> Result<String, String> {
    let uri = uri.trim();
    if uri.is_empty() {
        return Err("缺少 uri".into());
    }
    let mut session = take_or_start(spec)?;
    let result = match session.request("resources/read", json!({ "uri": uri }), CALL_TIMEOUT) {
        Ok(r) => r,
        Err(e) => return Err(e),
    };
    put_back(spec, session);
    format_resource_contents(&result)
}

fn format_resource_contents(result: &Value) -> Result<String, String> {
    let text = result
        .get("contents")
        .and_then(|v| v.as_array())
        .map(|parts| {
            parts
                .iter()
                .filter_map(|p| {
                    if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                        Some(t.to_string())
                    } else if p.get("blob").is_some() {
                        Some("[二进制资源已省略]".into())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    if text.trim().is_empty() {
        Ok("（资源没有返回文本）".into())
    } else {
        let capped: String = text.chars().take(12_000).collect();
        Ok(if text.chars().count() > 12_000 {
            format!("{capped}\n…（已截断）")
        } else {
            capped
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_are_split_with_quotes() {
        assert_eq!(split_args(""), Vec::<String>::new());
        assert_eq!(split_args("  -y   pkg "), vec!["-y", "pkg"]);
        assert_eq!(
            split_args(r#"-y "D:\my work" --x"#),
            vec!["-y", r"D:\my work", "--x"]
        );
        assert_eq!(split_args("'a b' c"), vec!["a b", "c"]);
        // 空引号也是参数（某些 server 需要空串）
        assert_eq!(split_args(r#""""#), vec![""]);
    }

    #[test]
    fn document_routes_accept_only_explicit_read_only_and_unambiguous_names() {
        let tools = readonly_tools(&json!({"tools":[
            {"name":"read", "annotations":{"readOnlyHint":true}},
            {"name":"save", "annotations":{"readOnlyHint":false}},
            {"name":"unknown"},
            {"name":"string", "annotations":{"readOnlyHint":"true"}},
            {"name":"query-one", "annotations":{"readOnlyHint":true}},
            {"name":"query_one"},
            {"name":"other__git_diff", "annotations":{"readOnlyHint":true}}
        ]}))
        .unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "read");
        assert!(bridge_request("invalid", &json!({"method":"resources/read"})).is_err());
    }

    #[test]
    fn names_are_sanitized_and_namespaced() {
        assert_eq!(sanitize_name("My Server"), "my_server");
        assert_eq!(sanitize_name("文件系统"), "");
        assert_eq!(sanitize_name("fs--svc"), "fs_svc");
        assert_eq!(
            full_name("My Server", "read_file"),
            "mcp_my_server_read_file"
        );
    }

    /// 真的跑一个最小 MCP server（node 写个假服务），验证握手 / 列工具 / 调用 / 忽略日志行。
    /// 没有 node 就跳过：这个测试的价值在协议帧，不在环境。
    #[test]
    fn talks_to_a_fake_stdio_server() {
        let node = std::process::Command::new("node").arg("-v").output();
        if node.map(|o| !o.status.success()).unwrap_or(true) {
            eprintln!("skip: node not found");
            return;
        }
        const SERVER: &str = r#"
const readline = require('readline');
console.log('log line that is not json');           // 必须被忽略
const rl = readline.createInterface({ input: process.stdin });
rl.on('line', (line) => {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  if (msg.method === 'initialize') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: {
      protocolVersion: '2024-11-05', capabilities: { tools: {} },
      serverInfo: { name: 'fake', version: '1.0.0' } } }));
  } else if (msg.method === 'tools/list') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { tools: [
      { name: 'echo', annotations: { readOnlyHint: true }, description: 'Echo the text', inputSchema: { type: 'object',
        properties: { text: { type: 'string' } }, required: ['text'] } } ] } }));
  } else if (msg.method === 'tools/call') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: {
      content: [{ type: 'text', text: 'echo: ' + msg.params.arguments.text }] } }));
  } else if (msg.id !== undefined) {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id,
      error: { code: -32601, message: 'no such method' } }));
  }
});
"#;
        let dir = std::env::temp_dir().join(format!("aw-mcp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake-server.js");
        std::fs::write(&script, SERVER).unwrap();
        let spec = McpServerSpec {
            name: "fake".into(),
            command: "node".into(),
            args: format!("\"{}\"", script.display()),
        };
        let tools = list_tools(&spec).expect("握手 + tools/list");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "echo");
        assert_eq!(
            tools[0].schema["properties"]["text"]["type"],
            json!("string")
        );
        let out = call_tool(&spec, "echo", &json!({ "text": "hi" })).expect("tools/call");
        assert_eq!(out, "echo: hi");
        assert_eq!(docgen_tool_names(&spec).unwrap(), vec!["echo"]);
        assert!(call_docgen_tool(&spec, "other", &json!({})).is_err());
        assert_eq!(
            call_docgen_tool(&spec, "echo", &json!({"text":"ok"})).unwrap(),
            "echo: ok"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capability_probe_lists_tools_without_calling_and_closes_its_process() {
        if Command::new("node").arg("-v").output().is_err() {
            return;
        }
        let directory =
            std::env::temp_dir().join(format!("aw-mcp-probe-{:x}", rand::random::<u128>()));
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("server.cjs");
        let events = directory.join("events.jsonl");
        std::fs::write(&script,r#"
const fs=require('fs');const readline=require('readline');
readline.createInterface({input:process.stdin}).on('line',line=>{
 const m=JSON.parse(line);fs.appendFileSync(process.argv[2],m.method+'\n');
 if(m.method==='initialize') console.log(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{protocolVersion:'2024-11-05',capabilities:{tools:{}},serverInfo:{name:'fixture',version:'1'}}}));
 if(m.method==='tools/list') console.log(JSON.stringify({jsonrpc:'2.0',id:m.id,result:m.params.cursor==='second'
   ? {tools:[{name:'read_only_fixture',annotations:{readOnlyHint:true}}, {name:'query_one'}, {name:'unspecified'}]}
   : {tools:[{name:'write_fixture',annotations:{readOnlyHint:false}}, {name:'query-one',annotations:{readOnlyHint:true}}],nextCursor:'second'} }));
 if(m.method==='tools/call') process.exit(79);
});
"#).unwrap();
        let spec = McpServerSpec {
            name: "capability-probe-fixture".into(),
            command: "node".into(),
            args: format!("\"{}\" \"{}\"", script.display(), events.display()),
        };
        let (tools, allowed) = probe_tools(&spec).unwrap();
        assert_eq!(tools.len(), 5);
        assert_eq!(allowed, ["read_only_fixture"]);
        assert_eq!(
            std::fs::read_to_string(&events).unwrap(),
            "initialize\nnotifications/initialized\ntools/list\ntools/list\n"
        );
        assert_eq!(docgen_tool_names(&spec).unwrap(), allowed);
        assert!(call_docgen_tool(&spec, "write_fixture", &json!({})).is_err());
        assert!(!std::fs::read_to_string(&events)
            .unwrap()
            .contains("tools/call"));
        // A pooled session would leave a child holding stdout open; the fresh
        // probe does not register one for a later unrelated model request.
        assert!(with_pool(
            |pool| !pool.contains_key("capability_probe_fixture")
        ));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn provider_specs_match_each_protocol() {
        let tool = McpTool {
            name: "read_file".into(),
            description: "Read a file".into(),
            schema: json!({ "type": "object", "properties": { "path": { "type": "string" } } }),
            read_only: true,
        };
        let openai = provider_spec("fs", &tool, false);
        assert_eq!(openai["type"], json!("function"));
        assert_eq!(openai["function"]["name"], json!("mcp_fs_read_file"));
        assert_eq!(
            openai["function"]["parameters"]["properties"]["path"]["type"],
            json!("string")
        );
        let anthropic = provider_spec("fs", &tool, true);
        assert_eq!(anthropic["name"], json!("mcp_fs_read_file"));
        assert_eq!(anthropic["input_schema"]["type"], json!("object"));
        // 没有 description 也要有话说；schema 不是对象时兜底成空对象
        let bare = McpTool {
            name: "ping".into(),
            description: "".into(),
            schema: json!(null),
            read_only: false,
        };
        let spec = provider_spec("fs", &bare, false);
        assert!(spec["function"]["description"]
            .as_str()
            .unwrap()
            .contains("ping"));
        assert_eq!(spec["function"]["parameters"]["type"], json!("object"));
    }
}
