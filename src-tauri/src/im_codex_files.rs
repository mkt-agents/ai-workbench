//! Scoped host tools for one isolated IM Codex turn.
use crate::agent_policy::{Gate, Permission};
use crate::wecom_sanitize::{is_sensitive_file_path, redact_credentials};
use crate::wecom_source_hints::{checked, handle_inside, linked};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};
use tauri::Manager;

const FILE_BYTES: usize = 512 * 1024;
const SEARCH_BYTES: usize = 8 * 1024 * 1024;
const ENTRIES: usize = 4_000;
const MAX_DEPTH: usize = 32;
const MAX_HITS: usize = 16;
const MAX_CALLS: usize = 32;
const LINE_CHARS: usize = 320;

#[derive(Clone, Copy)]
enum Kind {
    Code,
    Docs,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Code => "workspace",
            Self::Docs => "documents",
        }
    }

    fn accepts(self, path: &Path) -> bool {
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        const DOCS: &[&str] = &["md", "markdown", "mdx", "txt", "rst", "adoc", "html", "htm"];
        const SOURCE: &[&str] = &[
            "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "vue", "svelte", "java",
            "kt", "kts", "py", "go", "cs", "c", "cpp", "cc", "cxx", "h", "hpp", "rb", "php",
            "swift", "scala", "dart", "lua", "sql", "sh", "ps1", "css", "scss", "less", "html",
            "xml", "toml", "yaml", "yml", "json", "proto", "gradle",
        ];
        match self {
            Self::Docs => DOCS.contains(&ext.as_str()),
            Self::Code => {
                SOURCE.contains(&ext.as_str())
                    || matches!(
                        path.file_name().and_then(|v| v.to_str()),
                        Some("Makefile" | "Dockerfile" | "CMakeLists.txt")
                    )
            }
        }
    }
}

struct Hit {
    kind: Kind,
    relative: PathBuf,
    line: usize,
    digest: [u8; 32],
}

pub struct ReadTools {
    workspace: PathBuf,
    documents: Option<PathBuf>,
    hits: HashMap<String, Hit>,
    calls: usize,
    permission: Permission,
    mcp: Vec<McpBinding>,
    mcp_servers: Vec<crate::mcp::McpServerSpec>,
    unavailable_mcp: Vec<String>,
    request_id: String,
    owned_processes: HashSet<u32>,
    app: Option<tauri::AppHandle>,
    outbound: bool,
    web_allow: Vec<String>,
    web_tier: String,
    web_search_provider: String,
    web_search_key: String,
    skywalking_bound: bool,
    business_bound: bool,
    profile_scope: Option<(String, u64, u64)>,
    desktop_lease: Option<crate::agent_computer::DesktopLease>,
    desktop_seen: bool,
    plan_locked: bool,
    plan_required: bool,
    plan_steps: Vec<Value>,
    subagents: bool,
    subagent: bool,
    tasks: usize,
    model: String,
    effort: String,
    memories: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
}

pub(crate) struct McpBinding {
    pub full_name: String,
    pub server: crate::mcp::McpServerSpec,
    pub tool: String,
    pub description: String,
    pub schema: Value,
}

fn safe_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or("");
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name.contains([':', '\\', '/'])
        && !name.chars().any(char::is_control)
        && !is_sensitive_file_path(name)
        && !matches!(
            stem,
            "secret"
                | "secrets"
                | "password"
                | "passwords"
                | "tokens"
                | "credential"
                | "credentials"
                | "con"
                | "prn"
                | "aux"
                | "nul"
        )
        && !matches!(
            lower.as_str(),
            "auth.json"
                | "com.ai-workbench.app"
                | "system volume information"
                | "$recycle.bin"
                | "programdata"
        )
}

pub(crate) fn safe_components(path: &Path) -> bool {
    path.components().all(|part| match part {
        Component::Normal(name) => name.to_str().is_some_and(safe_name),
        Component::ParentDir => false,
        #[cfg(windows)]
        Component::Prefix(prefix) => matches!(
            prefix.kind(),
            std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
        ),
        _ => true,
    })
}

fn root(path: &Path) -> Result<PathBuf, String> {
    const ERROR: &str = "请选择存在且已授权的本机普通目录，系统目录、凭据目录和目录链接不可用";
    if !path.is_absolute() || !safe_components(path) {
        return Err(ERROR.into());
    }
    let canonical = path.canonicalize().map_err(|_| ERROR)?;
    if !canonical.is_dir()
        || !safe_components(&canonical)
        || checked(&canonical, path).as_ref() != Some(&canonical)
        || crate::agent_fs::Protected::from_env()
            .check(&canonical, true)
            .is_some()
    {
        return Err(ERROR.into());
    }
    Ok(canonical)
}

impl ReadTools {
    pub fn new(workspace: &str, doc_dir: &str) -> Result<Self, String> {
        let workspace = root(Path::new(workspace.trim()))?;
        let setting = doc_dir.trim();
        let doc = Path::new(if setting.is_empty() { "doc" } else { setting });
        if !safe_components(doc)
            || (!doc.is_absolute()
                && doc
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)))
        {
            return Err("文档目录路径无效".into());
        }
        let candidate = workspace.join(doc);
        let documents = match fs::symlink_metadata(&candidate) {
            Err(e)
                if (setting.is_empty() || setting == "doc")
                    && e.kind() == std::io::ErrorKind::NotFound =>
            {
                None
            }
            _ => {
                let canonical = root(&candidate)?;
                if !doc.is_absolute() && !canonical.starts_with(&workspace) {
                    return Err("相对文档目录超出工作区".into());
                }
                Some(canonical)
            }
        };
        Ok(Self::from_roots(workspace, documents))
    }

    fn from_roots(workspace: PathBuf, documents: Option<PathBuf>) -> Self {
        Self {
            workspace,
            documents,
            hits: HashMap::new(),
            calls: 0,
            permission: Permission::Read,
            mcp: Vec::new(),
            mcp_servers: Vec::new(),
            unavailable_mcp: Vec::new(),
            request_id: "im-codex".into(),
            owned_processes: HashSet::new(),
            app: None,
            outbound: false,
            web_allow: Vec::new(),
            web_tier: "off".into(),
            web_search_provider: String::new(),
            web_search_key: String::new(),
            skywalking_bound: false,
            business_bound: false,
            profile_scope: None,
            desktop_lease: None,
            desktop_seen: false,
            plan_locked: false,
            plan_required: false,
            plan_steps: Vec::new(),
            subagents: false,
            subagent: false,
            tasks: 0,
            model: String::new(),
            effort: String::new(),
            memories: None,
        }
    }

    pub fn with_permission(mut self, raw: &str) -> Self {
        self.permission = Permission::parse(raw);
        self
    }

    pub fn with_interaction_options(mut self, plan_first: bool, subagents: bool, model: &str, effort: &str, memories: std::sync::Arc<std::sync::Mutex<Vec<String>>>) -> Self {
        self.plan_required = plan_first && self.permission != Permission::Read;
        self.plan_locked = self.plan_required;
        self.subagents = subagents;
        self.model = model.to_owned();
        self.effort = effort.to_owned();
        self.memories = Some(memories);
        self
    }

    pub fn plan_for_approval(&self, args: &Value) -> Result<Value, String> {
        if !self.plan_locked || self.plan_steps.is_empty() {
            return Err("请先调用 update_plan 提供待审批的计划".into());
        }
        let summary = args["summary"].as_str().unwrap_or("");
        let plan = json!({"summary":summary,"steps":self.plan_steps});
        if plan.to_string().chars().count() > 1500 {
            return Err("计划过长，请缩短计划和摘要后再申请审批".into());
        }
        Ok(plan)
    }

    pub fn unlock_plan(&mut self) {
        self.plan_locked = false;
    }

    pub fn create_subtask(&mut self, args: &Value) -> Result<(Self, String, String, String, String), String> {
        if !self.subagents || self.tasks >= 2 {
            return Err("本轮只读子任务额度已用完".into());
        }
        let goal = args["goal"].as_str().filter(|s| !s.trim().is_empty() && s.len() <= 8192)
            .ok_or("子任务目标为空或过长")?;
        let path = args["path"].as_str().unwrap_or(".");
        let (_, cwd) = self.resolve_path(Kind::Code, path, "子任务目录")?;
        if !cwd.is_dir() {
            return Err("子任务目录无效".into());
        }
        let workspace_base = cwd.strip_prefix(&self.workspace)
            .map_err(|_| "子任务目录超出工作区")?;
        let workspace_base = if workspace_base.as_os_str().is_empty() {
            ".".to_owned()
        } else {
            display(workspace_base)
        };
        // A missing parent document root must remain missing even if the
        // selected child directory happens to contain its own doc folder.
        let documents = self.documents.as_deref().map(root).transpose()?;
        let mut child = Self::from_roots(root(&cwd)?, documents);
        child.request_id = self.request_id.clone();
        child.app = self.app.clone();
        child.profile_scope = self.profile_scope.clone();
        child.subagent = true;
        self.tasks += 1;
        Ok((child, goal.to_owned(), self.model.clone(), self.effort.clone(), workspace_base))
    }

    pub fn is_subagent(&self) -> bool { self.subagent }

    pub fn can_offer_desktop(&self) -> bool {
        self.permission == Permission::Full && self.app.is_some()
    }

    pub fn enable_desktop(&mut self) -> bool {
        if self.can_offer_desktop() {
            self.desktop_lease = crate::agent_computer::try_desktop_lease();
            if self.desktop_lease.is_some() {
                if let Some(app) = self.app.as_ref() {
                    crate::agent_computer::exclude_from_capture(app);
                }
            }
        }
        self.desktop_lease.is_some()
    }

    pub fn with_request_id(mut self, request_id: &str) -> Self {
        self.request_id = request_id.to_owned();
        self
    }

    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn with_app(mut self, app: tauri::AppHandle) -> Self {
        self.app = Some(app);
        self
    }

    pub fn with_outbound(mut self, enabled: bool) -> Self {
        self.outbound = enabled;
        self
    }

    pub fn with_web(mut self, allow: Vec<String>, tier: &str, provider: &str, key: &str) -> Self {
        self.web_allow = allow;
        self.web_tier = match tier.trim().to_ascii_lowercase().as_str() {
            "open" => "open",
            "allowlist" => "allowlist",
            _ => "off",
        }.into();
        self.web_search_provider = provider.trim().to_owned();
        self.web_search_key = key.to_owned();
        self
    }

    pub fn with_integrations(mut self, skywalking_bound: bool, business_bound: bool) -> Self {
        self.skywalking_bound = skywalking_bound;
        self.business_bound = business_bound;
        self
    }

    pub fn with_profile_scope(mut self, id: &str, revision: u64, binding: u64) -> Self {
        if !id.is_empty() {
            self.profile_scope = Some((id.to_owned(), revision, binding));
        }
        self
    }

    /// Check the authoritative saved resource/binding revisions immediately
    /// before dispatch. Capability-center edits commit before the asynchronous
    /// runtime refresh, so checking only the in-memory tool list is insufficient.
    pub async fn verify_current_scope(&self) -> Result<(), String> {
        let Some((profile, revision, binding)) = self.profile_scope.as_ref() else {
            return Ok(());
        };
        let app = self.app.as_ref().ok_or("当前回合没有 IM 配置上下文")?;
        let state = app.state::<crate::wecom_channel::WecomState>();
        let owner = state.approval_owners.lock().await.get(&self.request_id).cloned()
            .ok_or(crate::im_codex::SCOPE_CHANGED)?;
        let scope = crate::im_runtime::diagnostic_scope_for_bot(app, &owner.bot).await
            .ok_or(crate::im_codex::SCOPE_CHANGED)?;
        let db = app.state::<crate::DbState>();
        let conn = db.conn.lock().map_err(|_| "IM 配置读取失败")?;
        let workspace = crate::im_workspace::load(&conn)?.ok_or("IM 配置尚未初始化")?;
        if !saved_scope_current(&workspace, &scope, profile, *revision, *binding) {
            return Err(crate::im_codex::SCOPE_CHANGED.into());
        }
        Ok(())
    }

    pub(crate) fn prepare_mcp(
        mut self,
        servers: &[crate::mcp::McpServerSpec],
    ) -> Result<Self, String> {
        let mut bindings = Vec::new();
        for server in servers {
            if crate::cancellation::is_cancelled(&self.request_id) {
                return Err("本轮已取消".into());
            }
            let Ok(tools) = crate::mcp::im_tools(server, &self.request_id) else {
                self.unavailable_mcp.push(server.name.clone());
                continue;
            };
            self.mcp_servers.push(server.clone());
            for tool in tools.into_iter().filter(|tool| self.permission != Permission::Read || tool.read_only) {
                let full_name = crate::mcp::full_name(&server.name, &tool.name);
                if full_name.len() <= 64
                    && !bindings
                        .iter()
                        .any(|item: &McpBinding| item.full_name == full_name)
                {
                    bindings.push(McpBinding {
                        full_name,
                        server: server.clone(),
                        tool: tool.name,
                        description: tool.description,
                        schema: tool.schema,
                    });
                }
                if bindings.len() >= 256 {
                    break;
                }
            }
            if bindings.len() >= 256 {
                break;
            }
        }
        self.mcp = bindings;
        Ok(self)
    }

    pub fn unavailable_mcp(&self) -> &[String] {
        &self.unavailable_mcp
    }

    pub(crate) fn mcp_definitions(&self) -> Vec<Value> {
        self.mcp.iter().map(|binding| json!({
            "type": "function",
            "name": binding.full_name,
            "description": format!("{}（绑定的 MCP 服务 {}）", binding.description, binding.server.name),
            "inputSchema": binding.schema
        })).collect()
    }

    pub(crate) fn has_mcp_resources(&self) -> bool {
        !self.mcp_servers.is_empty()
    }

    pub fn allowed(&self, name: &str, args: &Value) -> bool {
        self.gate(name, args) == Gate::Allow
    }

    pub fn gate(&self, name: &str, args: &Value) -> Gate {
        if !args.is_object() || !self.tool_names().iter().any(|tool| tool == name) {
            return Gate::Deny;
        }
        let read_tools = matches!(name, "code_search" | "doc_search" | "read_snippet");
        if read_tools {
            return Gate::Allow;
        }
        if self.plan_locked && !crate::agent_tools::is_plan_phase_tool(name) {
            return Gate::Deny;
        }
        if name == "exit_plan_mode" {
            return if self.plan_locked { Gate::Ask } else { Gate::Deny };
        }
        if matches!(name, "task" | "remember") {
            return crate::agent_policy::tool_gate(self.permission, name, "");
        }
        if name == "list_mcp_resources" || name == "read_mcp_resource" {
            return crate::agent_policy::tool_gate(self.permission, "mcp_bound_resource", "");
        }
        if name == "ask_user" {
            return crate::agent_policy::tool_gate(self.permission, name, "");
        }
        if crate::agent_tools::is_computer(name) {
            return crate::agent_policy::tool_gate(self.permission, name, "");
        }
        if let Some(binding) = self.mcp.iter().find(|binding| binding.full_name == name) {
            if crate::im_skill_runtime::is_bridge(&binding.server) {
                return Gate::Allow;
            }
            return crate::agent_policy::tool_gate(self.permission, name, "");
        }
        if matches!(name, "update_plan" | "hosts" | "runtime" | "tunnel" | "clipboard_read" | "clipboard_write" | "kill_process" | "kill_port" | "launch_app" | "open_target") {
            return crate::agent_policy::tool_gate(self.permission, name, args["action"].as_str().unwrap_or(""));
        }
        if matches!(name, "web_fetch" | "web_search") {
            let configured = if name == "web_fetch" {
                self.web_tier == "open" || (self.web_tier == "allowlist" && !self.web_allow.is_empty())
            } else {
                !self.web_search_provider.trim().is_empty() && !self.web_search_key.trim().is_empty()
            };
            return if configured {
                crate::agent_policy::tool_gate(self.permission, name, "")
            } else {
                Gate::Deny
            };
        }
        if name == "skywalking_query" {
            return if self.app.is_some() && self.skywalking_bound {
                crate::agent_policy::tool_gate(self.permission, name, "")
            } else {
                Gate::Deny
            };
        }
        if matches!(name, "wecom_doc_list" | "wecom_doc_read" | "wecom_calendar_list" | "wecom_sheet_list" | "wecom_doc_create" | "wecom_calendar_create" | "wecom_sheet_create" | "wecom_sheet_add_row") {
            return if self.app.is_some() && self.business_bound {
                crate::agent_policy::tool_gate(self.permission, name, "")
            } else {
                Gate::Deny
            };
        }
        if matches!(name, "wecom_send_image" | "wecom_send_file") {
            return if self.app.is_some() && self.outbound {
                crate::agent_policy::tool_gate(self.permission, name, "")
            } else {
                Gate::Deny
            };
        }
        if name == "write_file" || name == "edit_file" {
            return crate::agent_policy::tool_gate(self.permission, name, "");
        }
        if matches!(name, "delete_path" | "move_path" | "start_process" | "stop_process") {
            let arg = args.get("command").and_then(Value::as_str).unwrap_or("");
            return crate::agent_policy::tool_gate(self.permission, name, arg);
        }
        if name == "process_output" {
            return crate::agent_policy::tool_gate(self.permission, name, "");
        }
        if name == "run_command" {
            let command = args.get("command").and_then(Value::as_str).unwrap_or("");
            if command.is_empty() || command.len() > 4096 || command.chars().any(char::is_control)
                || crate::agent::command_blocked(command)
            {
                return Gate::Deny;
            }
            if codex_command_is_readonly(command) {
                return Gate::Allow;
            }
            // A shell working directory is not a filesystem sandbox. Keep the
            // same permission mapping as the desktop Harness and enforce the
            // second boundary again in call_command after approval.
            return crate::agent_policy::tool_gate(self.permission, name, command);
        }
        if !matches!(
            name,
            "read_file"
                | "list_dir"
                | "find_files"
                | "grep"
                | "read_document"
                | "symbols"
                | "git_read"
                | "read_table"
                | "table_query"
                | "lsp"
                | "list_processes"
                | "find_port"
                | "process_output"
        ) {
            return Gate::Deny;
        }
        let arg = args.get("command").and_then(Value::as_str).unwrap_or("");
        crate::agent_policy::tool_gate(self.permission, name, arg)
    }

    pub fn approval_kind(&self, name: &str, args: &Value) -> String {
        if matches!(name, "list_mcp_resources" | "read_mcp_resource") {
            return format!("{name}:{}", args["server"].as_str().unwrap_or(""));
        }
        crate::agent_policy::action_kind(name, args["command"].as_str().or_else(|| args["action"].as_str()).unwrap_or(""))
    }

    pub fn scope(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(b"im-codex-read-v1\0");
        hash.update(self.workspace.as_os_str().as_encoded_bytes());
        hash.update([0]);
        if let Some(doc) = &self.documents {
            hash.update(doc.as_os_str().as_encoded_bytes());
        }
        format!("{:x}", hash.finalize())
    }

    fn directory(&self, kind: Kind) -> Result<&Path, String> {
        match kind {
            Kind::Code => Ok(&self.workspace),
            Kind::Docs => self
                .documents
                .as_deref()
                .ok_or_else(|| "当前方案的文档目录不存在".into()),
        }
    }

    pub fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.call_inner(name, args, false)
    }

    pub fn begin_external(&mut self, name: &str, args: &Value, approved: bool) -> Result<(), String> {
        if crate::cancellation::is_cancelled(&self.request_id) {
            return Err("本轮已取消".into());
        }
        if self.calls >= MAX_CALLS {
            return Err("已达本轮检索工具调用上限".into());
        }
        self.calls += 1;
        let gate = self.gate(name, args);
        if gate == Gate::Deny || (!approved && gate != Gate::Allow) {
            return Err("当前 Codex 回合未授权该工具".into());
        }
        Ok(())
    }

    pub fn is_external(&self, name: &str) -> bool {
        matches!(name, "web_fetch" | "web_search" | "skywalking_query" | "wecom_doc_list" | "wecom_doc_read" | "wecom_doc_create" | "wecom_calendar_list" | "wecom_calendar_create" | "wecom_sheet_list" | "wecom_sheet_create" | "wecom_sheet_add_row" | "wecom_send_image" | "wecom_send_file" | "hosts" | "runtime" | "tunnel" | "kill_port")
    }

    pub async fn call_external(&self, name: &str, args: &Value) -> Result<Value, String> {
        let app = self.app.as_ref().ok_or("当前回合没有可用的外部连接器")?;
        let text = match name {
            "hosts" => crate::agent_sys::hosts(args).await?,
            "runtime" => crate::agent_sys::runtime(args).await?,
            "tunnel" => crate::agent_sys::tunnel(app, args).await?,
            "kill_port" => crate::agent_sys::kill_port(args).await?,
            "web_fetch" => crate::agent_web::web_fetch_tier(
                args.get("url").and_then(Value::as_str).unwrap_or(""),
                &self.web_allow,
                self.web_tier == "open",
            ).await?,
            "web_search" => crate::agent_web::web_search(
                args.get("query").and_then(Value::as_str).unwrap_or(""),
                args.get("count").and_then(Value::as_u64).unwrap_or(5) as usize,
                &self.web_search_provider,
                &self.web_search_key,
            ).await?,
            "skywalking_query" => {
                let state = app.state::<crate::wecom_channel::WecomState>();
                let bot = state.resolve_bot_for_request(&self.request_id).await.ok_or("当前请求没有绑定企微机器人")?;
                let (addr, header) = bot.skywalking.lock().await.clone();
                let mut query_args = args.clone();
                if query_args.get("timezone_offset_minutes").is_none() {
                    if let Some(offset) = *bot.skywalking_timezone.lock().await {
                        query_args["timezone_offset_minutes"] = json!(offset);
                    }
                }
                crate::wecom_skywalking::run(&addr, &header, &query_args).await?
            }
            "wecom_send_image" | "wecom_send_file" => {
                let relative = args
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or("缺少 path 参数")?;
                let (root, resolved) = self.resolve_path(Kind::Code, relative, "附件")?;
                let limit = if name == "wecom_send_image" { 2 * 1024 * 1024 } else { 10 * 1024 * 1024 };
                let bytes = safe_file_bytes(root, &resolved, limit).ok_or("附件不可读、超出大小限制或路径不安全")?;
                let filename = resolved.file_name().and_then(|v| v.to_str()).ok_or("附件名称无效")?;
                crate::wecom_media::send_codex_attachment(app, filename, bytes, name == "wecom_send_image", &self.request_id).await?
            }
            value if value.starts_with("wecom_") => crate::wecom_biz::run(app.clone(), &self.request_id, value, args).await?,
            _ => return Err("未知的外部工具".into()),
        };
        let clean = redact_credentials(&text);
        let bounded: String = clean.chars().take(64 * 1024).collect();
        Ok(json!({"scope":"external","text":bounded,"truncated":clean.chars().count() > 64 * 1024}))
    }

    /// Execute a tool after the orchestrator has completed an IM approval.
    /// The deny gate is still enforced here, so a stale or forged approval
    /// cannot turn a denied tool into an executable one.
    pub fn call_approved(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.call_inner(name, args, true)
    }

    fn call_inner(&mut self, name: &str, args: &Value, approved: bool) -> Result<Value, String> {
        if crate::cancellation::is_cancelled(&self.request_id) {
            return Err("本轮已取消".into());
        }
        if self.calls >= MAX_CALLS {
            return Err("已达本轮检索工具调用上限".into());
        }
        self.calls += 1;
        // Keep the host boundary defensive. `answer_with_progress` checks the
        // same policy before dispatch, but direct callers and future bridges
        // must not be able to invoke a tool merely because its name is known.
        let gate = self.gate(name, args);
        if gate == Gate::Deny || (!approved && gate != Gate::Allow) {
            return Err("当前 Codex 回合未授权该工具".into());
        }
        if name == "list_mcp_resources" || name == "read_mcp_resource" {
            return self.call_mcp_resource(name, args);
        }
        if let Some(binding) = self.mcp.iter().find(|binding| binding.full_name == name) {
            let text = crate::mcp::call_im_tool(&binding.server, &binding.tool, args, self.permission == Permission::Read, &self.request_id)?;
            return Ok(
                json!({"scope":"mcp","server":binding.server.name,"tool":binding.tool,"text":text}),
            );
        }
        if name == "update_plan" {
            let steps = crate::agent::plan_steps(args);
            if steps.is_empty() {
                return Err("计划没有有效步骤".into());
            }
            if steps.iter().any(|step| step["title"].as_str().is_some_and(|title| title.chars().count() > 160)) {
                return Err("计划每个步骤最多 160 字".into());
            }
            let done = steps.iter().filter(|step| step["status"] == "done").count();
            crate::wecom_progress::hint(&self.request_id, &format!("计划进度 {done}/{}", steps.len()));
            self.plan_steps = steps.clone();
            return Ok(json!({"steps":steps}));
        }
        if name == "remember" {
            let text = args["text"].as_str().map(str::trim).filter(|text| !text.is_empty() && text.chars().count() <= 500)
                .ok_or("会话记忆需在 500 字以内")?;
            if crate::wecom_sanitize::redact_diagnostic(text) != text || text.contains("PRIVATE KEY-----") {
                return Err("会话记忆包含疑似敏感资料".into());
            }
            let mut memories = self.memories.as_ref().ok_or("当前会话没有记忆上下文")?.lock().map_err(|_| "会话记忆不可用")?;
            if !memories.iter().any(|item| item == text) {
                if memories.len() >= 4 { return Err("本轮会话记忆已满".into()); }
                memories.push(text.to_owned());
            }
            return Ok(json!({"text":"已加入本轮会话记忆，成功完成后随问答保存。"}));
        }
        if crate::agent_tools::is_computer(name) {
            use crate::agent_computer as pc;
            if self.desktop_lease.is_none() {
                return Err("当前回合没有桌面操作授权".into());
            }
            if pc::failsafe_tripped() {
                return Err(pc::FAILSAFE_MESSAGE.into());
            }
            if name == "screenshot" {
                let (text, png) = pc::screenshot()?;
                // RPC messages, including echoed tool results, must fit the
                // same 4 MiB frame limit as other inline images.
                if png.len() > 3_500_000 {
                    return Err("屏幕截图超过传输上限".into());
                }
                self.desktop_seen = true;
                return Ok(json!({"text":text,"desktopImage":png}));
            }
            if !self.desktop_seen {
                return Err("请先获取当前回合的屏幕截图".into());
            }
            let text = match name {
                "mouse" => pc::mouse(args)?,
                "keyboard" => pc::keyboard(args)?,
                "wait" => pc::wait(args)?,
                _ => return Err("未知的电脑操作".into()),
            };
            return Ok(json!({"text":text}));
        }
        if matches!(name, "clipboard_read" | "clipboard_write" | "kill_process" | "launch_app" | "open_target") {
            let text = match name {
                "clipboard_read" => crate::agent_sys::clipboard_read()?,
                "clipboard_write" => crate::agent_sys::clipboard_write(args)?,
                "kill_process" => crate::agent_sys::kill_process(args)?,
                "launch_app" => crate::agent::launch_named(args["name"].as_str().ok_or("缺少程序名称")?)?,
                _ => crate::agent_sys::open_target(&self.workspace_scope(), args)?,
            };
            return Ok(json!({"scope":"system","text":redact_credentials(&text)}));
        }
        if matches!(name, "write_file" | "edit_file") {
            return self.call_write(name, args);
        }
        if matches!(name, "delete_path" | "move_path") {
            return self.call_path_change(name, args);
        }
        if matches!(name, "start_process" | "process_output" | "stop_process") {
            return self.call_process(name, args);
        }
        if name == "run_command" {
            return self.call_command(args, approved);
        }
        // Preserve the original structured IM responses for the compact
        // profile tools. Harness-shaped requests use `pattern`, paging
        // options, or the richer inspection tools and go through the shared
        // Workbench implementation below.
        let compact = match name {
            "read_file" | "list_dir" | "read_document" => args
                .as_object()
                .is_some_and(|object| object.len() == 1 && object.contains_key("path")),
            "find_files" | "grep" => args
                .as_object()
                .is_some_and(|object| object.len() == 1 && object.contains_key("query")),
            _ => false,
        };
        if matches!(name, "lsp" | "list_processes" | "find_port") {
            return self.call_readonly_system(name, args);
        }
        let document_binary = name == "read_document" && args["path"].as_str().is_some_and(|path| {
            Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "pdf" | "docx" | "xlsx" | "xls"))
        });
        if (!compact || document_binary)
            && matches!(
                name,
                "read_file"
                    | "list_dir"
                    | "find_files"
                    | "grep"
                    | "read_document"
                    | "symbols"
                    | "git_read"
                    | "read_table"
                    | "table_query"
            )
        {
            return self.call_readonly_workbench(name, args);
        }
        let key = match name {
            "code_search" | "doc_search" | "grep" | "find_files" => "query",
            "read_snippet" => "hitId",
            "read_file" | "list_dir" | "read_document" => "path",
            _ => return Err("未知的只读工具".into()),
        };
        let arg = args
            .as_object()
            .filter(|v| v.len() == 1)
            .and_then(|v| v.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
            .ok_or("检索参数无效")?;
        match name {
            "code_search" => self.search(Kind::Code, arg),
            "doc_search" => self.search(Kind::Docs, arg),
            "grep" => self.search(Kind::Code, arg),
            "find_files" => self.find(arg),
            "read_file" => self.read_path(Kind::Code, arg),
            "read_document" => self.read_path(Kind::Docs, arg),
            "list_dir" => self.list_path(arg),
            _ => self.snippet(arg),
        }
    }

    fn workspace_scope(&self) -> crate::agent_fs::Scope {
        crate::agent_fs::Scope::new(Some(self.workspace.clone()), false).strict_im()
    }

    fn call_write(&self, name: &str, args: &Value) -> Result<Value, String> {
        let object = args.as_object().ok_or("文件工具参数必须是 JSON 对象")?;
        let path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| {
                !value.trim().is_empty()
                    && value.len() <= 4096
                    && !value.chars().any(char::is_control)
            })
            .ok_or("文件路径无效")?;
        if Path::new(path).is_absolute() || !safe_components(Path::new(path)) {
            return Err("文件路径必须位于授权工作区内".into());
        }
        let scope = self.workspace_scope();
        crate::agent::host_change_guard(&scope, name, args)?;
        let protected = crate::agent_fs::Protected::from_env();
        if let Ok(resolved) = scope.resolve(path) {
            if protected.check(&resolved, false).is_none() {
                crate::agent_undo::snapshot_before(&self.request_id, &resolved);
            }
        }
        let result = crate::agent_fs::write_or_edit(&scope, name, args, &protected)?;
        Ok(json!({"scope":"workspace","path":display(Path::new(path)),"text":result}))
    }

    fn call_path_change(&self, name: &str, args: &Value) -> Result<Value, String> {
        let scope = self.workspace_scope();
        let protected = crate::agent_fs::Protected::from_env();
        crate::agent::host_change_guard(&scope, name, args)?;
        let text = match name {
            "delete_path" => {
                let path = args.get("path").and_then(Value::as_str).ok_or("文件路径无效")?;
                let resolved = scope.resolve(path)?;
                if resolved.is_file() && protected.check(&resolved, true).is_none() {
                    crate::agent_undo::snapshot_before_delete(&self.request_id, &resolved);
                }
                crate::agent_fs::delete_path(&scope, args, &protected)?
            }
            "move_path" => {
                let from = args.get("from").and_then(Value::as_str).ok_or("源路径无效")?;
                let to = args.get("to").and_then(Value::as_str).ok_or("目标路径无效")?;
                let source = scope.resolve(from)?;
                let target = scope.resolve(to)?;
                crate::agent::host_change_guard(&scope, "write_file", &json!({"path":to}))?;
                if source.exists() && !target.exists() {
                    crate::agent_undo::snapshot_before_move(&self.request_id, &source, &target);
                }
                crate::agent_fs::move_path(&scope, args, &protected)?
            }
            _ => return Err("未知的文件变更工具".into()),
        };
        Ok(json!({"scope":"workspace","text":redact_credentials(&text)}))
    }

    fn call_process(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "start_process" => {
                let command = args.get("command").and_then(Value::as_str).unwrap_or("");
                if command.trim().is_empty() || command.len() > 4096 || command.chars().any(char::is_control) {
                    return Err("命令无效".into());
                }
                if crate::agent::command_blocked(command) {
                    return Err("这条命令被拒绝".into());
                }
                let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or(".");
                let (_, cwd) = self.resolve_path(Kind::Code, cwd, "命令工作目录")?;
                crate::agent::host_change_guard(&self.workspace_scope(), name, args)?;
                if let Some(reason) = crate::agent_fs::Protected::from_env().command_write_guard(command, &cwd) {
                    return Err(reason);
                }
                let (id, text) = crate::agent_proc::start_process_id(&cwd, args)?;
                self.owned_processes.insert(id);
                Ok(json!({"scope":"workspace","id":id,"text":redact_credentials(&text)}))
            }
            "process_output" => {
                let id = process_id(args)?;
                if !self.owned_processes.contains(&id) {
                    return Err("只能查看本轮由 Codex 启动的后台进程".into());
                }
                let text = crate::agent_proc::process_output(args)?;
                Ok(json!({"scope":"workspace","id":id,"text":redact_credentials(&text)}))
            }
            "stop_process" => {
                let id = process_id(args)?;
                if !self.owned_processes.contains(&id) {
                    return Err("只能停止本轮由 Codex 启动的后台进程".into());
                }
                let text = crate::agent_proc::stop_process(args)?;
                self.owned_processes.remove(&id);
                Ok(json!({"scope":"workspace","id":id,"text":redact_credentials(&text)}))
            }
            _ => Err("未知的进程工具".into()),
        }
    }

    fn call_command(&self, args: &Value, approved: bool) -> Result<Value, String> {
        let command = args
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| {
                !value.is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control)
            })
            .ok_or("命令无效")?;
        let cwd = args
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or(".")
            .trim();
        let (_root, cwd) = self.resolve_path(Kind::Code, cwd, "命令工作目录")?;
        if !cwd.is_dir() {
            return Err("命令工作目录不可用".into());
        }
        if (!codex_command_is_readonly(command) && !approved) || crate::agent::command_blocked(command) {
            return Err("这条命令被宿主安全规则拒绝".into());
        }
        // Approval only records the user's decision. It cannot bypass the
        // desktop Harness conflict and protected-path checks.
        let relative_cwd = cwd.strip_prefix(&self.workspace).map(display).unwrap_or_default();
        let command_args = json!({"command": command, "cwd": relative_cwd});
        let scope = self.workspace_scope();
        crate::agent::host_change_guard(&scope, "run_command", &command_args)?;
        if let Some(reason) = crate::agent_fs::Protected::from_env()
            .command_write_guard(command, &cwd)
        {
            return Err(reason);
        }
        if let Some((sub, flags)) = readonly_git_command(command) {
            let shown = if relative_cwd.is_empty() { ".".to_owned() } else { relative_cwd };
            let text = crate::agent_git::git_read(&scope, &json!({"sub":sub,"args":flags,"path":shown}))?;
            return Ok(json!({"scope":"workspace","cwd":shown,"exitCode":0,"text":text}));
        }
        let result = crate::agent_proc::run_command_result(&cwd, args, &self.request_id)?;
        let shown_cwd = cwd
            .strip_prefix(&self.workspace)
            .map(display)
            .unwrap_or_else(|_| display(&cwd));
        Ok(
            json!({"scope":"workspace","cwd":shown_cwd,"exitCode":result.exit_code,"text":crate::wecom_sanitize::redact_credentials(&result.text)}),
        )
    }

    fn call_mcp_resource(&self, name: &str, args: &Value) -> Result<Value, String> {
        let server_name = args
            .get("server")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let server = self
            .mcp_servers
            .iter()
            .find(|server| server.name.eq_ignore_ascii_case(server_name))
            .cloned()
            .ok_or_else(|| "本轮没有绑定该 MCP 服务".to_string())?;
        let text = if name == "list_mcp_resources" {
            crate::mcp::im_resource(&server, None, &self.request_id)?
        } else {
            let uri = args.get("uri").and_then(Value::as_str).unwrap_or("").trim();
            if uri.is_empty() || uri.len() > 2048 || uri.chars().any(char::is_control) {
                return Err("MCP 资源 URI 无效".into());
            }
            crate::mcp::im_resource(&server, Some(uri), &self.request_id)?
        };
        Ok(json!({"scope":"mcp","server":server.name,"text":text}))
    }

    pub(crate) fn attachment_key(&self, relative: &str) -> Result<String, String> {
        let (_, canonical) = self.resolve_path(Kind::Code, relative, "附件")?;
        Ok(canonical.to_string_lossy().to_lowercase())
    }

    fn resolve_path(
        &self,
        kind: Kind,
        relative: &str,
        noun: &str,
    ) -> Result<(&Path, PathBuf), String> {
        let path = Path::new(relative);
        if path.is_absolute() || !safe_components(path) {
            return Err(format!("{noun}路径无效"));
        }
        let root = self.directory(kind)?;
        let joined = root.join(path);
        let canonical = checked(root, &joined).ok_or_else(|| format!("{noun}不在授权目录内"))?;
        if !canonical.starts_with(root) || !safe_components(&canonical) || (canonical.is_file() && !safe_existing_file(root, &canonical)) {
            return Err(format!("{noun}不在授权目录内"));
        }
        Ok((root, canonical))
    }

    fn read_path(&self, kind: Kind, relative: &str) -> Result<Value, String> {
        let (root, _canonical) = self.resolve_path(kind, relative, "文件")?;
        let path = Path::new(relative);
        let mut remaining = FILE_BYTES;
        let text = read_text(root, path, &mut remaining).ok_or("文件不可读或已被保护")?;
        let lines = text
            .lines()
            .enumerate()
            .take(400)
            .map(|(i, line)| json!({"line": i + 1, "text": redact_credentials(line)}))
            .collect::<Vec<_>>();
        Ok(json!({"scope":kind.label(),"path":display(path),"lines":lines}))
    }

    fn list_path(&self, relative: &str) -> Result<Value, String> {
        let path = Path::new(relative);
        let (_root, dir) = self.resolve_path(Kind::Code, relative, "目录")?;
        if !dir.is_dir() {
            return Err("目录不可读".into());
        }
        let mut entries = Vec::new();
        for item in fs::read_dir(dir).map_err(|_| "目录不可读")? {
            let item = item.map_err(|_| "目录不可读")?;
            let name = item.file_name().to_string_lossy().to_string();
            if safe_name(&name) && self.workspace_scope().permits_existing(&item.path()) {
                entries.push(name);
            }
            if entries.len() >= 200 {
                break;
            }
        }
        entries.sort();
        Ok(json!({"scope":"workspace","path":display(path),"entries":entries}))
    }

    fn find(&self, query: &str) -> Result<Value, String> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Err("文件名查询不能为空".into());
        }
        let mut stack = vec![self.workspace.clone()];
        let mut matches = Vec::new();
        let mut visited = 0;
        let deadline = Instant::now() + Duration::from_secs(3);
        while let Some(dir) = stack.pop() {
            for item in fs::read_dir(&dir).map_err(|_| "目录不可读")? {
                visited += 1;
                if visited > ENTRIES || Instant::now() >= deadline || crate::cancellation::is_cancelled(&self.request_id) {
                    return Ok(json!({"scope":"workspace","matches":matches,"partial":true}));
                }
                let item = item.map_err(|_| "目录不可读")?;
                let path = item.path();
                let name = item.file_name().to_string_lossy().to_string();
                if !safe_name(&name) {
                    continue;
                }
                if checked(&self.workspace, &path).as_ref() != Some(&path) {
                    continue;
                }
                if item.file_type().map_err(|_| "目录不可读")?.is_dir() {
                    stack.push(path);
                } else if name.to_ascii_lowercase().contains(&needle) && safe_existing_file(&self.workspace, &path) {
                    if let Ok(relative) = path.strip_prefix(&self.workspace) {
                        matches.push(display(relative));
                    }
                }
                if matches.len() >= MAX_HITS {
                    break;
                }
            }
            if matches.len() >= MAX_HITS {
                break;
            }
        }
        Ok(json!({"scope":"workspace","matches":matches,"partial":matches.len() >= MAX_HITS}))
    }

    fn search(&mut self, kind: Kind, query: &str) -> Result<Value, String> {
        let root = self.directory(kind)?.to_owned();
        if checked(&root, &root).as_ref() != Some(&root) {
            return Err("授权目录已失效".into());
        }
        let pattern = regex::RegexBuilder::new(&regex::escape(query))
            .case_insensitive(true)
            .build()
            .map_err(|_| "检索词无效")?;
        let mut stack = vec![(root.clone(), 0)];
        let mut hits = Vec::new();
        let mut partial = false;
        let mut entries = 0;
        let mut bytes_left = SEARCH_BYTES;
        let stop = Instant::now() + Duration::from_secs(3);
        'scan: while let Some((dir, depth)) = stack.pop() {
            if checked(&root, &dir).as_ref() != Some(&dir) {
                partial = true;
                continue;
            }
            let Ok(children) = fs::read_dir(&dir) else {
                partial = true;
                continue;
            };
            for child in children {
                entries += 1;
                if entries > ENTRIES || bytes_left == 0 || Instant::now() >= stop {
                    partial = true;
                    break 'scan;
                }
                let Ok(child) = child else {
                    partial = true;
                    continue;
                };
                let path = child.path();
                let name = child.file_name();
                let Some(name) = name.to_str().filter(|s| safe_name(s)) else {
                    continue;
                };
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    partial = true;
                    continue;
                };
                if linked(&meta) {
                    continue;
                }
                if meta.is_dir() {
                    if matches!(
                        name.to_ascii_lowercase().as_str(),
                        "appdata" | "node_modules" | "dist" | "target" | "build" | "vendor"
                    ) {
                        continue;
                    }
                    if depth < MAX_DEPTH {
                        stack.push((path, depth + 1));
                    } else {
                        partial = true;
                    }
                    continue;
                }
                if !meta.is_file() || !kind.accepts(&path) {
                    continue;
                }
                let Ok(relative) = path.strip_prefix(&root) else {
                    continue;
                };
                if relative.as_os_str().len() > 512 {
                    partial = true;
                    continue;
                }
                let Some(text) = read_text(&root, relative, &mut bytes_left) else {
                    partial = true;
                    continue;
                };
                let mut digest = None;
                for (index, line) in text.lines().enumerate() {
                    if !pattern.is_match(line) {
                        continue;
                    }
                    let clean = redact_credentials(line);
                    let Some(found) = pattern.find(&clean) else {
                        continue;
                    };
                    let id = format!("{:032x}", rand::random::<u128>());
                    let line_no = index + 1;
                    self.hits.insert(
                        id.clone(),
                        Hit {
                            kind,
                            relative: relative.to_owned(),
                            line: line_no,
                            digest: *digest
                                .get_or_insert_with(|| Sha256::digest(text.as_bytes()).into()),
                        },
                    );
                    hits.push(json!({ "hitId":id, "path":display(relative), "line":line_no, "text":excerpt(&clean, found.start()) }));
                    if hits.len() == MAX_HITS {
                        partial = true;
                        break 'scan;
                    }
                }
            }
        }
        Ok(json!({ "scope":kind.label(), "hits":hits, "partial":partial }))
    }

    fn snippet(&self, id: &str) -> Result<Value, String> {
        let hit = self.hits.get(id).ok_or("请使用本轮检索返回的 hitId")?;
        let root = self.directory(hit.kind)?;
        let mut bytes_left = FILE_BYTES;
        let text = read_text(root, &hit.relative, &mut bytes_left)
            .ok_or("命中文件已不可用，请重新搜索")?;
        if <[u8; 32]>::from(Sha256::digest(text.as_bytes())) != hit.digest {
            return Err("命中文件已变更，请重新搜索".into());
        }
        let start = hit.line.saturating_sub(5);
        let lines: Vec<_> = text.lines().enumerate().skip(start).take(hit.line + 4 - start).map(|(index, line)| json!({"line":index + 1, "text":excerpt(&redact_credentials(line), 0)})).collect();
        Ok(
            json!({"scope":hit.kind.label(), "path":display(&hit.relative), "line":hit.line, "lines":lines}),
        )
    }

    /// Run the same read-only implementation as the desktop Harness, with
    /// the independent IM document and workspace authorization scopes.
    fn call_readonly_workbench(&self, name: &str, args: &Value) -> Result<Value, String> {
        validate_host_readonly_args(name, args)?;
        let (scope, label) = if name == "read_document" {
            let documents = self
                .documents
                .as_ref()
                .ok_or_else(|| "当前方案的文档目录不存在".to_string())?;
            (
                crate::agent_fs::Scope::new(Some(documents.clone()), false).strict_im(),
                "documents",
            )
        } else {
            (
                self.workspace_scope(),
                "workspace",
            )
        };
        let text = crate::agent::execute_readonly_host(&scope, &self.request_id, name, args, true)?;
        Ok(json!({"scope":label,"text":text}))
    }

    /// Read-only host capabilities that do not use a file search result.
    /// They remain behind this adapter so the Codex path cannot call desktop
    /// implementations without the per-turn allow-list and argument checks.
    fn call_readonly_system(&self, name: &str, args: &Value) -> Result<Value, String> {
        validate_host_readonly_args(name, args)?;
        match name {
            "lsp" => {
                let scope = self.workspace_scope();
                let text = crate::agent_lsp::lsp_query(&scope, args)?;
                Ok(json!({"scope":"workspace","text":redact_credentials(&text)}))
            }
            "list_processes" => {
                let text = crate::agent_sys::list_processes(args)?;
                Ok(json!({"scope":"system","text":redact_credentials(&text)}))
            }
            "find_port" => {
                let ports = port_numbers(args)?;
                let listeners = crate::port_commands::listener_pids(&ports);
                Ok(json!({"scope":"system","ports":ports,"listeners":listeners}))
            }
            _ => Err("未知的只读系统工具".into()),
        }
    }

    pub fn definitions(&self) -> Vec<Value> {
        let mut definitions = definitions_for_with_options(
            self.permission,
            self.web_tier == "open" || (self.web_tier == "allowlist" && !self.web_allow.is_empty()),
            !self.web_search_provider.trim().is_empty() && !self.web_search_key.trim().is_empty(),
            self.skywalking_bound && self.app.is_some(),
            self.business_bound && self.app.is_some(),
            self.app.is_some() && self.outbound,
        );
        if self.subagent {
            definitions.retain(|tool| matches!(tool["name"].as_str(), Some("code_search" | "doc_search" | "read_snippet" | "read_file" | "list_dir" | "find_files" | "grep" | "read_document" | "read_table" | "table_query" | "symbols" | "git_read")));
            return definitions;
        }
        if self.plan_required {
            definitions.push(json!({"type":"function","name":"exit_plan_mode","description":"After update_plan, ask the IM user to approve the plan. Changes and sensitive tools stay blocked until approval; normal per-tool authorization remains in force.","inputSchema":{"type":"object","properties":{"summary":{"type":"string"}},"additionalProperties":false}}));
        }
        if self.subagents {
            definitions.push(json!({"type":"function","name":"task","description":"Run a bounded independent read-only subtask within the authorized roots. It cannot change files, use integrations or start other subtasks. At most two per turn.","inputSchema":{"type":"object","properties":{"goal":{"type":"string"},"path":{"type":"string"}},"required":["goal"],"additionalProperties":false}}));
        }
        if self.memories.is_some() && self.permission != Permission::Read {
            definitions.push(json!({"type":"function","name":"remember","description":"Remember a short non-sensitive user preference or verified fact within this IM session and authorization scope only. It is saved with the successful turn.","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false}}));
        }
        if self.app.is_some() {
            if self.permission == Permission::Read {
                for (name, actions) in [("hosts", vec!["read"]), ("tunnel", vec!["status"]), ("runtime", vec!["list", "active"])] {
                    if let Some(spec) = crate::agent::tool_specs().as_array().and_then(|items| items.iter().find(|item| item["name"] == name)) {
                        let mut schema = spec["parameters"].clone();
                        schema["properties"]["action"] = json!({"type":"string","enum":actions});
                        schema["additionalProperties"] = Value::Bool(false);
                        definitions.push(json!({"type":"function","name":name,"description":"Read-only system status; changes are not authorized in this tier.","inputSchema":schema}));
                    }
                }
            }
            definitions.push(json!({
                "type":"function",
                "name":"ask_user",
                "description":"Ask the current IM user a non-sensitive clarifying question, wait for a reply or cancellation. Never ask for credentials or secrets.",
                "inputSchema":{"type":"object","properties":{"question":{"type":"string"},"options":{"type":"array","items":{"type":"string"},"maxItems":6}},"required":["question"],"additionalProperties":false}
            }));
        }
        if self.permission == Permission::Full && self.desktop_lease.is_some() {
            let specs = crate::agent::tool_specs();
            for spec in specs.as_array().into_iter().flatten() {
                if spec["name"].as_str().is_some_and(crate::agent_tools::is_computer) {
                    let mut schema = spec["parameters"].clone();
                    schema["additionalProperties"] = Value::Bool(false);
                    definitions.push(json!({"type":"function","name":spec["name"],"description":spec["description"],"inputSchema":schema}));
                }
            }
        }
        definitions
    }

    pub fn tool_names(&self) -> Vec<String> {
        let mut names = self
            .definitions()
            .into_iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        names.extend(self.mcp.iter().map(|binding| binding.full_name.clone()));
        if self.has_mcp_resources() {
            names.extend([
                "list_mcp_resources".to_owned(),
                "read_mcp_resource".to_owned(),
            ]);
        }
        names
    }
}

fn saved_scope_current(workspace: &Value, scope: &Value, profile: &str, revision: u64, binding: u64) -> bool {
    if scope["profileId"] != profile || !workspace["profiles"].as_array().is_some_and(|profiles| {
        profiles.iter().any(|item| item["id"] == profile && item["revision"].as_u64() == Some(revision) && item["config"]["engine"] == "codex")
    }) {
        return false;
    }
    // Locally delegated tasks have no persisted BOT account but still consume
    // a saved profile. IM accounts also have an independently versioned binding.
    scope["channel"] == "local" || workspace["accounts"].as_array().is_some_and(|accounts| {
        accounts.iter().any(|account| account["id"] == scope["accountId"]
            && account["profileId"] == profile && account["enabled"] == true
            && account["bindingRevision"].as_u64().unwrap_or(0) == binding)
    })
}

impl Drop for ReadTools {
    fn drop(&mut self) {
        // Background processes belong to this isolated IM turn. Stopping them
        // here prevents cancellation, timeout, or CLI exit from leaving a
        // watcher running after its approval scope has disappeared.
        for id in self.owned_processes.drain() {
            let _ = crate::agent_proc::stop_process(&json!({"id": id}));
        }
    }
}

/// IM Codex intentionally exposes a narrower command surface than the desktop
/// Harness. The shared parser rejects shell composition and unknown commands.
/// This guard also keeps network-capable Git queries out of the IM channel.
fn readonly_git_command(command: &str) -> Option<(&str, &str)> {
    let rest = command.trim().strip_prefix("git ")?.trim_start();
    let (sub, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    crate::agent_git::safe_read_command(sub, args).then_some((sub, args))
}

fn codex_command_is_readonly(command: &str) -> bool {
    readonly_git_command(command).is_some()
}

fn validate_host_readonly_args(name: &str, args: &Value) -> Result<(), String> {
    let object = args.as_object().ok_or("只读工具参数必须是 JSON 对象")?;
    let text = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| {
                !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
            })
            .ok_or_else(|| format!("缺少或无效的 {key} 参数"))
    };
    match name {
        "symbols" => {
            text("query")?;
        }
        "git_read" => {
            text("sub")?;
        }
        "read_table" => {
            text("path")?;
        }
        "table_query" => {
            text("path")?;
            text("sql")?;
        }
        "lsp" => {
            text("action")?;
            text("path")?;
        }
        "list_processes" => {
            if let Some(value) = object.get("name") {
                let name = value
                    .as_str()
                    .ok_or_else(|| "name 参数必须是文本".to_string())?;
                if name.len() > 256 || name.chars().any(char::is_control) {
                    return Err("name 参数无效".into());
                }
            }
        }
        "find_port" => {
            let _ = port_numbers(args)?;
        }
        _ => {}
    }
    Ok(())
}

fn process_id(args: &Value) -> Result<u32, String> {
    args.get("id")
        .and_then(|value| value.as_u64().or_else(|| value.as_str().and_then(|s| s.trim().trim_start_matches('#').parse().ok())))
        .filter(|id| *id <= u32::MAX as u64)
        .map(|id| id as u32)
        .ok_or_else(|| "缺少或无效的进程编号 id".into())
}

fn port_numbers(args: &Value) -> Result<Vec<u16>, String> {
    let value = args
        .as_object()
        .and_then(|object| object.get("port"))
        .ok_or_else(|| "缺少或无效的 port 参数".to_string())?;
    let values: Vec<u64> = match value {
        Value::Array(items) => items
            .iter()
            .map(|item| {
                item.as_u64()
                    .or_else(|| item.as_str().and_then(|s| s.trim().parse().ok()))
                    .ok_or_else(|| "port 参数必须是 1 到 65535 的数字".to_string())
            })
            .collect::<Result<_, _>>()?,
        _ => vec![value
            .as_u64()
            .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
            .ok_or_else(|| "port 参数必须是 1 到 65535 的数字".to_string())?],
    };
    if values.is_empty()
        || values.len() > 16
        || values.iter().any(|port| !(1..=65535).contains(port))
    {
        return Err("port 参数必须包含 1 到 65535 的端口，最多 16 个".into());
    }
    Ok(values.into_iter().map(|port| port as u16).collect())
}

fn display(relative: &Path) -> String {
    relative.to_string_lossy().replace('\\', "/")
}

fn excerpt(text: &str, match_start: usize) -> String {
    let start = text[..match_start]
        .char_indices()
        .rev()
        .nth(31)
        .map_or(0, |(i, _)| i);
    text[start..].chars().take(LINE_CHARS).collect()
}

// Multiple hard links would allow a second name outside the authorized directory.
fn single_link(file: &File) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.is_ok()
            && info.nNumberOfLinks == 1
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        file.metadata().is_ok_and(|m| m.nlink() == 1)
    }
}

pub(crate) fn safe_existing_file(root: &Path, path: &Path) -> bool {
    if !safe_components(path) || checked(root, path).as_deref() != Some(path) {
        return false;
    }
    File::open(path).is_ok_and(|file| {
        file.metadata().is_ok_and(|meta| meta.is_file() && !linked(&meta))
            && single_link(&file) && handle_inside(&file, root, path)
    })
}

fn read_text(root: &Path, relative: &Path, bytes_left: &mut usize) -> Option<String> {
    if relative.is_absolute() || !safe_components(relative) {
        return None;
    }
    let path = root.join(relative);
    let canonical = checked(root, &path)?;
    if canonical != path || !safe_components(&canonical) {
        return None;
    }
    let cap = FILE_BYTES.min(*bytes_left);
    let raw = safe_file_bytes(root, &canonical, cap)?;
    *bytes_left = bytes_left.saturating_sub(raw.len());
    if raw.contains(&0) {
        return None;
    }
    let text = String::from_utf8(raw).ok()?;
    (!text.contains("PRIVATE KEY-----")).then_some(text)
}

pub(crate) fn safe_file_bytes(root: &Path, canonical: &Path, cap: usize) -> Option<Vec<u8>> {
    if !safe_components(canonical) || checked(root, canonical).as_deref() != Some(canonical) {
        return None;
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .share_mode(FILE_SHARE_READ.0);
    }
    let file = options.open(&canonical).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || linked(&meta)
        || meta.len() > cap as u64
        || !single_link(&file)
        || !handle_inside(&file, root, canonical)
    {
        return None;
    }
    let mut raw = Vec::new();
    let read = (&file).take((cap + 1) as u64).read_to_end(&mut raw);
    if read.is_err()
        || raw.len() > cap
        || !handle_inside(&file, root, canonical)
    {
        return None;
    }
    Some(raw)
}

pub fn definitions() -> Vec<Value> {
    definitions_for(Permission::Read)
}

pub fn definitions_for(permission: Permission) -> Vec<Value> {
    definitions_for_with_options(permission, false, false, false, false, false)
}

fn definitions_for_with_options(
    permission: Permission,
    web_fetch: bool,
    web_search: bool,
    skywalking: bool,
    business: bool,
    outbound: bool,
) -> Vec<Value> {
    let mut definitions: Vec<Value> = [
        ("code_search", "Search UTF-8 source in the profile workspace for a literal string. Returns relative paths, line numbers and hit IDs. A partial result may omit matches.", "query"),
        ("doc_search", "Search UTF-8 Markdown, text, AsciiDoc, reStructuredText and HTML in the profile document directory. Returns relative paths, line numbers and hit IDs. A partial result may omit matches.", "query"),
        ("read_snippet", "Read up to four lines on either side of a search hit from this turn. Cite scope, relative path and line numbers in answers.", "hitId"),
    ].into_iter().map(|(name, description, key)| json!({"type":"function", "name":name, "description":description, "inputSchema":{"type":"object", "properties":{(key):{"type":"string","minLength":1,"maxLength":256}}, "additionalProperties":false, "required":[key]}})).collect();

    // Keep the IM adapter on the same read-only implementations as Harness.
    // The schemas are copied from the single source of truth so options such as
    // read_file.offset, grep.context and find_files.path are not silently lost.
    for name in [
        "read_file",
        "list_dir",
        "find_files",
        "grep",
        "read_document",
        "symbols",
        "git_read",
        "read_table",
        "table_query",
        "lsp",
        "list_processes",
        "find_port",
        "update_plan",
    ] {
        if let Some(spec) = crate::agent::tool_specs()
            .as_array()
            .and_then(|items| items.iter().find(|item| item["name"] == name))
        {
            let mut schema = spec["parameters"].clone();
            if let Some(object) = schema.as_object_mut() {
                object.insert("additionalProperties".into(), Value::Bool(false));
            }
            definitions.push(json!({
                "type": "function",
                "name": name,
                "description": spec["description"],
                "inputSchema": schema
            }));
        }
    }
    if !matches!(permission, Permission::Read) {
        for name in ["write_file", "edit_file", "delete_path", "move_path", "start_process", "process_output", "stop_process"] {
            if let Some(spec) = crate::agent::tool_specs()
                .as_array()
                .and_then(|items| items.iter().find(|item| item["name"] == name))
            {
                let mut schema = spec["parameters"].clone();
                if let Some(object) = schema.as_object_mut() {
                    object.insert("additionalProperties".into(), Value::Bool(false));
                }
                definitions.push(json!({
                    "type": "function",
                    "name": name,
                    "description": spec["description"],
                    "inputSchema": schema
                }));
            }
        }
    }
    // Commands are exposed for every profile. Read-only commands run directly.
    // Editing and review profiles also expose ordinary commands, which remain
    // behind the per-call IM approval bridge.
    if let Some(spec) = crate::agent::tool_specs()
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == "run_command"))
    {
        let mut definition = json!({
            "type": "function",
            "name": "run_command",
            "description": match permission {
                Permission::Read => "运行白名单内的只读 Git 检查，参数按 git_read 规则校验。",
                Permission::Workspace => "在授权工作区运行命令。只读检查直接执行，其它命令须经当前 IM 用户批准。危险命令始终拒绝。",
                Permission::Review => "在授权工作区运行命令。只读检查直接执行，其它命令须经当前 IM 用户和审查流程批准。危险命令始终拒绝。",
                Permission::Full => "在授权工作区启动命令，完全权限允许访问本机。危险命令始终拒绝。",
            },
            "inputSchema": spec["parameters"]
        });
        if let Some(schema) = definition["inputSchema"].as_object_mut() {
            schema.insert("additionalProperties".into(), Value::Bool(false));
        }
        definitions.push(definition);
    }
    let add_spec = |definitions: &mut Vec<Value>, name: &str| {
        if let Some(spec) = crate::agent::tool_specs()
            .as_array()
            .and_then(|items| items.iter().find(|item| item["name"] == name))
        {
            let mut schema = spec["parameters"].clone();
            if let Some(object) = schema.as_object_mut() {
                object.insert("additionalProperties".into(), Value::Bool(false));
            }
            definitions.push(json!({"type":"function","name":name,"description":spec["description"],"inputSchema":schema}));
        }
    };
    if web_fetch {
        add_spec(&mut definitions, "web_fetch");
    }
    if web_search {
        add_spec(&mut definitions, "web_search");
    }
    if skywalking {
        add_spec(&mut definitions, "skywalking_query");
    }
    if business {
        for name in ["wecom_doc_list", "wecom_doc_read", "wecom_calendar_list", "wecom_sheet_list"] {
            add_spec(&mut definitions, name);
        }
        if permission != Permission::Read {
            for name in ["wecom_doc_create", "wecom_calendar_create", "wecom_sheet_create", "wecom_sheet_add_row"] {
                add_spec(&mut definitions, name);
            }
        }
    }
    if outbound {
        add_spec(&mut definitions, "wecom_send_image");
        add_spec(&mut definitions, "wecom_send_file");
    }
    // System tools need the live Workbench application. Read operations on
    // grouped tools remain available in read mode, with a per-action gate.
    if permission != Permission::Read {
        for name in ["clipboard_read", "clipboard_write", "kill_process", "kill_port", "hosts", "tunnel", "runtime", "launch_app", "open_target"] {
            add_spec(&mut definitions, name);
        }
    }
    definitions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_authority_rejects_stale_profile_account_and_binding() {
        let mut saved = json!({
            "profiles":[{"id":"profile","revision":4,"config":{"engine":"codex"}}],
            "accounts":[{"id":"account","profileId":"profile","enabled":true,"bindingRevision":7}]
        });
        let scope = json!({"channel":"wecom","accountId":"account","profileId":"profile"});
        assert!(saved_scope_current(&saved,&scope,"profile",4,7));
        assert!(!saved_scope_current(&saved,&scope,"profile",3,7));
        assert!(!saved_scope_current(&saved,&scope,"profile",4,6));
        saved["accounts"][0]["enabled"] = false.into();
        assert!(!saved_scope_current(&saved,&scope,"profile",4,7));
        saved["accounts"][0]["enabled"] = true.into();
        saved["accounts"][0]["profileId"] = "other".into();
        assert!(!saved_scope_current(&saved,&scope,"profile",4,7));
        let local = json!({"channel":"local","profileId":"profile"});
        assert!(saved_scope_current(&saved,&local,"profile",4,0));
        saved["profiles"][0]["config"]["engine"] = "dsh".into();
        assert!(!saved_scope_current(&saved,&local,"profile",4,0));
    }

    #[test]
    fn plan_lock_and_subtask_cannot_inherit_mutating_authority() {
        let repo = Fixture::new();
        let notes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut tools = ReadTools::new(repo.name(), "").unwrap()
            .with_permission("workspace")
            .with_interaction_options(true, true, "fixture", "high", notes.clone());
        let write = json!({"path":"new.txt","content":"test"});
        assert_eq!(tools.gate("write_file", &write), Gate::Deny);
        assert!(tools.call_approved("write_file", &write).is_err());
        assert!(tools.plan_for_approval(&json!({})).is_err());
        tools.call("update_plan", &json!({"steps":[{"title":"Inspect fixture","status":"pending"}]})).unwrap();
        assert_eq!(tools.gate("exit_plan_mode", &json!({})), Gate::Ask);
        assert!(tools.plan_for_approval(&json!({"summary":"Inspect fixture"})).is_ok());
        assert!(tools.create_subtask(&json!({"goal":"Find test","path":"../outside"})).is_err());
        let (child, _, model, effort, base) = tools.create_subtask(&json!({"goal":"Find test"})).unwrap();
        assert_eq!((model.as_str(), effort.as_str()), ("fixture", "high"));
        assert_eq!(base, ".");
        assert_eq!(child.gate("write_file", &write), Gate::Deny);
        for name in ["task", "remember", "ask_user", "run_command", "screenshot"] {
            assert!(!child.tool_names().iter().any(|tool| tool == name));
        }
        tools.unlock_plan();
        assert_eq!(tools.gate("write_file", &write), Gate::Allow);
        assert_eq!(tools.gate("exit_plan_mode", &json!({})), Gate::Deny);
        assert!(tools.call("remember", &json!({"text":"Use concise examples"})).is_err());
        tools.call_approved("remember", &json!({"text":"Use concise examples"})).unwrap();
        assert_eq!(*notes.lock().unwrap(), vec!["Use concise examples"]);
        assert!(tools.call_approved("remember", &json!({"text":"token=fixture-secret-value"})).is_err());
    }

    #[test]
    fn nested_subtask_preserves_document_scope_and_reports_workspace_base() {
        let repo = Fixture::new();
        let docs = Fixture::new();
        repo.put("src/doc/child.md", "child document");
        repo.put("src/modules/example.rs", "fn example() {}\n");
        docs.put("guide.md", "parent documents");

        for (configured_doc, has_docs) in [("", false), (docs.name(), true)] {
            let mut tools = ReadTools::new(repo.name(), configured_doc).unwrap();
            tools.subagents = true;
            let (mut child, _, _, _, base) = tools.create_subtask(&json!({
                "goal":"Find example",
                "path":"src"
            })).unwrap();
            assert_eq!(base, "src");
            assert_eq!(child.documents.as_ref(), tools.documents.as_ref());
            let result = child.call("code_search", &json!({"query":"example"})).unwrap();
            assert_eq!(result["hits"][0]["path"], "modules/example.rs");
            assert_eq!(child.call("doc_search", &json!({"query":"parent documents"})).is_ok(), has_docs);
        }
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("aw-codex-read-{:032x}", rand::random::<u128>()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn name(&self) -> &str {
            self.0.to_str().unwrap()
        }
        fn put(&self, path: &str, content: impl AsRef<[u8]>) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn independent_roots_provide_relative_citable_evidence() {
        let (repo, docs, other) = (Fixture::new(), Fixture::new(), Fixture::new());
        repo.put("src/order.rs", "// code context\nfn lookup_order() {}");
        docs.put(
            "ops/order.md",
            "# 文档\nlookup_order handles confirmed orders",
        );
        repo.put("wrong.md", "lookup_order");
        docs.put("wrong.rs", "lookup_order");
        other.put("outside.md", "lookup_order");
        let mut tools = ReadTools::new(repo.name(), docs.name()).unwrap();
        assert_ne!(
            tools.scope(),
            ReadTools::new(repo.name(), other.name()).unwrap().scope()
        );
        assert_ne!(
            tools.scope(),
            ReadTools::new(other.name(), docs.name()).unwrap().scope()
        );
        for (tool, scope, path) in [
            ("code_search", "workspace", "src/order.rs"),
            ("doc_search", "documents", "ops/order.md"),
        ] {
            let result = tools.call(tool, &json!({"query":"lookup_order"})).unwrap();
            assert_eq!(result["scope"], scope);
            assert_eq!(result["hits"].as_array().unwrap().len(), 1);
            let hit = &result["hits"][0];
            assert_eq!(hit["path"], path);
            assert_eq!(hit["line"], 2);
            let args = json!({"hitId":hit["hitId"]});
            let snippet = tools.call("read_snippet", &args).unwrap();
            assert_eq!(snippet["path"], path);
            assert_eq!(snippet["scope"], scope);
            assert_eq!(snippet["lines"][0]["line"], 1);
            assert!(ReadTools::new(repo.name(), docs.name())
                .unwrap()
                .call("read_snippet", &args)
                .is_err());
        }
        let document = tools
            .call("read_document", &json!({"path":"ops/order.md"}))
            .unwrap();
        assert_eq!(document["scope"], "documents");
        assert_eq!(document["path"], "ops/order.md");
        assert!(tools
            .call("read_file", &json!({"path":"ops/order.md"}))
            .is_err());
        assert!(tools
            .call("read_document", &json!({"path":"src/order.rs"}))
            .is_err());
    }

    #[test]
    fn absent_default_only_disables_doc_search_and_invalid_paths_are_rejected() {
        let repo = Fixture::new();
        repo.put("main.rs", "entrypoint");
        let mut tools = ReadTools::new(repo.name(), "doc").unwrap();
        assert_eq!(
            tools
                .call("code_search", &json!({"query":"entrypoint"}))
                .unwrap()["hits"][0]["path"],
            "main.rs"
        );
        assert!(tools
            .call("doc_search", &json!({"query":"entrypoint"}))
            .is_err());
        assert!(ReadTools::new(repo.name(), "../elsewhere").is_err());
        assert!(ReadTools::new(repo.name(), repo.0.join("missing").to_str().unwrap()).is_err());
        assert!(ReadTools::new("", repo.name()).is_err());
        assert!(tools
            .call("read_snippet", &json!({"hitId":"../elsewhere"}))
            .is_err());
        assert!(tools
            .call(
                "code_search",
                &json!({"query":"entrypoint", "path":"../elsewhere"})
            )
            .is_err());
        assert!(tools.call("write_file", &json!({"path":"new.md"})).is_err());
        assert!(!repo.0.join("new.md").exists());
    }

    #[test]
    fn workspace_writes_are_exposed_and_still_require_approval() {
        let repo = Fixture::new();
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&repo.0).status().unwrap().success());
        repo.put("src/main.rs", "fn main() {}");
        let mut tools = ReadTools::new(repo.name(), "")
            .unwrap()
            .with_permission("workspace");
        assert_ne!(tools.gate("write_file", &json!({"path":"notes.txt","content":"hello"})), Gate::Deny);
        assert!(tools
            .call("write_file", &json!({"path":"notes.txt","content":"hello"}))
            .is_ok());
        assert_eq!(fs::read_to_string(repo.0.join("notes.txt")).unwrap(), "hello");
        assert!(tools
            .call(
                "edit_file",
                &json!({"path":"notes.txt","old":"hello","new":"world"})
            )
            .is_ok());
        assert!(tools
            .call("run_command", &json!({"command":"git status --short"}))
            .is_ok());
        assert!(tools
            .call("run_command", &json!({"command":"echo nope > blocked.txt"}))
            .is_err());
        assert!(tools
            .call(
                "write_file",
                &json!({"path":"../outside.txt","content":"no"})
            )
            .is_err());
        assert!(tools
            .call("run_command", &json!({"command":"git ls-remote origin"}))
            .is_err());
        assert!(tools
            .call("run_command", &json!({"command":"git status --short"}))
            .is_ok());
    }

    #[test]
    fn codex_command_guard_rejects_network_git_queries() {
        for command in [
            "git ls-remote origin",
            "git fetch origin",
            "git pull",
            "git push",
            "git clone https://example.invalid/x",
        ] {
            assert!(
                !codex_command_is_readonly(command),
                "{command} must stay out of IM"
            );
        }
        for command in [
            "git status --short",
            "git diff --stat",
            "git log -1",
            "git ls-files",
        ] {
            assert!(
                codex_command_is_readonly(command),
                "{command} should remain available"
            );
        }
    }

    #[test]
    fn omits_credentials_and_binary_files_and_enforces_work_limits() {
        let repo = Fixture::new();
        for path in [
            ".git/config.rs",
            "secrets.json",
            ".ENV.ts",
            "private.key",
            ".ssh/example.rs",
            "node_modules/vendor.ts",
            "com.ai-workbench.app/account.json",
        ] {
            repo.put(path, "find_this");
        }
        repo.put("binary.rs", b"find_this\0binary");
        repo.put("large.rs", [b'x'].repeat(FILE_BYTES + 1));
        repo.put("note.ts", "const password = 'find_this';");
        let mut tools = ReadTools::new(repo.name(), "").unwrap();
        let q = json!({"query":"find_this"});
        let result = tools.call("code_search", &q).unwrap();
        assert!(result["hits"].as_array().unwrap().is_empty());
        assert_eq!(result["partial"], true);
        repo.put("many.rs", "find_this\n".repeat(MAX_HITS + 1));
        let many = tools.call("code_search", &q).unwrap();
        assert_eq!(many["hits"].as_array().unwrap().len(), MAX_HITS);
        assert_eq!(many["partial"], true);
        let args = json!({"hitId":many["hits"][0]["hitId"]});
        repo.put("many.rs", "find_this\nunrelated revision");
        assert!(tools.call("read_snippet", &args).is_err());
        for _ in tools.calls..MAX_CALLS {
            let _ = tools.call("read_snippet", &args);
        }
        assert!(tools.call("code_search", &q).is_err());
    }

    #[test]
    fn exposes_permission_scoped_tools_and_validates_system_arguments() {
        let read_names = definitions_for(Permission::Read)
            .into_iter()
            .filter_map(|definition| definition["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        assert!(read_names.iter().any(|item| item == "run_command"));
        assert!(!read_names.iter().any(|item| item == "write_file"));
        for name in ["start_process", "process_output", "stop_process"] {
            assert!(!read_names.iter().any(|item| item == name));
        }
        let workspace_names = definitions_for(Permission::Workspace)
            .into_iter()
            .filter_map(|definition| definition["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        assert!(workspace_names.iter().any(|item| item == "write_file"));
        assert!(workspace_names.iter().any(|item| item == "edit_file"));
        for name in ["start_process", "process_output", "stop_process", "run_command"] {
            assert!(workspace_names.iter().any(|item| item == name));
        }
        for permission in [Permission::Review, Permission::Full] {
            let names = definitions_for(permission)
                .into_iter()
                .filter_map(|definition| definition["name"].as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            assert!(names.iter().any(|item| item == "write_file"));
            assert!(names.iter().any(|item| item == "edit_file"));
            for name in ["start_process", "process_output", "stop_process", "run_command"] {
                assert!(names.iter().any(|item| item == name));
            }
        }
        let names = definitions()
            .into_iter()
            .filter_map(|definition| definition["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        for name in ["lsp", "list_processes", "find_port"] {
            assert!(names.iter().any(|item| item == name));
        }
        assert!(names.iter().any(|item| item == "run_command"));
        assert!(validate_host_readonly_args(
            "lsp",
            &json!({"action":"definition","path":"src/lib.rs"})
        )
        .is_ok());
        assert!(validate_host_readonly_args(
            "lsp",
            &json!({"action":"definition","path":"../outside.rs"})
        )
        .is_ok());
        assert!(validate_host_readonly_args("lsp", &json!({"action":"definition"})).is_err());
        assert!(validate_host_readonly_args("list_processes", &json!({"name": 42})).is_err());
        assert!(validate_host_readonly_args("find_port", &json!({"port": 8080})).is_ok());
        assert_eq!(
            port_numbers(&json!({"port":[80,"443"]})).unwrap(),
            [80, 443]
        );
        assert!(port_numbers(&json!({"port":0})).is_err());
        assert!(port_numbers(&json!({"port":65536})).is_err());
    }

    #[test]
    fn command_permission_mapping_matches_harness_and_approval_opens_execution() {
        let repo = Fixture::new();
        let command = json!({"command":"echo codex-host-approval"});
        let mut read = ReadTools::new(repo.name(), "").unwrap().with_permission("read");
        assert_eq!(read.gate("run_command", &command), Gate::Deny);
        assert!(read.call_approved("run_command", &command).is_err());

        let mut workspace = ReadTools::new(repo.name(), "").unwrap().with_permission("workspace");
        assert_eq!(workspace.gate("run_command", &command), Gate::Ask);
        assert!(workspace.call("run_command", &command).is_err());
        let result = workspace.call_approved("run_command", &command).unwrap();
        assert_eq!(result["exitCode"], 0);
        assert!(result["text"].as_str().unwrap_or("").contains("codex-host-approval"));

        let mut review = ReadTools::new(repo.name(), "").unwrap().with_permission("review");
        assert_eq!(review.gate("run_command", &command), Gate::Review);
        assert!(review.call("run_command", &command).is_err());
        let result = review.call_approved("run_command", &command).unwrap();
        assert_eq!(result["exitCode"], 0);
    }

    #[cfg(windows)]
    #[test]
    fn junctions_and_hard_links_cannot_read_outside_or_retarget_hits() {
        use std::os::windows::process::CommandExt;
        let (repo, docs, outside) = (Fixture::new(), Fixture::new(), Fixture::new());
        docs.put("manual/steps.md", "original_instruction");
        outside.put("steps.md", "outside_instruction");
        outside.put("code.rs", "outside_instruction");
        let mut tools = ReadTools::new(repo.name(), docs.name()).unwrap();
        let result = tools
            .call("doc_search", &json!({"query":"original_instruction"}))
            .unwrap();
        let args = json!({"hitId":result["hits"][0]["hitId"]});
        assert!(tools.call("read_snippet", &args).is_ok());
        fs::remove_file(docs.0.join("manual/steps.md")).unwrap();
        fs::remove_dir(docs.0.join("manual")).unwrap();
        let junction = |path: &Path| {
            let output = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(path)
                .arg(&outside.0)
                .creation_flags(0x08000000)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "mklink failed {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        let doc_link = docs.0.join("manual");
        let code_link = repo.0.join("manual");
        junction(&doc_link);
        junction(&code_link);
        fs::hard_link(outside.0.join("code.rs"), repo.0.join("alias.rs")).unwrap();
        assert!(ReadTools::new(repo.name(), doc_link.to_str().unwrap()).is_err());
        assert!(ReadTools::new(code_link.to_str().unwrap(), docs.name()).is_err());
        assert!(tools.call("read_snippet", &args).is_err());
        for name in ["doc_search", "code_search"] {
            let result = tools
                .call(name, &json!({"query":"outside_instruction"}))
                .unwrap();
            assert!(result["hits"].as_array().unwrap().is_empty());
        }
        fs::remove_dir(doc_link).unwrap();
        fs::remove_dir(code_link).unwrap();
        assert!(outside.0.join("steps.md").exists());
    }
}
