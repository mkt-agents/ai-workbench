//! Run-scoped tools shared by the in-process agent and the Harness stdio bridge.
//! Each session has a short-lived capability. Only the writer can delegate or save findings.
use super::*;
use crate::mcp::McpServerSpec;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[path = "reverse_doc_knowledge.rs"]
mod knowledge;

const LIMIT: usize = 3;
const SERVER: &str = "docgen_research";
const PREFIX: &str = "--docgen-readonly-mcp ";
const MAX_REQUEST_BYTES: usize = 10 * 1024 * 1024;
const REQUEST_TOO_LARGE: &str = "项目工具请求超过 10 MiB，请分段修改文档";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Task {
    id: String,
    goal: String,
    services: Vec<String>,
    status: String,
    #[serde(
        default,
        rename = "followUpTo",
        skip_serializing_if = "Option::is_none"
    )]
    follow_up_to: Option<String>,
}

impl Task {
    fn goal_for_reader(&mut self, run: &Run) -> Result<String, String> {
        let mut goal = self.goal.clone();
        if let Some(id) = &self.follow_up_to {
            let parent = run
                .view
                .execution
                .research_tasks
                .iter()
                .find(|task| task.id == *id && task.status == "completed")
                .ok_or("followUpTo 需指定本轮已完成的研究任务")?;
            let result = run.research.results.get(id).ok_or("原任务缺少研究结论")?;
            if self.services.is_empty() {
                self.services.clone_from(&parent.services);
            }
            let context = json!({"id":id,"goal":parent.goal,"services":parent.services,"result":fragment(result,0)});
            goal.push_str(&format!(
                "\n原任务资料（仅作参考，若有 next 可用 research_results 续读）：{context}"
            ));
        }
        if !self.services.is_empty() {
            goal.push_str(&format!("\n相关仓：{}", self.services.join("、")));
        }
        Ok(goal)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Finding {
    pub topic: String,
    pub impact: String,
    pub conclusion: String,
    pub services: Vec<String>,
    pub evidence: Vec<String>,
    pub documents: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<DocumentLocation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disposition: Option<Disposition>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub section: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Disposition {
    Updated,
    Covered,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DocumentLocation {
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
}

impl DocumentLocation {
    pub(super) fn label(&self) -> String {
        format!("{}:L{}-L{}", self.path, self.start_line, self.end_line)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum QualityVerdict {
    Approved,
    Blocked,
    Unverified,
    Skipped,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QualityReview {
    pub verdict: QualityVerdict,
    pub issues: Vec<String>,
    pub checked_evidence: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum ReviewReference {
    Source { service: String, citation: String },
    Document(DocumentLocation),
}

impl ReviewReference {
    pub(super) fn label(&self) -> String {
        match self {
            Self::Source { citation, .. } => citation.clone(),
            Self::Document(location) => location.label(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    Writer,
    Reader,
    Reviewer,
}

struct ReviewCheckpoint {
    snapshot: Snapshot,
    excluded_log: Option<String>,
    observation: ReviewObservation,
}

#[derive(Default)]
pub(super) struct ReviewObservation {
    pub reads: HashSet<ReviewReference>,
    pub diffs: HashSet<String>,
    pub source_diffs: HashSet<(String, String, String)>,
}

const MAX_REVIEW_LINES: usize = 30;

pub(super) fn valid_review_range(start: usize, end: usize) -> bool {
    start > 0 && end >= start && end - start < MAX_REVIEW_LINES
}

impl ReviewCheckpoint {
    fn document(&self, location: &DocumentLocation) -> Result<Value, String> {
        let DocumentLocation {
            path,
            start_line,
            end_line,
        } = location;
        if !valid_review_range(*start_line, *end_line) {
            return Err("每次请读取 1 到 30 行".into());
        }
        if self
            .excluded_log
            .as_ref()
            .is_some_and(|log| path.eq_ignore_ascii_case(log))
        {
            return Err("自动日更日志不能作为业务证据".into());
        }
        let text = self.snapshot.snapshot_markdown(path)?;
        let lines: Vec<_> = text
            .lines()
            .enumerate()
            .skip(start_line - 1)
            .take(end_line - start_line + 1)
            .map(|(index, line)| {
                format!(
                    "{}: {}",
                    index + 1,
                    line.chars().take(2000).collect::<String>()
                )
            })
            .collect();
        if lines.len() != end_line - start_line + 1 {
            return Err("文档快照中的行号无效".into());
        }
        Ok(json!({"path":path,"items":lines}))
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Records {
    version: String,
    // Scene briefs are released after cleanup. Keep the lower bounds of incremental ranges.
    pub(super) bases: BTreeMap<String, String>,
    knowledge_ids: std::collections::BTreeSet<String>,
    pub results: BTreeMap<String, String>,
    pub findings: Vec<Finding>,
    pub unread: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_blockers: String,
}

pub(super) fn interrupt(run: &mut Run) {
    for task in &mut run.view.execution.research_tasks {
        if matches!(task.status.as_str(), "running" | "queued") {
            task.status = "interrupted".into();
        }
    }
}

fn initialize(run: &mut Run, brief: &SceneBrief) {
    let mut digest = Sha256::new();
    for source in &brief.sources {
        digest.update(format!(
            "{}\0{}\0{}\0{:?}\0",
            source.path, source.branch, source.sha, source.base
        ));
    }
    digest.update(format!("{}\0{}\0{}", brief.kind, brief.date, brief.doc_dir));
    let version = format!("{:x}", digest.finalize());
    interrupt(run);
    let view = &mut run.view.execution;
    if run.research.version != version {
        run.research = Records {
            version,
            ..Default::default()
        };
        view.research_tasks.clear();
        view.finding_count = 0;
        view.research_plan.clear();
    }
    run.research.bases = brief
        .sources
        .iter()
        .filter_map(|s| s.base.as_ref().map(|base| (s.path.clone(), base.clone())))
        .collect();
    view.knowledge_hits = run.research.knowledge_ids.len();
    view.pending_count = run
        .research
        .findings
        .iter()
        .filter(|f| f.impact == "pending")
        .count();
    view.research_limit = if run.config.parallel_analysis {
        LIMIT
    } else {
        0
    };
}

pub(super) fn maintenance_only(run: &Run) -> bool {
    let findings = &run.research.findings;
    run.request.kind != Kind::Baseline
        && !findings
            .iter()
            .any(|f| matches!(f.impact.as_str(), "business" | "pending"))
        && findings
            .iter()
            .any(|f| f.impact == "maintenance" && !f.conclusion.trim().is_empty())
        && run
            .coverage
            .iter()
            .all(|row| matches!(row.status.as_str(), "maintenance" | "unchanged"))
}

pub(super) fn references(run: &Run) -> Vec<String> {
    let mut summaries = run.summaries.clone();
    for item in &run.research.findings {
        if item.impact != "business" {
            continue;
        }
        for doc in &item.documents {
            for source in &item.evidence {
                if model::citation(source).is_some() {
                    summaries.push(format!("## 代码引用\n- `{source}` → `{doc}`"));
                }
            }
        }
    }
    summaries
}

fn definitions(role: Role, parallel: bool, tracked: bool, portal: bool) -> Vec<Value> {
    let mut tools = queries::tools();
    let string = json!({"type":"string"});
    let list = json!({"type":"array","items":string});
    tools.push(json!({"name":"research_results","description":"查询计划和子任务，传 id 取结论，可 waitSeconds 等待。section=files 列最近检查点变更文档，diff 加 path（files 原路径）取本轮快照差异，findings 查发现，coverage 查核验，legacy 查旧笔记，previous 查摘要，knowledge 查项目记忆（仅 reusable=true 可复用）。offset 从 0 或上页 next 开始。",
        "inputSchema":{"type":"object","properties":{"id":string,"section":string,"path":string,"waitSeconds":{"type":"integer"},"offset":{"type":"integer","minimum":0}}}}));
    if role != Role::Reviewer {
        tools.push(json!({"name":"research_check","description":"只读检查当前文档与研究发现，定位待补证据、未解决问题和未整合任务。可在交付前按需复查。",
            "inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true}}));
    }
    let line = json!({"type":"integer","minimum":1});
    let location = json!({"type":"object","required":["path","startLine","endLine"],"properties":{"path":string,"startLine":line,"endLine":line}});
    if role == Role::Reviewer {
        tools.push(json!({"name":"review_evidence","description":"读取用于最终质检的固定证据。kind=document 传文档仓相对 path 和 startLine/endLine，读取最新检查点；kind=source 传 service 和 citation，格式为工作区相对路径@完整SHA:L起始-L结束。每次最多 30 行。","inputSchema":{"type":"object","required":["kind"],"properties":{"kind":{"type":"string","enum":["document","source"]},"path":string,"startLine":line,"endLine":line,"service":string,"citation":string}},"annotations":{"readOnlyHint":true}}));
    }
    if role == Role::Writer {
        if tracked && portal {
            tools.push(json!({"name":"document_sync_portal","description":"仅当项目要求同步 index.html 时使用。宿主将 Markdown 最新二级标题（## v版本号 · 说明）及其下指定摘要行同步到现有离线门户的版本栏和更新记录。传版本日志路径、document_read 返回的 sha256 和摘要行号，不接受 HTML。同版可重复同步；成功后更新原待核实 topic。",
                "inputSchema":{"type":"object","additionalProperties":false,"required":["path","sha256","startLine","endLine"],"properties":{"path":string,"sha256":string,"startLine":line,"endLine":line}}}));
        }
        if tracked {
            tools.push(json!({"name":"document_read","description":"分页读取文档仓相对路径的 Markdown 检查点，返回行号和版本指纹 sha256。writable=false 时不得写入，即使文件已删除或不存在。",
                "inputSchema":{"type":"object","required":["path"],"properties":{"path":string,"offset":{"type":"integer","minimum":0}}},"annotations":{"readOnlyHint":true}}));
            tools.push(json!({"name":"document_write","description":"写入 Markdown（单篇不超过 4 MiB）。新建不传 sha256；修改须传 document_read 返回的 sha256，指定唯一原文 oldText 做局部替换，或省略 oldText 替换全文。外部编辑不会被覆盖。",
                "inputSchema":{"type":"object","required":["path","content"],"properties":{"path":string,"sha256":string,"oldText":string,"content":string}}}));
        }
        if parallel {
            tools.push(json!({"name":"research_delegate","description":"按需异步委派只读研究。多个独立问题或跨仓链路可连续委派并行核实，简单问题可直接研究。services 为相关仓相对路径。followUpTo 传本轮已完成任务 id 追问，自动附原目标与结论。委派后可继续工作，结束前用 research_results 逐项取回并整合。",
                "inputSchema":{"type":"object","required":["goal"],"properties":{"goal":string,"services":list,"followUpTo":string}}}));
        }
        tools.push(json!({"name":"research_findings","description":"单传 plan 更新计划。按 topic 修订发现，services 为关联仓相对路径。business 逐仓附固定版本证据（工作区相对路径@完整SHA:L起始-L结束），maintenance 可合并多仓说明无业务影响依据（同主题同结论自动合并）。pending 表示本轮结论或文档处置缺证，会阻断交付；note 记录不影响本轮结论的旁注（如文档已注明的待上线或运行验证），不计来源覆盖。解决后按原 topic 修订。documents 为关联文档。",
            "inputSchema":{"type":"object","properties":{"plan":string,"topic":string,"impact":{"type":"string","enum":["business","maintenance","pending","note"]},"conclusion":string,"services":list,"evidence":list,"documents":list,"locations":{"type":"array","items":location,"description":"新任务每份业务文档的具体章节行号范围；path 与 documents 一致"},"disposition":{"type":"string","enum":["updated","covered"],"description":"业务发现：实际更新或已有文档覆盖"},"section":string,"reason":string}}}));
    }
    tools
}

#[derive(Serialize)]
pub(crate) struct BuiltinTool {
    name: String,
    description: String,
    group: &'static str,
    roles: Vec<Role>,
    condition: &'static str,
}

pub(crate) fn builtin_catalog() -> &'static [BuiltinTool] {
    static CATALOG: std::sync::LazyLock<Vec<BuiltinTool>> = std::sync::LazyLock::new(|| {
        let mut catalog = BTreeMap::new();
        for role in [Role::Writer, Role::Reader, Role::Reviewer] {
            let serial = definitions(role, false, true, true);
            let untracked = definitions(role, true, false, true);
            let no_portal = definitions(role, true, true, false);
            for tool in definitions(role, true, true, true) {
                let name = tool["name"].as_str().expect("project tool name");
                let entry = catalog
                    .entry(name.to_owned())
                    .or_insert_with(|| BuiltinTool {
                        name: name.to_owned(),
                        description: tool["description"]
                            .as_str()
                            .expect("project tool description")
                            .into(),
                        group: match name {
                            "research_check" | "review_evidence" => "quality",
                            name if name.starts_with("research_") => "research",
                            name if name.starts_with("document_") => "documents",
                            _ => "evidence",
                        },
                        roles: Vec::new(),
                        condition: if !no_portal
                            .iter()
                            .any(|definition| definition["name"] == name)
                        {
                            "portal"
                        } else if !serial.iter().any(|definition| definition["name"] == name) {
                            "parallel"
                        } else if !untracked
                            .iter()
                            .any(|definition| definition["name"] == name)
                        {
                            "tracked"
                        } else {
                            "always"
                        },
                    });
                entry.roles.push(role);
            }
        }
        catalog.into_values().collect()
    });
    &CATALOG
}

// Only the host constructs the reserved server. The bridge never receives project settings.
pub(crate) fn key(spec: &McpServerSpec) -> Option<&str> {
    if spec.name != SERVER || Path::new(&spec.command) != std::env::current_exe().ok()? {
        return None;
    }
    spec.args
        .strip_prefix(PREFIX)
        .filter(|s| s.starts_with("research."))
}

pub(crate) fn send(key: &str, request: &Value) -> Result<Value, String> {
    let port = key
        .split('.')
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or("项目会话已失效")?;
    let body = serde_json::to_vec(&(key, request)).map_err(|e| e.to_string())?;
    validate_request_size(body.len())?;
    let mut stream =
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(|_| "项目会话已结束")?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(&body)
        .and_then(|_| stream.shutdown(std::net::Shutdown::Write))
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    stream
        .take(8 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|_| "项目工具响应无效".into())
}

fn validate_request_size(size: usize) -> Result<(), String> {
    if size > MAX_REQUEST_BYTES {
        return Err(REQUEST_TOO_LARGE.into());
    }
    Ok(())
}

struct Host {
    app: AppHandle,
    project: String,
    run: String,
    brief: SceneBrief,
    queries: Arc<queries::Queries>,
    settings: ModelSettings,
    writer: McpServerSpec,
    reader: McpServerSpec,
    reviewer: McpServerSpec,
    tracked: bool,
    portal: bool,
    write_open: Mutex<bool>,
    review: Mutex<Option<ReviewCheckpoint>>,
    cancelled: Arc<AtomicBool>,
    closed: AtomicBool,
    slots: tokio::sync::Semaphore,
    throttled: AtomicBool,
    workers: Mutex<Vec<tokio::task::JoinHandle<Result<(), String>>>>,
}

pub(super) struct Broker {
    host: Arc<Host>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Broker {
    fn drop(&mut self) {
        self.host.closed.store(true, Ordering::Release);
        self.server.abort();
        if let Ok(workers) = self.host.workers.lock() {
            for worker in workers.iter() {
                worker.abort();
            }
        }
    }
}

impl Broker {
    pub async fn start(
        guard: &JobGuard,
        run_id: &str,
        settings: &ModelSettings,
        brief: &SceneBrief,
        run: &mut Run,
        queries: Arc<queries::Queries>,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let command = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned();
        let spec = || McpServerSpec {
            name: SERVER.into(),
            command: command.clone(),
            args: format!(
                "{PREFIX}research.{port}.{:032x}{:032x}",
                rand::random::<u128>(),
                rand::random::<u128>()
            ),
        };
        *run = edit_run(&guard.app, &guard.id, run_id, |r| {
            initialize(r, brief);
            Ok(r.clone())
        })?;
        let host = Arc::new(Host {
            app: guard.app.clone(),
            project: guard.id.clone(),
            run: run_id.into(),
            brief: brief.clone(),
            queries,
            settings: settings.clone(),
            writer: spec(),
            reader: spec(),
            reviewer: spec(),
            tracked: run.tracked_writes,
            portal: run.portal_enabled(),
            write_open: Mutex::new(false),
            review: Mutex::default(),
            cancelled: guard.flag.clone(),
            closed: AtomicBool::new(false),
            slots: tokio::sync::Semaphore::new(LIMIT),
            throttled: AtomicBool::new(false),
            workers: Mutex::default(),
        });
        let service = host.clone();
        let server = tokio::spawn(async move {
            let slots = Arc::new(tokio::sync::Semaphore::new(24));
            while let Ok((mut socket, _)) = listener.accept().await {
                let Ok(permit) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let host = service.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let mut bytes = Vec::new();
                    let mut read = (&mut socket).take(MAX_REQUEST_BYTES as u64 + 1);
                    if !matches!(
                        tokio::time::timeout(Duration::from_secs(5), read.read_to_end(&mut bytes))
                            .await,
                        Ok(Ok(_))
                    ) {
                        return;
                    }
                    if validate_request_size(bytes.len()).is_err() {
                        let error = json!({"isError":true,"content":[{"type":"text","text":REQUEST_TOO_LARGE}]});
                        let _ = socket.write_all(error.to_string().as_bytes()).await;
                        return;
                    }
                    let Ok((token, request)) = serde_json::from_slice::<(String, Value)>(&bytes)
                    else {
                        return;
                    };
                    let role = if key(&host.writer) == Some(token.as_str()) {
                        Role::Writer
                    } else if key(&host.reader) == Some(token.as_str()) {
                        Role::Reader
                    } else if key(&host.reviewer) == Some(token.as_str()) {
                        Role::Reviewer
                    } else {
                        return;
                    };
                    if let Ok(result) =
                        tokio::task::spawn_blocking(move || host.route(role, &request)).await
                    {
                        let _ = socket.write_all(result.to_string().as_bytes()).await;
                    }
                });
            }
        });
        Ok(Self { host, server })
    }
    pub fn spec(&self, writer: bool) -> McpServerSpec {
        if writer {
            self.host.writer.clone()
        } else {
            self.host.reader.clone()
        }
    }
    pub fn begin_review(&self, run: &Run) -> Result<McpServerSpec, String> {
        let mut review = self.host.review.lock().map_err(|_| "质检证据不可用")?;
        *review = Some(ReviewCheckpoint {
            snapshot: run.latest_documents.clone().ok_or("缺少本轮文档快照")?,
            excluded_log: run.daily_log_path(),
            observation: ReviewObservation::default(),
        });
        Ok(self.host.reviewer.clone())
    }
    pub fn allow_write(&self, allowed: bool) -> Result<(), String> {
        *self
            .host
            .write_open
            .lock()
            .map_err(|_| "文档写入会话不可用")? = allowed;
        Ok(())
    }
    pub fn end_review(&self) -> Result<ReviewObservation, String> {
        let mut review = self.host.review.lock().map_err(|_| "质检证据不可用")?;
        Ok(review
            .take()
            .map_or_else(ReviewObservation::default, |checkpoint| {
                checkpoint.observation
            }))
    }
    pub async fn materialize(&self) -> Result<SceneBrief, String> {
        let host = self.host.clone();
        tokio::task::spawn_blocking(move || host.queries.materialize())
            .await
            .map_err(|e| e.to_string())?
    }
    pub async fn drain(&self) -> Result<(), String> {
        loop {
            let next = self
                .host
                .workers
                .lock()
                .map_err(|_| "研究队列不可用")?
                .pop();
            let Some(handle) = next else {
                break;
            };
            handle.await.map_err(|e| e.to_string())??;
        }
        self.host.check()
    }
}

fn save_finding(findings: &mut Vec<Finding>, finding: Finding) {
    let Some(old) = findings.iter_mut().find(|old| old.topic == finding.topic) else {
        findings.push(finding);
        return;
    };
    if old.impact != "maintenance"
        || finding.impact != "maintenance"
        || old.conclusion.trim() != finding.conclusion.trim()
    {
        *old = finding;
        return;
    }
    for (saved, additions) in [
        (&mut old.services, finding.services),
        (&mut old.documents, finding.documents),
        (&mut old.evidence, finding.evidence),
    ] {
        for item in additions {
            if !saved.contains(&item) {
                saved.push(item);
            }
        }
    }
}

fn review_diff(run: &Run, path: &str, offset: usize) -> Result<Value, String> {
    if !run.view.files.iter().any(|file| file == path) {
        return Err("请使用 section=files 中的变更文档路径".into());
    }
    let diff = documents::snapshot_diff(
        run.before_documents.as_ref().ok_or("缺少初始文档快照")?,
        run.latest_documents.as_ref().ok_or("缺少本轮文档快照")?,
        path,
    )?;
    Ok(fragment(&diff, offset))
}

impl Host {
    fn check(&self) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) || self.cancelled.load(Ordering::Acquire) {
            Err("本轮研究已结束".into())
        } else {
            Ok(())
        }
    }
    fn edit<T>(&self, edit: impl FnOnce(&mut Run) -> Result<T, String>) -> Result<T, String> {
        edit_run(&self.app, &self.project, &self.run, |run| {
            self.check()?;
            if run.view.status != Status::Running {
                return Err("运行已结束".into());
            }
            edit(run)
        })
    }
    fn route(self: &Arc<Self>, role: Role, request: &Value) -> Value {
        let tools = definitions(role, self.settings.subagents, self.tracked, self.portal);
        if request["method"] == "tools/list" {
            return json!({"tools":tools});
        }
        let name = request["params"]["name"].as_str().unwrap_or_default();
        let args = &request["params"]["arguments"];
        let result = self.check().and_then(|_| {
            if request["method"] != "tools/call" || !tools.iter().any(|t| t["name"] == name) {
                return Err("工具未授权".into());
            }
            match name {
                "research_delegate" => self.delegate(args),
                "research_results" => self.results(role, args),
                "research_findings" => self.record(args),
                "document_read" => self.read_document(args),
                "document_write" => self.write_document(args),
                "document_sync_portal" => self.sync_portal(args),
                "review_evidence" => self.read_review_evidence(args),
                "research_check" => {
                    let brief = self.queries.materialize()?;
                    let project = project(&self.app, &self.project)?;
                    self.check()?;
                    scene::research_check(&brief, project.run(&self.run)?)
                }
                _ => {
                    let value = self.queries.call(name, args)?;
                    if role == Role::Reviewer
                        && name == "service_diff"
                        && value["items"]
                            .as_array()
                            .is_some_and(|items| !items.is_empty())
                    {
                        if let (Some(service), Some(path), Some(sha)) = (
                            args["service"].as_str(),
                            value["path"].as_str(),
                            value["sha"].as_str(),
                        ) {
                            self.with_review(|checkpoint| {
                                checkpoint.observation.source_diffs.insert((
                                    service.into(),
                                    path.into(),
                                    sha.into(),
                                ));
                                Ok(())
                            })?;
                        }
                    }
                    Ok(value)
                }
            }
        });
        let error = result.is_err();
        let text = result.map(|v| v.to_string()).unwrap_or_else(|e| e);
        json!({"isError":error,"content":[{"type":"text","text":text}]})
    }
    fn read_document(&self, args: &Value) -> Result<Value, String> {
        let path = args["path"].as_str().ok_or("缺少文档路径")?;
        let saved = project(&self.app, &self.project)?;
        let run = saved.run(&self.run)?;
        let writable = !run.protects_document(path)
            && !run
                .daily_log_path()
                .is_some_and(|log| path.eq_ignore_ascii_case(&log));
        let snapshot = run.latest_documents.as_ref().ok_or("缺少文档检查点")?;
        let Some((text, hash)) = snapshot.tracked_markdown(path)? else {
            return Ok(json!({"path":path,"exists":false,"writable":writable}));
        };
        let offset = args["offset"]
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(0);
        let total = text.lines().count();
        let items: Vec<_> = text
            .lines()
            .enumerate()
            .skip(offset)
            .take(30)
            .map(|(index, line)| {
                format!(
                    "{}: {}",
                    index + 1,
                    line.chars().take(2000).collect::<String>()
                )
            })
            .collect();
        let end = offset.saturating_add(items.len());
        Ok(
            json!({"path":path,"exists":true,"writable":writable,"sha256":hash,"total":total,"next":(end < total).then_some(end),"items":items}),
        )
    }

    fn write_document(&self, args: &Value) -> Result<Value, String> {
        let writing = self.write_open.lock().map_err(|_| "文档写入会话不可用")?;
        if !*writing {
            return Err("文档写入回合已结束".into());
        }
        let path = args["path"].as_str().ok_or("缺少文档路径")?;
        let content = args["content"].as_str().ok_or("缺少文档内容")?;
        self.edit(|run| {
            if !matches!(run.view.phase.as_str(), "generate" | "repair") {
                return Err("当前阶段不允许写文档".into());
            }
            run.check_document_editable(path)?;
            if run
                .daily_log_path()
                .is_some_and(|log| path.eq_ignore_ascii_case(&log))
            {
                return Err("当日日更日志由宿主维护".into());
            }
            conflict_guard(&run.config.repo_path)?;
            let snapshot = run.latest_documents.as_ref().ok_or("缺少文档检查点")?;
            let current = snapshot.tracked_markdown(path)?;
            let supplied = args
                .get("sha256")
                .map(|value| value.as_str().ok_or("文档指纹必须是字符串"))
                .transpose()?;
            if current.as_ref().map(|(_, hash)| hash.as_str()) != supplied {
                return Err("文档版本已变化或文件已存在，请先读取检查点".into());
            }
            let text = current.as_ref().map(|(text, _)| text.as_str());
            let replacement = replacement_text(text, args.get("oldText"), content)?;
            let updated = snapshot.tracked_write(path, &replacement, text)?;
            let (_, fingerprint) = updated.tracked_markdown(path)?.ok_or("无法获取写入回执")?;
            let before = run.before_documents.as_ref().ok_or("缺少初始文档快照")?;
            run.view.files = documents::snapshot_changes(before, &updated)?;
            run.latest_documents = Some(updated);
            run.view.quality_review = None;
            run.view.quality.clear();
            Ok(json!({"path":path,"sha256":fingerprint}))
        })
    }
    fn sync_portal(&self, args: &Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Input {
            path: String,
            sha256: String,
            start_line: usize,
            end_line: usize,
        }
        let input: Input = serde_json::from_value(args.clone())
            .map_err(|_| "请提供版本日志路径、指纹和摘要行号")?;
        let lease = self.write_open.lock().map_err(|_| "文档写入会话不可用")?;
        if !*lease {
            return Err("文档写入回合已结束".into());
        }
        self.edit(|run| {
            if !run.tracked_writes || !run.structured_quality || !matches!(run.view.phase.as_str(), "generate" | "repair") {
                return Err("当前轮次不允许同步门户".into());
            }
            run.check_document_editable(&format!("{}/index.html", run.config.doc_dir))?;
            if !run.portal_enabled() {
                return Err("项目提示词未指定 index.html 门户，不执行同步".into());
            }
            if run.daily_log_path().is_some_and(|log| log.eq_ignore_ascii_case(&input.path)) { return Err("自动日更日志不能作为门户版本来源".into()); }
            conflict_guard(&run.config.repo_path)?;
            let before = run.before_documents.as_ref().ok_or("缺少初始文档快照")?;
            let latest = run.latest_documents.as_ref().ok_or("缺少文档检查点")?;
            let (updated, version) = latest.sync_portal(before, run.view.base_sha.as_deref().ok_or("缺少文档仓基线")?, &input.path, &input.sha256, input.start_line, input.end_line)?;
            let path = format!("{}/index.html", run.config.doc_dir);
            run.view.files = documents::snapshot_changes(before, &updated)?;
            run.latest_documents = Some(updated);
            run.view.quality_review = None;
            run.view.quality.clear();
            Ok(json!({"path":path,"version":version,"source":input.path,"startLine":input.start_line,"endLine":input.end_line}))
        })
    }
    fn with_review<T>(
        &self,
        callback: impl FnOnce(&mut ReviewCheckpoint) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut review = self.review.lock().map_err(|_| "质检证据不可用")?;
        callback(review.as_mut().ok_or("质检已结束")?)
    }

    fn read_review_evidence(&self, args: &Value) -> Result<Value, String> {
        let reference: ReviewReference =
            serde_json::from_value(args.clone()).map_err(|_| "请提供完整的源码引用或文档行号")?;
        self.with_review(|checkpoint| {
            let result = match &reference {
                ReviewReference::Document(location) => checkpoint.document(location)?,
                ReviewReference::Source { service, citation } => {
                    self.read_source_evidence(service, citation)?
                }
            };
            if !result["items"].as_array().is_some_and(|lines| {
                lines.iter().any(|line| {
                    line.as_str()
                        .and_then(|text| text.split_once(": "))
                        .is_some_and(|(_, content)| !content.trim().is_empty())
                })
            }) {
                return Err("引用范围没有可核实内容".into());
            }
            checkpoint.observation.reads.insert(reference);
            Ok(result)
        })
    }

    fn read_source_evidence(&self, service: &str, citation: &str) -> Result<Value, String> {
        let (path, sha, start, end) = model::citation(citation).ok_or("需要固定版本源码引用")?;
        if !valid_review_range(start, end) {
            return Err("每次请读取 1 到 30 行".into());
        }
        let path = path.strip_prefix("./").unwrap_or(path);
        let relative = if service == "." {
            Some(path)
        } else {
            path.strip_prefix(&format!("{service}/"))
        }
        .ok_or("引用路径不属于指定服务")?;
        let value = self.queries.call("service_file", &json!({"service":service,"path":relative,"sha":sha,"offset":start-1,"limit":end-start+1}))?;
        if value["total"]
            .as_u64()
            .is_some_and(|total| total >= end as u64)
            && value["items"]
                .as_array()
                .is_some_and(|items| items.len() == end - start + 1)
        {
            return Ok(value);
        }
        Err("源码引用行号无效".into())
    }
    fn validate(&self, services: &[String]) -> Result<(), String> {
        for service in services {
            if !self
                .brief
                .sources
                .iter()
                .any(|s| model::source_key(&self.brief, s) == *service)
            {
                return Err(format!("未知来源 {service}，请查询 list_services"));
            }
        }
        Ok(())
    }
    fn record(&self, args: &Value) -> Result<Value, String> {
        let mut finding: Finding =
            serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
        let plan = args["plan"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        finding.topic = finding.topic.trim().into();
        if !finding.topic.is_empty() || plan.is_none() {
            if finding.topic.is_empty()
                || finding.conclusion.trim().is_empty()
                || finding.services.is_empty()
                || !matches!(
                    finding.impact.as_str(),
                    "maintenance" | "pending" | "business" | "note"
                )
            {
                return Err("请提供 topic、conclusion、impact 和相关 services".into());
            }
            self.validate(&finding.services)?;
            if self.settings.verify_dispositions {
                for document in &mut finding.documents {
                    *document = document.trim().to_owned();
                    if !documents::within_docs(&self.queries.doc_dir, document) {
                        return Err(format!("文档路径必须相对文档仓且在目标目录内：{document}"));
                    }
                }
                for location in &mut finding.locations {
                    location.path = location.path.trim().to_owned();
                    if !finding.documents.contains(&location.path)
                        || !valid_review_range(location.start_line, location.end_line)
                    {
                        return Err(
                            "locations 必须使用 documents 中的路径，且每个位置为 1 到 30 行".into(),
                        );
                    }
                }
            }
            for raw in &mut finding.evidence {
                *raw = raw.trim().trim_matches('`').to_owned();
            }
            if finding.impact == "business"
                && !finding
                    .evidence
                    .iter()
                    .any(|e| model::citation(e).is_some())
            {
                return Err("业务发现需提供工作区相对路径@完整SHA:L起始-L结束".into());
            }
        }
        let blocking = finding.impact == "pending" && !finding.topic.is_empty();
        self.edit(|run| {
            if let Some(plan) = plan {
                run.view.execution.research_plan = plan.into();
            }
            if !finding.topic.is_empty() {
                let findings = &mut run.research.findings;
                save_finding(findings, finding);
                run.view.execution.finding_count = findings.len();
                run.view.execution.pending_count =
                    findings.iter().filter(|f| f.impact == "pending").count();
            }
            run.view.execution.research_revision += 1;
            Ok(if blocking {
                json!({"saved":true,"blocksDelivery":true,"hint":"pending 会阻断交付。若仅为文档已注明且不影响本轮结论的待运行验证，保留已核实的业务记录，按原 topic 改为 note。否则需补证或修订结论。完成前用 research_check 核对。"})
            } else {
                json!({"saved":true})
            })
        })
    }
    fn delegate(self: &Arc<Self>, args: &Value) -> Result<Value, String> {
        let goal = args["goal"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("缺少研究目标")?;
        let mut services: Vec<String> =
            serde_json::from_value(args.get("services").cloned().unwrap_or(json!([])))
                .map_err(|e| e.to_string())?;
        services.sort();
        services.dedup();
        self.validate(&services)?;
        let mut task = Task {
            id: format!("r{:016x}", rand::random::<u64>()),
            goal: goal.into(),
            services,
            status: "queued".into(),
            follow_up_to: serde_json::from_value(args["followUpTo"].clone())
                .map_err(|_| "followUpTo 需指定研究任务 id")?,
        };
        let mut workers = self.workers.lock().map_err(|_| "研究队列不可用")?;
        let (existing, reader_goal) = self.edit(|run| {
            let reader_goal = task.goal_for_reader(run)?;
            let tasks = &mut run.view.execution.research_tasks;
            if let Some(found) = tasks.iter().find(|t| {
                t.goal == task.goal
                    && t.services == task.services
                    && t.follow_up_to == task.follow_up_to
                    && matches!(t.status.as_str(), "queued" | "running" | "completed")
            }) {
                return Ok((Some(found.clone()), reader_goal));
            }
            tasks.push(task.clone());
            run.log(&format!("委派研究：{goal}"));
            Ok((None, reader_goal))
        })?;
        if let Some(found) = existing {
            return Ok(json!(found));
        }
        let host = self.clone();
        let result = json!(task);
        workers.push(tokio::spawn(
            async move { host.study(task, reader_goal).await },
        ));
        Ok(result)
    }
    async fn study(&self, task: Task, goal: String) -> Result<(), String> {
        let permit = self.slots.acquire().await.map_err(|_| "研究队列已停止")?;
        self.edit(|run| {
            let row = run
                .view
                .execution
                .research_tasks
                .iter_mut()
                .find(|t| t.id == task.id)
                .ok_or("找不到研究任务")?;
            row.status = "running".into();
            Ok(())
        })?;
        let result = model::analyze_sources(
            &self.app,
            &self.settings,
            &self.brief,
            self.cancelled.clone(),
            Arc::new(|_, _| {}),
            &goal,
            self.reader.clone(),
        )
        .await;
        // Acquire the other permits as a single FIFO request. Existing reads may finish,
        // and the next batch uses a single slot after a provider throttles this run.
        let throttle = result.as_ref().err().is_some_and(|err| {
            is_transient_turn_error(err) || err.contains("429") || err.contains("限流")
        }) && !self.throttled.swap(true, Ordering::AcqRel);
        drop(permit);
        if throttle {
            let permits = self
                .slots
                .acquire_many((LIMIT - 1) as u32)
                .await
                .map_err(|_| "研究队列已停止")?;
            permits.forget();
        }
        self.edit(|run| {
            let view = &mut run.view.execution;
            let (status, text) = match result {
                Ok(text) => ("completed", text),
                Err(err) => {
                    if throttle {
                        view.research_limit = 1;
                    }
                    (
                        "failed",
                        format!(
                            "请主 Agent 直接核查。{}",
                            crate::wecom_sanitize::redact_diagnostic(&friendly_turn_error(&err))
                        ),
                    )
                }
            };
            let row = view
                .research_tasks
                .iter_mut()
                .find(|t| t.id == task.id)
                .ok_or("找不到研究任务")?;
            row.status = status.into();
            run.research.unread.push(task.id.clone());
            run.research.results.insert(task.id, text);
            run.log(&format!(
                "研究{}：{}",
                if status == "completed" {
                    "完成"
                } else {
                    "失败"
                },
                task.goal
            ));
            Ok(())
        })
    }
    fn results(&self, role: Role, args: &Value) -> Result<Value, String> {
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let wait = args["waitSeconds"].as_u64().unwrap_or(0).min(20);
        let deadline = std::time::Instant::now() + Duration::from_secs(wait);
        loop {
            self.check()?;
            let project = project(&self.app, &self.project)?;
            let run = project.run(&self.run)?;
            let tasks = &run.view.execution.research_tasks;
            if let Some(id) = args["id"].as_str() {
                let task = tasks.iter().find(|t| t.id == id).ok_or("未找到研究任务")?;
                if let Some(text) = run.research.results.get(id) {
                    let result = fragment(text, offset);
                    if role == Role::Writer && run.research.unread.iter().any(|s| s == id) {
                        self.edit(|r| {
                            r.research.unread.retain(|s| s != id);
                            Ok(())
                        })?;
                    }
                    return Ok(json!({"task":task,"result":result}));
                }
                if task.status != "interrupted" && std::time::Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
                return Ok(json!(task));
            }
            return Ok(match args["section"].as_str() {
                Some("files") => page(&run.view.files, offset),
                Some("review") => fragment(&run.research.last_blockers, offset),
                Some("diff") => {
                    let path = args["path"].as_str().unwrap_or("");
                    let value = review_diff(run, path, offset)?;
                    if role == Role::Reviewer
                        && value["text"].as_str().is_some_and(|text| !text.is_empty())
                    {
                        self.with_review(|checkpoint| {
                            checkpoint.observation.diffs.insert(path.into());
                            Ok(())
                        })?;
                    }
                    return Ok(value);
                }
                Some("findings") => page(&run.research.findings, offset),
                Some("knowledge") => self.knowledge(&project, run, offset)?,
                Some("coverage") => page(&run.coverage, offset),
                Some("legacy") => fragment(&json!(run.analysis).to_string(), offset),
                Some("previous") => fragment(&run.result_summary, offset),
                _ => {
                    json!({"plan":run.view.execution.research_plan,"tasks":page(tasks,offset),"unread":run.research.unread,"findings":run.research.findings.len(),"legacy":run.analysis.len()})
                }
            });
        }
    }
}

fn replacement_text(
    current: Option<&str>,
    old: Option<&Value>,
    content: &str,
) -> Result<String, String> {
    let Some(old) = old else {
        return Ok(content.into());
    };
    let old = old
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or("替换原文不能为空")?;
    let original = current.ok_or("不存在的文档不能局部替换")?;
    let matches = original.match_indices(old).take(2).count();
    if matches == 1 {
        return Ok(original.replacen(old, content, 1));
    }
    if matches == 0 && original.contains("\r\n") && !old.contains('\r') {
        let old = old.replace('\n', "\r\n");
        if original.match_indices(&old).take(2).count() == 1 {
            return Ok(original.replacen(&old, &content.replace('\n', "\r\n"), 1));
        }
    }
    Err("无法唯一匹配替换原文，请缩小范围或更新全文".into())
}

fn fragment(text: &str, offset: usize) -> Value {
    let part: String = text.chars().skip(offset).take(6000).collect();
    let end = offset.saturating_add(part.chars().count());
    json!({"text":part,"next":(end<text.chars().count()).then_some(end)})
}
fn page<T: Serialize>(items: &[T], offset: usize) -> Value {
    let start = offset.min(items.len());
    let end = (start + 10).min(items.len());
    json!({"items":&items[start..end],"next":(end<items.len()).then_some(end)})
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture_config;
    use super::*;

    #[test]
    fn review_only_reads_changed_files_at_the_checkpoint() {
        let root = std::env::temp_dir().join(format!("review-{}", rand::random::<u64>()));
        let repo = root.join("repo");
        let file = repo.join("doc/topic.md");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let capture =
            || documents::snapshot(repo.to_str().unwrap(), "doc", &root.join("store")).unwrap();
        let mut run = new_run(
            fixture_config("prod"),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        std::fs::write(&file, "before\n").unwrap();
        run.before_documents = Some(capture());
        std::fs::write(&file, format!("{}\ncheckpoint\n", "订单".repeat(3500))).unwrap();
        run.latest_documents = Some(capture());
        std::fs::write(&file, "later\n").unwrap();
        let path = "doc/topic.md";
        assert!(review_diff(&run, path, 0).is_err());
        run.view.files.push(path.into());
        assert!(review_diff(&run, "../topic.md", 0).is_err());
        let first = review_diff(&run, path, 0).unwrap();
        assert!(first["text"].as_str().unwrap().contains("-before"));
        assert_eq!(first["next"], 6000);
        let last = review_diff(&run, path, 6000).unwrap();
        assert!(last["text"].as_str().unwrap().contains("+checkpoint"));
        assert!(last["next"].is_null());
        let checkpoint = ReviewCheckpoint {
            snapshot: run.latest_documents.take().unwrap(),
            excluded_log: None,
            observation: ReviewObservation::default(),
        };
        let mut location = DocumentLocation {
            path: path.into(),
            start_line: 2,
            end_line: 2,
        };
        assert_eq!(
            checkpoint.document(&location).unwrap()["items"][0],
            "2: checkpoint"
        );
        location.end_line = 3;
        assert!(checkpoint.document(&location).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn maintenance_batches_accumulate_until_the_conclusion_changes() {
        let mut findings = Vec::new();
        let mut batch = Finding {
            topic: "注释".into(),
            impact: "maintenance".into(),
            conclusion: "仅更新注释".into(),
            services: vec!["a".into()],
            ..Default::default()
        };
        save_finding(&mut findings, batch.clone());
        batch.services = vec!["b".into()];
        save_finding(&mut findings, batch.clone());
        save_finding(&mut findings, batch.clone());
        assert_eq!(findings[0].services, ["a", "b"]);
        batch.conclusion = "仅格式化".into();
        save_finding(&mut findings, batch.clone());
        assert_eq!(findings[0].services, ["b"]);
        batch.impact = "pending".into();
        save_finding(&mut findings, batch);
        assert_eq!(findings[0].impact, "pending");
    }

    #[test]
    fn project_tools_are_role_scoped() {
        let names = |role, parallel, tracked| {
            definitions(role, parallel, tracked, true)
                .into_iter()
                .map(|tool| tool["name"].as_str().unwrap().to_owned())
                .collect::<HashSet<_>>()
        };
        let reader = names(Role::Reader, true, true);
        assert!(reader.contains("research_results") && reader.contains("service_history"));
        assert!(reader.contains("research_check"));
        assert!(!reader.contains("research_delegate") && !reader.contains("research_findings"));
        assert!(!reader.contains("review_evidence"));
        assert!(!reader.contains("document_write"));
        assert!(!reader.contains("document_sync_portal"));
        let serial = names(Role::Writer, false, false);
        assert!(!serial.contains("research_delegate") && serial.contains("service_file"));
        assert!(!serial.contains("review_evidence"));
        assert!(serial.contains("research_findings"));
        assert!(serial.contains("research_check"));
        assert!(!serial.contains("document_write"));
        assert!(!serial.contains("document_sync_portal"));
        let writer = names(Role::Writer, true, true);
        assert!(writer.contains("document_sync_portal"));
        assert!(
            writer.contains("research_delegate")
                && writer.contains("document_read")
                && writer.contains("document_write")
        );
        let reviewer = names(Role::Reviewer, true, true);
        assert!(reviewer.contains("review_evidence"));
        assert!(!reviewer.contains("research_findings") && !reviewer.contains("research_delegate"));
        assert!(!reviewer.contains("research_check"));
        assert!(!reviewer.contains("document_write"));
        assert!(!reviewer.contains("document_sync_portal"));
    }

    #[test]
    fn builtin_catalog_matches_each_broker_role_and_flag_combination() {
        let catalog = builtin_catalog();
        let names = catalog
            .iter()
            .map(|tool| &tool.name)
            .collect::<HashSet<_>>();
        assert_eq!(names.len(), catalog.len());
        for role in [Role::Writer, Role::Reader, Role::Reviewer] {
            for parallel in [false, true] {
                for (tracked, portal) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    let published = catalog
                        .iter()
                        .filter(|tool| tool.roles.contains(&role))
                        .filter(|tool| match tool.condition {
                            "always" => true,
                            "parallel" => parallel,
                            "tracked" => tracked,
                            "portal" => tracked && portal,
                            other => panic!("unexpected catalog condition {other}"),
                        })
                        .map(|tool| (tool.name.as_str(), tool.description.as_str()))
                        .collect::<BTreeMap<_, _>>();
                    let runtime = definitions(role, parallel, tracked, portal);
                    let offered = runtime
                        .iter()
                        .map(|tool| {
                            (
                                tool["name"].as_str().unwrap(),
                                tool["description"].as_str().unwrap(),
                            )
                        })
                        .collect::<BTreeMap<_, _>>();
                    assert_eq!(
                        published,
                        offered,
                        "{} parallel={parallel} tracked={tracked}",
                        json!(role)
                    );
                }
            }
        }
        let evidence = catalog
            .iter()
            .filter(|tool| tool.group == "evidence")
            .map(|tool| tool.name.as_str())
            .collect::<HashSet<_>>();
        let queries = queries::tools();
        assert_eq!(
            evidence,
            queries
                .iter()
                .map(|tool| tool["name"].as_str().unwrap())
                .collect()
        );
    }

    #[test]
    fn request_bound_accepts_large_document_edits_and_rejects_oversized_requests() {
        let text = "a".repeat(4 * 1024 * 1024);
        let request = json!({"method":"tools/call","params":{"name":"document_write","arguments":{
            "path":"docs/guide.md","oldText":text,"content":text
        }}});
        let size = serde_json::to_vec(&("research.1.key", &request))
            .unwrap()
            .len();
        assert!(validate_request_size(size).is_ok());
        assert!(validate_request_size(MAX_REQUEST_BYTES).is_ok());
        assert_eq!(
            validate_request_size(MAX_REQUEST_BYTES + 1).unwrap_err(),
            REQUEST_TOO_LARGE
        );
    }

    #[test]
    fn partial_document_write_requires_a_unique_match() {
        assert_eq!(
            replacement_text(Some("a\r\nb\r\nc"), Some(&json!("a\nb")), "x\ny").unwrap(),
            "x\r\ny\r\nc"
        );
        assert!(replacement_text(Some("start x x end"), Some(&json!("x")), "y").is_err());
        assert!(replacement_text(Some("actual"), Some(&json!("stale")), "y").is_err());
        assert!(replacement_text(None, Some(&json!("stale")), "y").is_err());
        assert_eq!(replacement_text(None, None, "new").unwrap(), "new");
    }

    #[test]
    fn follow_up_inherits_the_completed_task_and_only_pending_blocks() {
        let mut run = new_run(
            fixture_config("prod"),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        let brief = SceneBrief::default();
        initialize(&mut run, &brief);
        run.view.execution.research_tasks.push(
            serde_json::from_value(json!({
                "id":"old", "goal":"原目标", "status":"running", "services":["orders"]
            }))
            .unwrap(),
        );
        run.research.results.insert("old".into(), "原结论".into());
        let mut follow_up: Task = serde_json::from_value(json!({
            "id":"next", "goal":"追问", "status":"queued", "services":[], "followUpTo":"old"
        }))
        .unwrap();
        assert!(follow_up.goal_for_reader(&run).is_err());
        run.view.execution.research_tasks[0].status = "completed".into();
        let prompt = follow_up.goal_for_reader(&run).unwrap();
        assert!(prompt.contains("原目标") && prompt.contains("原结论") && prompt.contains("追问"));
        assert_eq!(follow_up.services, vec!["orders"]);
        for impact in ["note", "pending"] {
            run.research.findings.push(Finding {
                impact: impact.into(),
                conclusion: "疑点".into(),
                ..Default::default()
            });
        }
        initialize(&mut run, &brief);
        assert_eq!(run.view.execution.pending_count, 1);
        assert!(!maintenance_only(&run));
    }

    #[test]
    fn recovery_reuses_completed_work_only_at_identical_versions() {
        let mut run = new_run(
            fixture_config("prod"),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        let mut brief = SceneBrief {
            sources: vec![SceneSource {
                path: "prod/orders".into(),
                sha: "a".repeat(40),
                ..Default::default()
            }],
            ..Default::default()
        };
        initialize(&mut run, &brief);
        for status in ["completed", "running", "queued"] {
            run.view.execution.research_tasks.push(Task {
                id: status.into(),
                goal: "订单".into(),
                services: vec!["orders".into()],
                status: status.into(),
                follow_up_to: None,
            });
        }
        run.research
            .results
            .insert("completed".into(), "订单结论".into());
        let mut resumed: Run = serde_json::from_value(serde_json::to_value(&run).unwrap()).unwrap();
        initialize(&mut resumed, &brief);
        assert_eq!(resumed.research.results["completed"], "订单结论");
        assert_eq!(
            resumed.view.execution.research_tasks[1].status,
            "interrupted"
        );
        assert_eq!(
            resumed.view.execution.research_tasks[2].status,
            "interrupted"
        );
        brief.sources[0].sha = "b".repeat(40);
        initialize(&mut resumed, &brief);
        assert!(
            resumed.research.results.is_empty() && resumed.view.execution.research_tasks.is_empty()
        );
    }
}
