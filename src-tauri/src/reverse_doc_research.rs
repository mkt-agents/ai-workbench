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
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Records {
    version: String,
    // Scene briefs are released after cleanup. Keep the lower bounds of incremental ranges.
    bases: BTreeMap<String, String>,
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

pub(super) fn delivery(run: &Run) -> Vec<String> {
    if !run
        .research
        .findings
        .iter()
        .any(|f| matches!(f.impact.as_str(), "business" | "maintenance"))
    {
        return run.summaries.clone();
    }
    let mut text = String::from("## 业务更新\n");
    for item in &run.research.findings {
        if !matches!(item.impact.as_str(), "business" | "maintenance") {
            continue;
        }
        let what = if item.impact == "maintenance" {
            "文档维护说明（无业务变化）"
        } else {
            &item.topic
        };
        text.push_str(&format!(
            "- {what}：{}\n",
            item.conclusion.replace(['\r', '\n'], " ")
        ));
    }
    vec![text]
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

fn definitions(writer: bool, parallel: bool, git: bool) -> Vec<Value> {
    let mut tools = queries::tools(git);
    let string = json!({"type":"string"});
    let list = json!({"type":"array","items":string});
    tools.push(json!({"name":"research_results","description":"查询计划和子任务，传 id 取结论，可 waitSeconds 等待。section=files 列最近检查点变更文档，diff 加 path（files 原路径）取本轮快照差异，findings 查发现，coverage 查核验，legacy 查旧笔记，previous 查摘要，knowledge 查项目记忆（仅 reusable=true 可复用）。offset 从 0 或上页 next 开始。",
        "inputSchema":{"type":"object","properties":{"id":string,"section":string,"path":string,"waitSeconds":{"type":"integer"},"offset":{"type":"integer","minimum":0}}}}));
    tools.push(json!({"name":"research_check","description":"只读检查当前文档与研究发现，定位待补证据、未解决问题和未整合任务。可在交付前按需复查。",
        "inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true}}));
    if writer {
        if parallel {
            tools.push(json!({"name":"research_delegate","description":"按需异步委派只读研究。多个独立问题或跨仓链路可连续委派并行核实，简单问题可直接研究。services 为相关仓相对路径。followUpTo 传本轮已完成任务 id 追问，自动附原目标与结论。委派后可继续工作，结束前用 research_results 逐项取回并整合。",
                "inputSchema":{"type":"object","required":["goal"],"properties":{"goal":string,"services":list,"followUpTo":string}}}));
        }
        tools.push(json!({"name":"research_findings","description":"单传 plan 更新计划。按 topic 修订发现，services 为关联仓相对路径。business 逐仓附固定版本证据（工作区相对路径@完整SHA:L起始-L结束），maintenance 可合并多仓说明无业务影响依据（同主题同结论自动合并），pending 标明疑点，解决后按原 topic 修订，note 记录旁注。documents 为关联文档。",
            "inputSchema":{"type":"object","properties":{"plan":string,"topic":string,"impact":{"type":"string","enum":["business","maintenance","pending","note"]},"conclusion":string,"services":list,"evidence":list,"documents":list}}}));
    }
    tools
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
    let mut stream =
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(|_| "项目会话已结束")?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .map_err(|e| e.to_string())?;
    let body = serde_json::to_vec(&json!([key, request])).map_err(|e| e.to_string())?;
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

struct Host {
    app: AppHandle,
    project: String,
    run: String,
    brief: SceneBrief,
    queries: queries::Queries,
    settings: ModelSettings,
    writer: McpServerSpec,
    reader: McpServerSpec,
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
            queries: queries::Queries::new(brief, &run.config),
            settings: settings.clone(),
            writer: spec(),
            reader: spec(),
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
                    let mut read = (&mut socket).take(128 * 1024);
                    if !matches!(
                        tokio::time::timeout(Duration::from_secs(5), read.read_to_end(&mut bytes))
                            .await,
                        Ok(Ok(_))
                    ) {
                        return;
                    }
                    let Ok((token, request)) = serde_json::from_slice::<(String, Value)>(&bytes)
                    else {
                        return;
                    };
                    let writer = key(&host.writer) == Some(token.as_str());
                    if !writer && key(&host.reader) != Some(token.as_str()) {
                        return;
                    }
                    if let Ok(result) =
                        tokio::task::spawn_blocking(move || host.route(writer, &request)).await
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
    if old.impact != "maintenance" || finding.impact != "maintenance"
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
    fn route(self: &Arc<Self>, writer: bool, request: &Value) -> Value {
        let tools = definitions(writer, self.settings.subagents, self.settings.git_tools);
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
                "research_results" => self.results(writer, args),
                "research_findings" => self.record(args),
                "research_check" => {
                    let brief = self.queries.materialize()?;
                    let project = project(&self.app, &self.project)?;
                    self.check()?;
                    scene::research_check(&brief, project.run(&self.run)?)
                }
                _ => self.queries.call(name, args),
            }
        });
        let error = result.is_err();
        let text = result.map(|v| v.to_string()).unwrap_or_else(|e| e);
        json!({"isError":error,"content":[{"type":"text","text":text}]})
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
            Ok(json!({"saved":true}))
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
    fn results(&self, writer: bool, args: &Value) -> Result<Value, String> {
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
                    if writer && run.research.unread.iter().any(|s| s == id) {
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
                Some("diff") => return review_diff(run, args["path"].as_str().unwrap_or(""), offset),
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
        let capture = || documents::snapshot(repo.to_str().unwrap(), "doc", &root.join("store")).unwrap();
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
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn maintenance_batches_accumulate_until_the_conclusion_changes() {
        let mut findings = Vec::new();
        let mut batch = Finding {
            topic: "注释".into(), impact: "maintenance".into(), conclusion: "仅更新注释".into(),
            services: vec!["a".into()], ..Default::default()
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
        let names = |writer, parallel, git| {
            definitions(writer, parallel, git)
                .into_iter()
                .map(|tool| tool["name"].as_str().unwrap().to_owned())
                .collect::<HashSet<_>>()
        };
        let reader = names(false, true, true);
        assert!(reader.contains("research_results") && reader.contains("service_history"));
        assert!(reader.contains("research_check"));
        assert!(!reader.contains("research_delegate") && !reader.contains("research_findings"));
        let serial = names(true, false, false);
        assert!(!serial.contains("research_delegate") && !serial.contains("service_file"));
        assert!(serial.contains("research_findings"));
        assert!(serial.contains("research_check"));
        assert!(names(true, true, true).contains("research_delegate"));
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
        assert!(delivery(&run).is_empty());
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
