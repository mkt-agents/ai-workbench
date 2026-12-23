//! Project-owned documentation jobs write to the selected repository; local snapshots retain diffs.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDateTime, Timelike};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::ai_commands::AIModelConfig;
use crate::git_commands::{git_stdout, resolve_git_workspace};
use crate::reverse_doc_files::{self as documents, Snapshot};
use crate::reverse_doc_git::{self as git, Source, SourceSnapshot};
use crate::reverse_doc_model::{
    self as model, Batch, ModelSession, ModelSettings, SceneBrief, SceneSource,
};
use crate::wecom_docgen::{self, WebhookKind};
use crate::wecom_dsh::{friendly_turn_error, is_transient_turn_error};
use crate::wecom_orchestrator::WecomAgentConfig;

#[path = "reverse_doc_collect.rs"]
mod collect;
#[path = "reverse_doc_queries.rs"]
mod queries;
#[path = "reverse_doc_research.rs"]
pub(crate) mod research;
#[path = "reverse_doc_scene.rs"]
mod scene;
use scene::{progress, Coverage};

const TARGET_BRANCH: &str = "docs/reverse-engineering";
const EVENT: &str = "reverse-doc-updated";
const HISTORY_LIMIT: usize = 30;
const BATCH_FILES: usize = 48;
const BATCH_BYTES: usize = 160_000;
/// 3 = engine-driven scene runs (no host evidence packing).
const BATCH_PLAN_VERSION: u32 = 3;
/// Empty-cursor incremental and reverted-document regeneration scan this many local days.
const INCREMENTAL_LOOKBACK_DAYS: u32 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocumentFreshness {
    Current,
    Reverted,
    Diverged,
}

fn document_freshness(
    repo: &str,
    doc_dir: &str,
    before: &Snapshot,
    latest: &Snapshot,
) -> Result<DocumentFreshness, String> {
    if documents::changed(repo, doc_dir, latest)?.is_empty() {
        return Ok(DocumentFreshness::Current);
    }
    if documents::changed(repo, doc_dir, before)?.is_empty() {
        return Ok(DocumentFreshness::Reverted);
    }
    let missing = documents::missing_created_files(repo, doc_dir, before, latest)?;
    if !missing.is_empty() {
        let latest_changes = documents::changed(repo, doc_dir, latest)?;
        if latest_changes.iter().all(|path| missing.contains(path)) {
            return Ok(DocumentFreshness::Reverted);
        }
    }
    Ok(DocumentFreshness::Diverged)
}

fn default_doc_skill() -> String {
    "reverse-doc".into()
}

fn default_true() -> bool {
    true
}
/// After the first failure, wait these seconds before retry 1/2/3.
const TRANSIENT_BACKOFF_SECS: [u64; 3] = [30, 60, 120];
/// Brief pause after a recovered transient failure before the next batch.
const TRANSIENT_COOLDOWN_SECS: u64 = 15;

#[derive(Default)]
pub(crate) struct Runtime {
    jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    destinations: Mutex<HashSet<String>>,
    scene_model: Mutex<String>,
    references: Mutex<()>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Webhooks {
    wecom: String,
    feishu: String,
    dingtalk: String,
}

impl Webhooks {
    fn test_address(
        &self,
        service: WebhookKind,
        replacement: Option<&str>,
    ) -> Result<String, String> {
        let saved = match service {
            WebhookKind::Wecom => &self.wecom,
            WebhookKind::Feishu => &self.feishu,
            WebhookKind::DingTalk => &self.dingtalk,
        };
        let address = crate::secret_protect::unprotect_secret(replacement.unwrap_or(saved).trim())?;
        if address.trim().is_empty() {
            return Err("请先填写 Webhook 地址".into());
        }
        Ok(address)
    }

    fn configured(&self) -> bool {
        [&self.wecom, &self.feishu, &self.dingtalk]
            .iter()
            .any(|v| !v.is_empty())
    }

    fn protect(&mut self) -> Result<(), String> {
        for value in [&mut self.wecom, &mut self.feishu, &mut self.dingtalk] {
            *value = crate::secret_protect::protect_secret(value.trim())?;
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectConfig {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    workspace_path: String,
    repo_path: String,
    doc_dir: String,
    #[serde(default, skip_serializing)]
    target_branch: String,
    sources: Vec<Source>,
    engine: String,
    model_id: String,
    dsh_model: String,
    dsh_effort: String,
    system_prompt: String,
    quality_prompt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    notice_prompt: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    scene_prompts: BTreeMap<String, String>,
    quality_check: bool,
    /// Harness skill name injected into engine runs (default reverse-doc).
    #[serde(default = "default_doc_skill")]
    doc_skill: String,
    /// Attach enabled MCP servers from the app store.
    #[serde(default = "default_true")]
    mcp_enabled: bool,
    #[serde(default)]
    mcp_server_ids: Vec<String>,
    #[serde(default = "default_true")]
    parallel_analysis: bool,
    #[serde(default = "default_true")]
    auto_repair: bool,
    /// Allow git tools / DSH git MCP during documentation runs.
    #[serde(default = "default_true")]
    git_tools: bool,
    schedule_enabled: bool,
    schedule_time: String,
    cron: String,
    /// After approval, commit the reviewed documents and push to the configured remote.
    #[serde(default)]
    auto_push: bool,
    webhooks: Webhooks,
}

impl ProjectConfig {
    fn fingerprint(&self) -> String {
        // Hash only the serialized settings so run progress never invalidates an open editor.
        let bytes = serde_json::to_vec(self).expect("ProjectConfig contains only JSON values");
        format!("{:x}", Sha256::digest(bytes))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Baseline,
    Incremental,
    Backfill,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
enum BaselineMode {
    /// Business-domain overview across microservices (default).
    #[default]
    Atlas,
    /// Legacy per-file exhaustive baseline.
    Exhaustive,
}

impl BaselineMode {
    fn name(self) -> &'static str {
        match self {
            Self::Atlas => "atlas",
            Self::Exhaustive => "exhaustive",
        }
    }
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Incremental => "incremental",
            Self::Backfill => "backfill",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Baseline => "全量建档",
            Self::Incremental => "增量更新",
            Self::Backfill => "历史补录",
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Request {
    kind: Kind,
    #[serde(default)]
    baseline_mode: BaselineMode,
    start_date: Option<String>,
    end_date: Option<String>,
}

impl Request {
    fn dates(&self) -> Result<(chrono::NaiveDate, chrono::NaiveDate), String> {
        git::date_range(
            self.start_date.as_deref().unwrap_or_default(),
            self.end_date.as_deref().unwrap_or_default(),
        )
    }

    fn date_label(&self, created_at: &str) -> String {
        if self.kind == Kind::Backfill {
            return format!(
                "{} ~ {}",
                self.start_date.as_deref().unwrap_or_default(),
                self.end_date.as_deref().unwrap_or_default()
            );
        }
        created_at.get(..10).unwrap_or(created_at).to_owned()
    }
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Running,
    Draft,
    Completed,
    Failed,
    Cancelled,
    Discarded,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum RunOutcome {
    NoCommits,
    Seeded,
    Unchanged,
    Updated,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum NextAction {
    Generate,
    Repair,
    Verify,
    Deliver,
    Notify,
    Retry,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunView {
    #[serde(flatten)]
    execution: Execution,
    id: String,
    kind: Kind,
    status: Status,
    phase: String,
    detail: String,
    started_at: String,
    finished_at: Option<String>,
    files: Vec<String>,
    base_sha: Option<String>,
    commit_sha: Option<String>,
    push_status: String,
    #[serde(default)]
    protected_document_count: usize,
    notify_status: String,
    completed_batches: usize,
    total_batches: usize,
    skipped_files: usize,
    start_date: Option<String>,
    end_date: Option<String>,
    #[serde(default)]
    source_heads: BTreeMap<String, String>,
    #[serde(default)]
    quality: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quality_review: Option<research::QualityReview>,
    #[serde(default)]
    auto_push: bool,
    #[serde(default)]
    notifications_configured: bool,
    #[serde(default)]
    direct_write: bool,
    #[serde(default)]
    output_directory: Option<String>,
    #[serde(default)]
    completed_files: usize,
    #[serde(default)]
    total_files: usize,
    /// atlas | exhaustive | empty for non-baseline runs
    #[serde(default)]
    baseline_mode: String,
    /// True for scene/engine-driven runs (no host evidence packing).
    #[serde(default)]
    engine_driven: bool,
    /// Incremental started with empty project cursors (HEAD seeded, history not scanned).
    #[serde(default)]
    started_without_cursors: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outcome: Option<RunOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next_action: Option<NextAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    daily_log: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    policy_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_policy: Option<bool>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Run {
    #[serde(default)]
    writer_session: Option<model::WriterCheckpoint>,
    #[serde(default)]
    logs: Vec<String>,
    #[serde(default)]
    analysis: BTreeMap<String, String>,
    #[serde(default)]
    research: research::Records,
    #[serde(default)]
    coverage: Vec<Coverage>,
    #[serde(default)]
    deliveries: BTreeMap<String, String>,
    #[serde(default)]
    result_summary: String,
    #[serde(default)]
    pending_repair: String,
    // Presence marks desktop tasks using the disposition protocol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scene_prompt: Option<String>,
    #[serde(default)]
    structured_quality: bool,
    #[serde(default)]
    tracked_writes: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scene_skill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scene_rules: Option<String>,
    view: RunView,
    request: Request,
    config: ProjectConfig,
    #[serde(default)]
    batches: Vec<Batch>,
    #[serde(default)]
    summaries: Vec<String>,
    #[serde(default)]
    snapshots: Vec<SourceSnapshot>,
    expected_tip: Option<String>,
    checkpoint: Option<String>,
    prepared: bool,
    publishing: bool,
    #[serde(default)]
    cleanup_pending: bool,
    #[serde(default)]
    before_documents: Option<Snapshot>,
    #[serde(default)]
    latest_documents: Option<Snapshot>,
    #[serde(default)]
    delivery_base: Option<git::DeliveryBase>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    protected_documents: BTreeSet<String>,
    #[serde(default)]
    daily_receipt: Option<documents::DailyReceipt>,
    #[serde(default)]
    delivery_detail: String,
    #[serde(default)]
    legacy_destinations: BTreeMap<String, String>,
    #[serde(default)]
    batch_plan_version: u32,
    #[serde(default)]
    notification_body: String,
    /// Engine-driven scene brief (new runs). Legacy packed runs leave this empty.
    #[serde(default)]
    scene_brief: Option<model::SceneBrief>,
    #[serde(default)]
    engine_driven: bool,
    /// Incremental started while project cursors were empty (after reset).
    #[serde(default)]
    started_without_cursors: bool,
}

fn effective_prompt(value: &str, default: &str) -> String {
    if value.trim().is_empty() {
        default.into()
    } else {
        value.into()
    }
}

impl Run {
    fn discard(&mut self) -> Result<(), String> {
        if !matches!(
            self.view.status,
            Status::Draft | Status::Failed | Status::Cancelled
        ) {
            return Err("此任务当前无法结束".into());
        }
        self.view.status = Status::Discarded;
        self.view.phase = "discarded".into();
        self.view.next_action = None;
        self.view.finished_at.get_or_insert_with(now_text);
        let detail = if self.view.direct_write {
            "已结束本次运行，生成的文档保留在仓库目录"
        } else {
            "已结束本次运行，旧草稿已安排清理"
        };
        self.view.detail = detail.into();
        if !self.view.direct_write {
            self.view.files.clear();
        }
        self.cleanup_pending = true;
        self.log(detail);
        Ok(())
    }

    fn portal_enabled(&self) -> bool {
        self.tracked_writes
            && self.structured_quality
            && !self.protects_document(&format!("{}/index.html", self.config.doc_dir))
            && model::portal_requested(
                &self.config.system_prompt,
                self.scene_prompt.as_deref().unwrap_or_default(),
            )
    }

    fn protects_document(&self, path: &str) -> bool {
        let path = path.to_lowercase();
        self.protected_documents.iter().any(|protected| {
            let protected = protected.to_lowercase();
            path == protected
                || path
                    .strip_prefix(&protected)
                    .is_some_and(|suffix| suffix.starts_with('/'))
                || protected
                    .strip_prefix(&path)
                    .is_some_and(|suffix| suffix.starts_with('/'))
        })
    }

    fn check_document_editable(&self, path: &str) -> Result<(), String> {
        if self.protects_document(path) {
            return Err(format!("此路径在运行前已有未提交改动，本轮只读：{path}。请保留原文件，改为更新不冲突的文档。"));
        }
        Ok(())
    }

    fn missing_portal_sync(&self, changed: &[String]) -> bool {
        if !self.portal_enabled() {
            return false;
        }
        let log = self.daily_log_path();
        let path = format!("{}/index.html", self.config.doc_dir);
        changed.iter().any(|file| {
            file.to_ascii_lowercase().ends_with(".md")
                && !log
                    .as_ref()
                    .is_some_and(|log| file.eq_ignore_ascii_case(log))
        }) && !self
            .latest_documents
            .as_ref()
            .is_some_and(|snapshot| snapshot.is_synced_portal(&path))
    }

    fn refresh_notice_prompt(&mut self, config: &ProjectConfig) {
        if self.config.webhooks.configured() && self.config.notice_prompt != config.notice_prompt {
            self.config.notice_prompt.clone_from(&config.notice_prompt);
            // The previous conversation can still contain a different writing brief.
            self.writer_session = None;
        }
    }

    fn capture_policy(&mut self, config: &ProjectConfig, skills: Option<&serde_json::Value>) {
        let kind = scene_kind(&self.request);
        let custom = config
            .scene_prompts
            .get(&kind)
            .filter(|text| !text.trim().is_empty());
        let scene = custom
            .cloned()
            .unwrap_or_else(|| model::default_scene_prompt(&kind).into());
        self.config.system_prompt =
            effective_prompt(&config.system_prompt, model::DEFAULT_SYSTEM_PROMPT);
        let mut digest = Sha256::new();
        let skill =
            model::catalog_skill_section(skills, &engine_workspace(config), &config.doc_skill);
        for part in [&kind, &self.config.system_prompt, &scene, &skill] {
            digest.update(part.as_bytes());
            digest.update([0]);
        }
        digest.update(model::DISPOSITION_RULES.as_bytes());
        if self.structured_quality {
            digest.update(model::STRUCTURED_AUTHOR_RULES.as_bytes());
        }
        let id = format!("{:x}", digest.finalize());
        self.view.policy_id = Some(id[..12].into());
        self.view.custom_policy = Some(custom.is_some());
        self.scene_prompt = Some(scene);
        self.scene_skill = Some(skill);
        self.scene_rules = Some(if self.structured_quality {
            format!(
                "{}\n{}",
                model::DISPOSITION_RULES,
                model::STRUCTURED_AUTHOR_RULES
            )
        } else {
            model::DISPOSITION_RULES.into()
        });
    }

    fn daily_log_path(&self) -> Option<String> {
        (self.request.kind == Kind::Incremental).then(|| {
            let date = self.request.date_label(&self.view.started_at);
            format!("{}/updates/{date}.md", self.config.doc_dir)
        })
    }

    fn has_document_updates(&self) -> bool {
        let daily = self
            .scene_prompt
            .as_ref()
            .and_then(|_| self.daily_log_path());
        self.view.files.iter().any(|path| {
            !daily
                .as_ref()
                .is_some_and(|log| path.eq_ignore_ascii_case(log))
        })
    }

    fn notice_summary(&self) -> &str {
        if self.result_summary.trim().is_empty() {
            self.summaries
                .last()
                .map(String::as_str)
                .unwrap_or_default()
        } else {
            &self.result_summary
        }
    }

    fn should_notify(&self) -> bool {
        if !self.config.webhooks.configured() || !self.has_document_updates() {
            return false;
        }
        !self.engine_driven
            || crate::reverse_doc_notice::has_notice_items(
                self.notice_summary(),
                self.request.kind.name(),
            )
    }

    fn writer_step(&self) -> NextAction {
        if !self.pending_repair.is_empty() {
            NextAction::Repair
        } else if self.view.completed_batches == 0 {
            NextAction::Generate
        } else {
            NextAction::Verify
        }
    }

    fn review_approved(&self) -> bool {
        self.view
            .quality_review
            .as_ref()
            .is_some_and(|review| review.verdict == research::QualityVerdict::Approved)
    }

    fn review_allows_delivery(&self) -> bool {
        self.review_approved()
            || (!self.config.quality_check
                && self
                    .view
                    .quality_review
                    .as_ref()
                    .is_some_and(|review| review.verdict == research::QualityVerdict::Skipped))
    }

    fn skip_review(&mut self) {
        self.view.quality = model::QUALITY_SKIPPED.into();
        self.view.quality_review = Some(research::QualityReview {
            verdict: research::QualityVerdict::Skipped,
            issues: Vec::new(),
            checked_evidence: 0,
            evidence: Vec::new(),
        });
    }

    fn disabled_review_replaces_pending_repair(&self, quality_check: bool) -> bool {
        !quality_check
            && self.structured_quality
            && self.view.completed_batches > 0
            && self
                .view
                .quality_review
                .as_ref()
                .is_some_and(|review| review.verdict == research::QualityVerdict::Blocked)
            && !self.pending_repair.is_empty()
            && self.pending_repair == self.research.last_blockers
    }

    fn ready_to_deliver(&self) -> bool {
        self.view.phase == "publish"
            || self.review_allows_delivery()
            || !self.delivery_detail.is_empty()
    }

    fn can_adopt_documents_for_verification(&self) -> bool {
        if !self.config.quality_check
            || self.tracked_writes
            || self.view.commit_sha.is_some()
            || self.daily_receipt.is_some()
            || self.ready_to_deliver()
        {
            return false;
        }
        if self.scene_prompt.is_some() {
            self.writer_step() == NextAction::Verify
        } else {
            self.view.completed_batches == self.view.total_batches && self.view.phase == "quality"
        }
    }

    fn next_action(&self) -> Option<NextAction> {
        match self.view.status {
            Status::Completed if self.view.notify_status == "fail" => Some(NextAction::Notify),
            Status::Failed | Status::Cancelled if self.ready_to_deliver() => {
                Some(NextAction::Deliver)
            }
            Status::Failed | Status::Cancelled => Some(if self.engine_driven && self.prepared {
                self.writer_step()
            } else {
                NextAction::Retry
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Execution {
    knowledge_hits: usize,
    pending_count: usize,
    session_turns: Vec<SessionTurn>,
    research_tasks: Vec<research::Task>,
    research_plan: String,
    research_limit: usize,
    research_revision: usize,
    finding_count: usize,
    actual_engine: String,
    actual_model: String,
    actual_effort: String,
    error_kind: String,
    repair_count: usize,
    verified_sources: usize,
    required_sources: usize,
    summary: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct SessionTurn {
    phase: String,
    action: String,
    at: String,
    reason: String,
    evidence_count: usize,
    files: usize,
    finished: bool,
}

impl Run {
    fn log(&mut self, detail: &str) {
        if self.logs.len() >= 120 {
            self.logs.remove(0);
        }
        self.logs.push(format!(
            "{}  {}",
            Local::now().format("%H:%M:%S"),
            detail.chars().take(240).collect::<String>()
        ));
    }

    fn unfinished(&self) -> bool {
        matches!(
            self.view.status,
            Status::Running | Status::Draft | Status::Failed | Status::Cancelled
        )
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Project {
    config: ProjectConfig,
    #[serde(default)]
    removed: bool,
    // A cursor belongs to both the actual source repo path and its selected branch.
    cursors: BTreeMap<String, String>,
    #[serde(default)]
    cursor_branches: BTreeMap<String, String>,
    baseline_ready: bool,
    last_slot: Option<NaiveDateTime>,
    runs: Vec<Run>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectView {
    config_fingerprint: String,
    config: ProjectConfig,
    baseline_ready: bool,
    cursors: BTreeMap<String, String>,
    next_run_at: Option<String>,
    runs: Vec<RunView>,
}

impl Project {
    fn new(config: ProjectConfig) -> Self {
        Self {
            config,
            removed: false,
            cursors: BTreeMap::new(),
            cursor_branches: BTreeMap::new(),
            baseline_ready: false,
            last_slot: None,
            runs: Vec::new(),
        }
    }

    fn remove_from_workbench(&mut self) -> Result<(), String> {
        if self
            .runs
            .iter()
            .any(|run| run.view.status == Status::Running)
        {
            return Err("请先停止当前任务，再移除工作区".into());
        }
        self.removed = true;
        self.config.schedule_enabled = false;
        // A pending delivery left by an interrupted app will not run after removal.
        for run in &mut self.runs {
            for status in [&mut run.view.push_status, &mut run.view.notify_status] {
                if status == "pending" {
                    *status = "fail".into();
                }
            }
        }
        Ok(())
    }

    fn restore_to_workbench(&mut self) {
        self.removed = false;
    }

    fn reset_cursors(&mut self) {
        self.cursors.clear();
        self.cursor_branches.clear();
    }

    fn view(self) -> ProjectView {
        let next_run_at = (self.config.schedule_enabled && self.baseline_ready)
            .then(|| next_slot(&self.config, Local::now()))
            .flatten()
            .map(|time| time.format("%Y-%m-%d %H:%M").to_string());
        let quality_check = self.config.quality_check;
        ProjectView {
            config_fingerprint: self.config.fingerprint(),
            config: self.config,
            baseline_ready: self.baseline_ready,
            cursors: self.cursors,
            next_run_at,
            runs: self
                .runs
                .into_iter()
                .map(|run| {
                    let action = match run.next_action() {
                        Some(NextAction::Repair)
                            if run.disabled_review_replaces_pending_repair(quality_check) =>
                        {
                            Some(NextAction::Verify)
                        }
                        action => action,
                    };
                    let mut view = run.view;
                    view.next_action = action;
                    if run.engine_driven {
                        view.engine_driven = true;
                    }
                    if run.started_without_cursors {
                        view.started_without_cursors = true;
                    }
                    view
                })
                .collect(),
        }
    }

    fn run(&self, run_id: &str) -> Result<&Run, String> {
        self.runs
            .iter()
            .find(|r| r.view.id == run_id)
            .ok_or_else(|| "运行记录不存在".into())
    }

    fn run_mut(&mut self, run_id: &str) -> Result<&mut Run, String> {
        self.runs
            .iter_mut()
            .find(|r| r.view.id == run_id)
            .ok_or_else(|| "运行记录不存在".into())
    }
}

fn db_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS reverse_doc_projects (id TEXT PRIMARY KEY, data TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS reverse_doc_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )
    .map_err(|e| e.to_string())
}

fn decode_project(data: String) -> Result<Project, String> {
    serde_json::from_str(&data).map_err(|e| format!("读取文档项目数据失败：{e}"))
}

fn load(conn: &Connection, id: &str) -> Result<Option<Project>, String> {
    conn.query_row(
        "SELECT data FROM reverse_doc_projects WHERE id = ?1",
        [id],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(|e| e.to_string())?
    .map(decode_project)
    .transpose()
}

fn load_all(conn: &Connection) -> Result<Vec<Project>, String> {
    let mut stmt = conn
        .prepare("SELECT data FROM reverse_doc_projects ORDER BY rowid")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.map(|row| decode_project(row.map_err(|e| e.to_string())?))
        .collect()
}

fn load_visible(conn: &Connection) -> Result<Vec<Project>, String> {
    Ok(load_all(conn)?
        .into_iter()
        .filter(|project| !project.removed)
        .collect())
}

fn save(conn: &Connection, project: &Project) -> Result<(), String> {
    let data = serde_json::to_string(project).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO reverse_doc_projects (id, data) VALUES (?1, ?2)
        ON CONFLICT(id) DO UPDATE SET data = excluded.data",
        params![project.config.id, data],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn with_db<T>(
    app: &AppHandle,
    f: impl FnOnce(&Connection) -> Result<T, String>,
) -> Result<T, String> {
    let state = app.state::<crate::DbState>();
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    db_schema(&conn)?;
    scene::migrate_mcp_selection(&conn)?;
    f(&conn)
}

fn project(app: &AppHandle, id: &str) -> Result<Project, String> {
    with_db(app, |conn| {
        load(conn, id)?
            .filter(|project| !project.removed)
            .ok_or_else(|| "文档项目不存在".into())
    })
}

fn change<T>(
    app: &AppHandle,
    id: &str,
    edit: impl FnOnce(&mut Project) -> Result<T, String>,
) -> Result<T, String> {
    let value = with_db(app, |conn| {
        let mut project = load(conn, id)?.ok_or("文档项目不存在")?;
        let value = edit(&mut project)?;
        save(conn, &project)?;
        Ok(value)
    })?;
    let _ = app.emit(EVENT, id);
    Ok(value)
}

fn edit_run<T>(
    app: &AppHandle,
    id: &str,
    run_id: &str,
    edit: impl FnOnce(&mut Run) -> Result<T, String>,
) -> Result<T, String> {
    change(app, id, |project| edit(project.run_mut(run_id)?))
}

fn update_phase(
    app: &AppHandle,
    id: &str,
    run_id: &str,
    phase: &str,
    detail: &str,
) -> Result<(), String> {
    edit_run(app, id, run_id, |run| {
        progress(app, id, run_id, phase, detail, 0, 0);
        run.view.phase = phase.into();
        run.view.detail = detail.into();
        run.log(detail);
        Ok(())
    })
}

fn now_text() -> String {
    Local::now().to_rfc3339()
}

fn for_id(path: &str) -> String {
    let key = if cfg!(windows) {
        path.replace('\\', "/").to_lowercase()
    } else {
        path.to_owned()
    };
    format!("{:x}", Sha256::digest(key.as_bytes()))
}

fn directory_root(path: &str) -> Result<String, String> {
    let path = Path::new(path)
        .canonicalize()
        .map_err(|e| format!("无法读取工作区目录：{e}"))?;
    if !path.is_dir() {
        return Err("工作区路径必须是目录".into());
    }
    let path = if cfg!(windows) {
        crate::git_commands::strip_verbatim_prefix(path)
    } else {
        path
    };
    path.into_os_string()
        .into_string()
        .map_err(|_| "工作区目录包含无效字符".into())
}

fn workspace_contains(workspace: &str, repo: &str) -> bool {
    let normalize = |path: &str| {
        if cfg!(windows) {
            path.replace('\\', "/").to_lowercase()
        } else {
            path.into()
        }
    };
    Path::new(&normalize(repo)).starts_with(normalize(workspace))
}

fn project_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|p| p.to_str())
        .unwrap_or(path)
}

fn default_doc_dir(repo: &str) -> &'static str {
    ["doc", "docs"]
        .into_iter()
        .find(|dir| Path::new(repo).join(dir).is_dir())
        .unwrap_or("doc")
}

fn new_config(path: &str) -> Result<ProjectConfig, String> {
    let (repo_path, branch) = git::inspect(path)?;
    let doc_dir = default_doc_dir(&repo_path);
    let source_branch = if branch == TARGET_BRANCH {
        let upstream = git_stdout(
            &repo_path,
            &[
                "symbolic-ref",
                "--quiet",
                "--short",
                "refs/remotes/origin/HEAD",
            ],
        )
        .ok();
        let preferred = upstream
            .as_deref()
            .and_then(|name| name.strip_prefix("origin/"));
        let candidate = preferred
            .into_iter()
            .chain(["main", "master", "release"])
            .find(|candidate| {
                *candidate != TARGET_BRANCH
                    && git::target_tip(&repo_path, candidate).is_ok_and(|tip| tip.is_some())
            })
            .unwrap_or(&branch)
            .to_owned();
        candidate
    } else {
        branch
    };
    Ok(ProjectConfig {
        id: for_id(&repo_path),
        name: project_name(&repo_path).into(),
        workspace_path: String::new(),
        sources: vec![Source {
            path: repo_path.clone(),
            branch: source_branch,
        }],
        repo_path,
        doc_dir: doc_dir.into(),
        target_branch: String::new(),
        engine: "tianji".into(),
        model_id: String::new(),
        dsh_model: String::new(),
        dsh_effort: String::new(),
        system_prompt: String::new(),
        quality_prompt: String::new(),
        notice_prompt: String::new(),
        scene_prompts: BTreeMap::new(),
        quality_check: true,
        doc_skill: default_doc_skill(),
        mcp_enabled: true,
        mcp_server_ids: Vec::new(),
        parallel_analysis: true,
        auto_repair: true,
        git_tools: true,
        schedule_enabled: false,
        schedule_time: "23:00".into(),
        cron: String::new(),
        auto_push: false,
        webhooks: Webhooks::default(),
    })
}

fn normalize_doc_dir(repo: &str, value: &str) -> Result<String, String> {
    let input = value.trim().replace('\\', "/");
    let root = repo.replace('\\', "/");
    let relative = if Path::new(&input).is_absolute() {
        Path::new(&input)
            .strip_prefix(&root)
            .map_err(|_| "文档目录必须位于文档仓内")?
            .to_str()
            .ok_or("文档目录不是有效路径")?
    } else {
        input.as_str()
    };
    let parts: Vec<_> = relative.trim_end_matches('/').split('/').collect();
    if !model::relative_path(relative.trim_end_matches('/'))
        || model::reserved_evidence_directory(parts[0])
    {
        return Err("请填写仓库内的文档相对目录（例如 doc）".into());
    }
    Ok(parts.join("/"))
}

fn normalize_config(config: ProjectConfig) -> Result<ProjectConfig, String> {
    normalize_config_for_save(config, None, &mut LiveConfigRepositories)
}

/// Narrow IO seam: saves of ordinary settings must not start Git processes.
trait ConfigRepositories {
    fn root(&mut self, path: &str) -> Result<String, String>;
    fn branch(&mut self, path: &str) -> Result<String, String>;
    fn validate_branch(&mut self, path: &str, branch: &str) -> Result<(), String>;
}

struct LiveConfigRepositories;

impl ConfigRepositories for LiveConfigRepositories {
    fn root(&mut self, path: &str) -> Result<String, String> {
        git::repo_root(path)
    }

    fn branch(&mut self, path: &str) -> Result<String, String> {
        let (root, branch) = git::inspect(path)?;
        git::check_repo_root(path, &root)?;
        Ok(branch)
    }

    fn validate_branch(&mut self, path: &str, branch: &str) -> Result<(), String> {
        git_stdout(path, &["check-ref-format", "--branch", branch])?;
        if git::target_tip(path, branch)?.is_none() {
            return Err(format!("找不到来源分支 {branch}（{path}）"));
        }
        Ok(())
    }
}

fn normalize_config_for_save(
    mut config: ProjectConfig,
    previous: Option<&ProjectConfig>,
    repos: &mut impl ConfigRepositories,
) -> Result<ProjectConfig, String> {
    // Reuse unchanged settings, but only cache live lookups for changed entries.
    // A saved document root can also be a source whose branch has just changed.
    let previous = previous.filter(|old| old.workspace_path == config.workspace_path);
    let mut roots = HashMap::<String, String>::new();
    let mut resolve = |path: &str, repos: &mut dyn ConfigRepositories| -> Result<String, String> {
        if let Some(root) = roots.get(path) {
            return Ok(root.clone());
        }
        let root = repos.root(path)?;
        if previous.is_some() {
            git::check_repo_root(path, &root)?;
        }
        roots.insert(path.to_owned(), root.clone());
        roots.insert(root.clone(), root.clone());
        Ok(root)
    };
    let root = if previous.is_some_and(|old| old.repo_path == config.repo_path) {
        config.repo_path.clone()
    } else {
        resolve(&config.repo_path, repos)?
    };
    config.repo_path = root.clone();
    if !config.workspace_path.is_empty() {
        if previous.is_none() {
            config.workspace_path = directory_root(&config.workspace_path)?;
        }
        if !workspace_contains(&config.workspace_path, &root) {
            return Err("文档仓必须位于所选工作区内".into());
        }
    }
    let identity = if config.workspace_path.is_empty() {
        &root
    } else {
        &config.workspace_path
    };
    config.id = for_id(identity);
    config.name = config.name.trim().to_owned();
    if config.name.is_empty() {
        config.name = project_name(identity).to_owned();
    }
    config.doc_dir = normalize_doc_dir(&root, &config.doc_dir)?;
    config.target_branch.clear();
    if config.sources.is_empty() {
        config.sources.push(Source {
            path: root,
            branch: String::new(),
        });
    }
    let mut seen = HashSet::new();
    for source in &mut config.sources {
        source.branch = source.branch.trim().to_owned();
        let unchanged = !source.branch.is_empty()
            && previous.is_some_and(|old| {
                old.sources
                    .iter()
                    .any(|item| item.path == source.path && item.branch == source.branch)
            });
        if !unchanged {
            source.path = resolve(&source.path, repos)?;
        }
        if !config.workspace_path.is_empty()
            && !workspace_contains(&config.workspace_path, &source.path)
        {
            return Err(format!("来源仓必须位于所选工作区内：{}", source.path));
        }
        if !seen.insert(for_id(&source.path)) {
            return Err(format!("同一来源仓只能选择一次：{}", source.path));
        }
        if !unchanged {
            if source.branch.is_empty() {
                source.branch = repos.branch(&source.path)?;
            }
            repos.validate_branch(&source.path, &source.branch)?;
        }
    }
    if !matches!(config.engine.as_str(), "tianji" | "dsh") {
        return Err("请选择天玑或 DeepSeek Harness".into());
    }
    config.doc_skill = {
        let name = config.doc_skill.trim();
        if name.is_empty() {
            default_doc_skill()
        } else {
            name.to_owned()
        }
    };
    config.system_prompt =
        model::normalize_prompt_override(&config.system_prompt, model::DEFAULT_SYSTEM_PROMPT);
    config.quality_prompt =
        model::normalize_prompt_override(&config.quality_prompt, model::DEFAULT_QUALITY_PROMPT);
    config.notice_prompt =
        model::normalize_prompt_override(&config.notice_prompt, model::DEFAULT_NOTICE_PROMPT);
    config.scene_prompts.retain(|kind, text| {
        let default = model::default_scene_prompt(kind);
        *text = model::normalize_prompt_override(text, default);
        !default.is_empty() && !text.is_empty()
    });
    config.schedule_time = config.schedule_time.trim().into();
    if crate::daily_schedule::parse_hhmm(&config.schedule_time).is_none() {
        return Err("每日运行时间无效".into());
    }
    config.cron = config.cron.trim().into();
    if !config.cron.is_empty() {
        validate_cron(&config.cron)?;
    }
    config.webhooks.protect()?;
    Ok(config)
}

fn time_on(date: chrono::NaiveDate, time: &str) -> Option<NaiveDateTime> {
    let minutes = crate::daily_schedule::parse_hhmm(time)?;
    date.and_hms_opt(minutes / 60, minutes % 60, 0)
}

fn validate_cron(cron: &str) -> Result<(), String> {
    let fields: Vec<_> = cron.split_whitespace().collect();
    if fields.len() != 5 {
        return Err("Cron 表达式须包含分、时、日、月、周五段".into());
    }
    for (index, field) in fields.into_iter().enumerate() {
        for alternative in field.split(',') {
            if alternative.is_empty() {
                return Err("Cron 表达式含空项".into());
            }
            let mut single = ["*"; 5];
            single[index] = alternative;
            wecom_docgen::cron_matches(&single.join(" "), Local::now())?;
        }
    }
    Ok(())
}

fn latest_slot(time: &str, cron: &str, now: DateTime<Local>) -> Option<NaiveDateTime> {
    if cron.is_empty() {
        let today = time_on(now.date_naive(), time)?;
        return if now.naive_local() >= today {
            Some(today)
        } else {
            time_on(now.date_naive().pred_opt()?, time)
        };
    }
    let minute = now.with_second(0)?.with_nanosecond(0)?;
    // A full leap-year cycle covers even annual schedules on February 29; skip whole days first.
    find_cron_slot(cron, minute, -1)
}

fn next_slot(config: &ProjectConfig, now: DateTime<Local>) -> Option<NaiveDateTime> {
    if config.cron.is_empty() {
        let today = time_on(now.date_naive(), &config.schedule_time)?;
        return if now.naive_local() < today {
            Some(today)
        } else {
            time_on(now.date_naive().succ_opt()?, &config.schedule_time)
        };
    }
    let minute = now.with_second(0)?.with_nanosecond(0)? + chrono::Duration::minutes(1);
    find_cron_slot(&config.cron, minute, 1)
}

fn find_cron_slot(cron: &str, start: DateTime<Local>, direction: i64) -> Option<NaiveDateTime> {
    use chrono::TimeZone;
    let fields: Vec<_> = cron.split_whitespace().collect();
    if fields.len() != 5 {
        return None;
    }
    let calendar = format!("* * {} {} {}", fields[2], fields[3], fields[4]);
    let mut day = start.date_naive();
    for offset in 0..=1462 {
        let noon = Local
            .from_local_datetime(&day.and_hms_opt(12, 0, 0)?)
            .earliest();
        if noon.is_some_and(|at| wecom_docgen::cron_matches(&calendar, at).unwrap_or(false)) {
            let bound = start.hour() * 60 + start.minute();
            for slot in 0..1440 {
                let minute = if direction < 0 { 1439 - slot } else { slot };
                if offset == 0
                    && ((direction < 0 && minute > bound) || (direction > 0 && minute < bound))
                {
                    continue;
                }
                let ts = day.and_hms_opt(minute / 60, minute % 60, 0)?;
                if Local
                    .from_local_datetime(&ts)
                    .earliest()
                    .is_some_and(|at| wecom_docgen::cron_matches(cron, at).unwrap_or(false))
                {
                    return Some(ts);
                }
            }
        }
        day = if direction < 0 {
            day.pred_opt()?
        } else {
            day.succ_opt()?
        };
    }
    None
}

fn advance_cursors(
    cursors: &mut BTreeMap<String, String>,
    kind: Kind,
    heads: &BTreeMap<String, String>,
) {
    if kind != Kind::Backfill {
        cursors.extend(heads.clone());
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PromptDefaults {
    system_prompt: &'static str,
    quality_prompt: &'static str,
    notice_prompt: &'static str,
    scene_prompts: BTreeMap<&'static str, &'static str>,
}

#[tauri::command]
pub(crate) fn reverse_doc_prompt_defaults() -> PromptDefaults {
    PromptDefaults {
        system_prompt: model::DEFAULT_SYSTEM_PROMPT,
        quality_prompt: model::DEFAULT_QUALITY_PROMPT,
        notice_prompt: model::DEFAULT_NOTICE_PROMPT,
        scene_prompts: model::SCENE_PROMPTS.into_iter().collect(),
    }
}

#[tauri::command]
pub(crate) async fn reverse_doc_test_webhook(
    app: AppHandle,
    project_id: String,
    service: WebhookKind,
    url: Option<String>,
    request_id: String,
) -> Result<(), String> {
    let _guard = crate::cancellation::CancelGuard::new(&request_id);
    let config = project(&app, &project_id)?.config;
    let address = config.webhooks.test_address(service, url.as_deref())?;
    let _ = app.emit(
        "reverse-doc-webhook-progress",
        serde_json::json!({ "requestId": request_id }),
    );
    let message = format!(
        "✅ AI Workbench Webhook 检测\n\n项目「{}」的发布通知通道可用。\n\n检测时间：{}",
        config.name,
        Local::now().format("%Y-%m-%d %H:%M:%S")
    );
    let send = wecom_docgen::send_webhook_kind(service, &address, &message);
    tokio::pin!(send);
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(100));
    loop {
        tokio::select! {
            biased;
            _ = interval.tick() => {
                if crate::cancellation::is_cancelled(&request_id) {
                    return Err("Webhook 检测已取消".into());
                }
            }
            result = &mut send => return result,
        }
    }
}

#[tauri::command]
pub(crate) async fn reverse_doc_inspect(path: String) -> Result<ProjectConfig, String> {
    tokio::task::spawn_blocking(move || new_config(&path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn reverse_doc_projects(app: AppHandle) -> Result<Vec<ProjectView>, String> {
    Ok(with_db(&app, load_visible)?
        .into_iter()
        .map(Project::view)
        .collect())
}

#[tauri::command]
pub(crate) async fn reverse_doc_details(
    app: AppHandle,
    project_id: String,
    run_id: String,
) -> Result<serde_json::Value, String> {
    Ok(scene::details(project(&app, &project_id)?.run(&run_id)?))
}

#[tauri::command]
pub(crate) async fn reverse_doc_preflight(
    app: AppHandle,
    project_id: String,
) -> Result<String, String> {
    let cfg = project(&app, &project_id)?.config;
    scene::preflight(&app, &cfg).await.map(|(_, name)| name)
}

#[tauri::command]
pub(crate) async fn reverse_doc_schedule_preview(
    schedule_time: String,
    cron: String,
) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || scene::schedule_preview(schedule_time, cron))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn reverse_doc_dsh_models(
    path: String,
    refresh: bool,
) -> Result<crate::wecom_dsh::DshModelCatalog, String> {
    static CATALOG_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let workspace = tokio::task::spawn_blocking(move || {
        let root = PathBuf::from(&path);
        if root.is_dir() {
            Ok(path)
        } else {
            git::repo_root(&path)
        }
    })
    .await
    .map_err(|error| error.to_string())??;
    let _lease = CATALOG_LOCK.lock().await;
    let engine = crate::wecom_dsh::DshEngine::with_tag("reverse-doc-catalog");
    engine
        .configure(
            crate::wecom_dsh::Tier::Read,
            workspace,
            String::new(),
            String::new(),
        )
        .await;
    if !refresh {
        if let Some(catalog) = engine.cached_models().await {
            return Ok(catalog);
        }
    }
    let result = match engine.ensure_ready().await {
        Ok(()) => engine.models(refresh).await,
        Err(error) => Err(error),
    };
    engine.stop().await;
    result
}

#[tauri::command]
pub(crate) async fn reverse_doc_add(app: AppHandle, path: String) -> Result<ProjectView, String> {
    let root = tokio::task::spawn_blocking(move || git::repo_root(&path))
        .await
        .map_err(|err| err.to_string())??;
    let id = for_id(&root);
    let view = match with_db(&app, |conn| load(conn, &id))? {
        Some(project) if !project.removed => project.view(),
        Some(_) => change(&app, &id, |project| {
            project.restore_to_workbench();
            Ok(project.clone().view())
        })?,
        None => {
            let config = tokio::task::spawn_blocking(move || new_config(&root))
                .await
                .map_err(|err| err.to_string())??;
            with_db(&app, |conn| {
                if let Some(project) = load(conn, &id)? {
                    if project.removed {
                        return Err("此工作区刚被移除，请重新添加".into());
                    }
                    return Ok(project.view());
                }
                let project = Project::new(config);
                save(conn, &project)?;
                Ok(project.view())
            })?
        }
    };
    let _ = app.emit(EVENT, id);
    Ok(view)
}

fn hide_unused_children(
    conn: &Connection,
    group: &ProjectConfig,
    dirs: &HashMap<String, String>,
) -> Result<(), String> {
    for source in &group.sources {
        let id = for_id(&source.path);
        if id == group.id {
            continue;
        }
        let Some(mut child) = load(conn, &id)? else {
            continue;
        };
        let cfg = &child.config;
        if child.removed
            || child.baseline_ready
            || !child.runs.is_empty()
            || !child.cursors.is_empty()
            || !cfg.workspace_path.is_empty()
            || cfg.name != project_name(&source.path)
            || dirs.get(&source.path) != Some(&cfg.doc_dir)
            || cfg.sources.len() != 1
            || cfg.sources[0].path != source.path
            || cfg.sources[0].branch != source.branch
            || cfg.engine != "tianji"
            || !cfg.model_id.is_empty()
            || !cfg.dsh_model.is_empty()
            || !cfg.dsh_effort.is_empty()
            || !cfg.system_prompt.is_empty()
            || !cfg.quality_prompt.is_empty()
            || !cfg.quality_check
            || cfg.schedule_enabled
            || cfg.schedule_time != "23:00"
            || !cfg.cron.is_empty()
            || cfg.webhooks.configured()
        {
            continue;
        }
        child.remove_from_workbench()?;
        save(conn, &child)?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn reverse_doc_add_group(
    app: AppHandle,
    path: String,
    source_paths: Vec<String>,
    target_repo: String,
) -> Result<ProjectView, String> {
    let root = tokio::task::spawn_blocking(move || directory_root(&path))
        .await
        .map_err(|e| e.to_string())??;
    let id = for_id(&root);
    if let Some(view) = with_db(&app, |conn| restore_existing_group(conn, &id))? {
        let _ = app.emit(EVENT, id);
        return Ok(view);
    }
    let (config, default_dirs) =
        tokio::task::spawn_blocking(move || group_config(root, source_paths, target_repo))
            .await
            .map_err(|e| e.to_string())??;
    let view = with_db(&app, |conn| {
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let view = if let Some(view) = restore_existing_group(&tx, &config.id)? {
            view
        } else {
            let group = Project::new(config);
            save(&tx, &group)?;
            hide_unused_children(&tx, &group.config, &default_dirs)?;
            group.view()
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(view)
    })?;
    let _ = app.emit(EVENT, id);
    Ok(view)
}

fn restore_existing_group(conn: &Connection, id: &str) -> Result<Option<ProjectView>, String> {
    let Some(mut project) = load(conn, id)? else {
        return Ok(None);
    };
    if project.removed {
        project.restore_to_workbench();
        save(conn, &project)?;
    }
    Ok(Some(project.view()))
}

fn group_config(
    root: String,
    paths: Vec<String>,
    target: String,
) -> Result<(ProjectConfig, HashMap<String, String>), String> {
    if paths.is_empty() {
        return Err("请至少选择一个来源仓库".into());
    }
    let target = git::repo_root(&target)?;
    let mut members = paths
        .into_iter()
        .map(|path| new_config(&path).map_err(|e| format!("{path}：{e}")))
        .collect::<Result<Vec<_>, _>>()?;
    let doc_index = members
        .iter()
        .position(|item| item.repo_path == target)
        .ok_or("请从已选仓库中选择文档仓")?;
    let mut config = members[doc_index].clone();
    let dirs = members
        .iter()
        .map(|item| (item.repo_path.clone(), item.doc_dir.clone()))
        .collect();
    config.id = for_id(&root);
    config.name = project_name(&root).into();
    config.workspace_path = root;
    config.sources = members
        .iter_mut()
        .flat_map(|item| std::mem::take(&mut item.sources))
        .collect();
    let mut seen = HashSet::new();
    for source in &config.sources {
        if !workspace_contains(&config.workspace_path, &source.path)
            || !seen.insert(for_id(&source.path))
        {
            return Err(format!("来源仓重复或位于所选工作区之外：{}", source.path));
        }
    }
    Ok((config, dirs))
}

#[tauri::command]
pub(crate) async fn reverse_doc_remove(app: AppHandle, project_id: String) -> Result<(), String> {
    let _guard = acquire(&app, &project_id)?;
    change(&app, &project_id, Project::remove_from_workbench)
}

/// Clear incremental collection checkpoints so the next incremental run
/// treats sources as having no prior tip. Baseline readiness is kept.
#[tauri::command]
pub(crate) async fn reverse_doc_reset_cursors(
    app: AppHandle,
    project_id: String,
) -> Result<ProjectView, String> {
    let _guard = acquire(&app, &project_id)?;
    change(&app, &project_id, |project| {
        if project.removed {
            return Err("工作区已移除，请重新添加后再重置采集点".into());
        }
        if project.runs.iter().any(Run::unfinished) {
            return Err("请先处理当前运行，再重置采集点".into());
        }
        project.reset_cursors();
        Ok(project.clone().view())
    })
}

/// A missing fingerprint is valid only for a new project.
fn load_for_save(
    conn: &Connection,
    id: &str,
    expected: Option<&str>,
) -> Result<Option<Project>, String> {
    let project = load(conn, id)?;
    if project.as_ref().is_some_and(|project| project.removed) {
        return Err("工作区已移除，请重新添加后再修改设置".into());
    }
    let actual = project.as_ref().map(|project| project.config.fingerprint());
    if actual.as_deref() != expected {
        return Err(
            "[REVERSE_DOC_SETTINGS_CHANGED] 项目设置已发生变化，请关闭并重新打开设置后重试".into(),
        );
    }
    Ok(project)
}

#[tauri::command]
pub(crate) async fn reverse_doc_save(
    app: AppHandle,
    config: ProjectConfig,
    expected_fingerprint: Option<String>,
) -> Result<ProjectView, String> {
    let expected = expected_fingerprint.as_deref();
    let previous = with_db(&app, |conn| {
        Ok(load_for_save(conn, &config.id, expected)?.map(|project| project.config))
    })?;
    let config = tokio::task::spawn_blocking(move || {
        normalize_config_for_save(config, previous.as_ref(), &mut LiveConfigRepositories)
    })
    .await
    .map_err(|e| e.to_string())??;
    let id = config.id.clone();
    let view = with_db(&app, |conn| commit_config(conn, config, expected))?;
    let _ = app.emit(EVENT, id);
    Ok(view)
}

/// Called under the DB mutex only after all repository IO has completed.
fn commit_config(
    conn: &Connection,
    config: ProjectConfig,
    expected: Option<&str>,
) -> Result<ProjectView, String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let latest = load_for_save(&tx, &config.id, expected)?;
    let mut current = latest.unwrap_or_else(|| Project::new(config.clone()));
    let destination_changed =
        current.config.repo_path != config.repo_path || current.config.doc_dir != config.doc_dir;
    let sources_changed = current.config.sources.len() != config.sources.len()
        || current
            .config
            .sources
            .iter()
            .zip(&config.sources)
            .any(|(old, new)| old.path != new.path || old.branch != new.branch);
    if (destination_changed || sources_changed) && current.runs.iter().any(Run::unfinished) {
        return Err("请先处理当前运行，再更改来源仓、文档仓或目录".into());
    }
    if destination_changed {
        current.baseline_ready = false;
        current.cursors.clear();
        current.cursor_branches.clear();
    }
    for source in &current.config.sources {
        if !config
            .sources
            .iter()
            .any(|next| next.path == source.path && next.branch == source.branch)
        {
            current.cursors.remove(&source.path);
            current.cursor_branches.remove(&source.path);
        }
    }
    if (!current.config.schedule_enabled && config.schedule_enabled)
        || current.config.schedule_time != config.schedule_time
        || current.config.cron != config.cron
    {
        current.last_slot = Some(Local::now().naive_local());
    }
    current.config = config;
    save(&tx, &current)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(current.view())
}

#[tauri::command]
pub(crate) async fn reverse_doc_context(
    app: AppHandle,
    scene_model_id: String,
    legacy: Option<ProjectConfig>,
) -> Result<(), String> {
    let runtime = app.state::<Runtime>();
    *runtime.scene_model.lock().map_err(|e| e.to_string())? = scene_model_id;
    let Some(mut legacy) = legacy else {
        return Ok(());
    };
    let migrated = with_db(&app, |conn| {
        conn.query_row(
            "SELECT value FROM reverse_doc_meta WHERE key = 'legacy_import'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map(|v| v.is_some())
        .map_err(|e| e.to_string())
    })?;
    if migrated {
        return Ok(());
    }
    let legacy = tokio::task::spawn_blocking(move || {
        let old_root = legacy.repo_path.clone();
        let doc_repo = resolve_git_workspace(&old_root, &legacy.doc_dir)?;
        if doc_repo != old_root
            && !Path::new(&legacy.doc_dir).is_absolute()
            && Path::new(&old_root).join(&legacy.doc_dir).is_dir()
        {
            legacy.doc_dir = Path::new(&old_root)
                .join(&legacy.doc_dir)
                .to_string_lossy()
                .into_owned();
        }
        legacy.repo_path = doc_repo;
        normalize_config(legacy)
    })
    .await
    .map_err(|e| e.to_string())??;
    let id = legacy.id.clone();
    with_db(&app, |conn| {
        if load(conn, &id)?.is_none() {
            save(conn, &Project::new(legacy))?;
        }
        conn.execute(
            "INSERT OR IGNORE INTO reverse_doc_meta (key, value) VALUES ('legacy_import', ?1)",
            [&id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })?;
    let _ = app.emit(EVENT, id);
    Ok(())
}

fn new_run(config: ProjectConfig, request: Request) -> Run {
    Run {
        writer_session: None,
        view: RunView {
            execution: Execution::default(),
            id: format!("{:032x}", rand::random::<u128>()),
            kind: request.kind,
            status: Status::Running,
            phase: "collect".into(),
            detail: "正在确定来源仓版本和采集范围".into(),
            started_at: now_text(),
            finished_at: None,
            files: Vec::new(),
            base_sha: None,
            commit_sha: None,
            push_status: "not-run".into(),
            protected_document_count: 0,
            notify_status: "not-run".into(),
            completed_batches: 0,
            total_batches: 0,
            skipped_files: 0,
            start_date: request.start_date.clone(),
            end_date: request.end_date.clone(),
            source_heads: BTreeMap::new(),
            quality: String::new(),
            quality_review: None,
            auto_push: config.auto_push,
            notifications_configured: config.webhooks.configured(),
            direct_write: true,
            completed_files: 0,
            total_files: 0,
            baseline_mode: if request.kind == Kind::Baseline {
                request.baseline_mode.name().into()
            } else {
                String::new()
            },
            engine_driven: true,
            started_without_cursors: false,
            outcome: None,
            next_action: None,
            daily_log: None,
            policy_id: None,
            custom_policy: None,
            output_directory: Some(
                Path::new(&config.repo_path)
                    .join(&config.doc_dir)
                    .to_string_lossy()
                    .into_owned(),
            ),
        },
        request,
        config,
        batches: Vec::new(),
        summaries: Vec::new(),
        snapshots: Vec::new(),
        expected_tip: None,
        checkpoint: None,
        prepared: false,
        publishing: false,
        cleanup_pending: false,
        before_documents: None,
        latest_documents: None,
        delivery_base: None,
        protected_documents: BTreeSet::new(),
        daily_receipt: None,
        delivery_detail: String::new(),
        legacy_destinations: BTreeMap::new(),
        batch_plan_version: BATCH_PLAN_VERSION,
        notification_body: String::new(),
        result_summary: String::new(),
        pending_repair: String::new(),
        scene_prompt: None,
        structured_quality: false,
        tracked_writes: false,
        scene_skill: None,
        scene_rules: None,
        logs: Vec::new(),
        analysis: BTreeMap::new(),
        research: research::Records::default(),
        deliveries: BTreeMap::new(),
        coverage: Vec::new(),
        scene_brief: None,
        engine_driven: true,
        started_without_cursors: false,
    }
}

fn acquire(app: &AppHandle, project_id: &str) -> Result<JobGuard, String> {
    let state = app.state::<Runtime>();
    let mut jobs = state.jobs.lock().map_err(|e| e.to_string())?;
    if jobs.contains_key(project_id) {
        return Err("此项目已有运行中的任务".into());
    }
    let cfg = project(app, project_id)?.config;
    let destination = for_id(&cfg.repo_path);
    let mut destinations = state.destinations.lock().map_err(|e| e.to_string())?;
    if !destinations.insert(destination.clone()) {
        return Err("另一个工作区正在写入同一文档仓库，请稍后重试".into());
    }
    let flag = Arc::new(AtomicBool::new(false));
    jobs.insert(project_id.to_owned(), flag.clone());
    Ok(JobGuard {
        app: app.clone(),
        id: project_id.into(),
        flag,
        destination,
    })
}

struct JobGuard {
    app: AppHandle,
    id: String,
    flag: Arc<AtomicBool>,
    destination: String,
}

impl JobGuard {
    fn terminal<T>(&self, edit: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let state = self.app.state::<Runtime>();
        let mut jobs = state.jobs.lock().map_err(|e| e.to_string())?;
        let result = edit()?;
        jobs.remove(&self.id);
        if let Ok(mut destinations) = state.destinations.lock() {
            destinations.remove(&self.destination);
        }
        Ok(result)
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        if let Ok(mut jobs) = self.app.state::<Runtime>().jobs.lock() {
            if jobs
                .get(&self.id)
                .is_some_and(|flag| Arc::ptr_eq(flag, &self.flag))
            {
                jobs.remove(&self.id);
                if let Ok(mut destinations) = self.app.state::<Runtime>().destinations.lock() {
                    destinations.remove(&self.destination);
                }
            }
        }
    }
}

fn start(
    app: AppHandle,
    id: String,
    request: Request,
    slot: Option<NaiveDateTime>,
) -> Result<String, String> {
    if request.kind == Kind::Backfill {
        request.dates()?;
    }
    let guard = acquire(&app, &id)?;
    let skills = with_db(&app, crate::im_workspace::load)?;
    let run_id = change(&app, &id, |project| {
        if project.removed {
            return Err("工作区已移除，请重新添加".into());
        }
        if project.runs.iter().any(Run::unfinished) {
            return Err("请先处理当前草稿或失败任务".into());
        }
        if matches!(request.kind, Kind::Incremental | Kind::Backfill) && !project.baseline_ready {
            return Err("请先完成概览或完整基线".into());
        }
        if let Some(slot) = slot {
            if !project.config.schedule_enabled
                || project.last_slot.is_some_and(|last| last >= slot)
            {
                return Err("此计划已关闭或已执行".into());
            }
            project.last_slot = Some(slot);
        }
        let mut run = new_run(project.config.clone(), request);
        run.structured_quality = true;
        run.tracked_writes = true;
        run.capture_policy(&project.config, skills.as_ref());
        run.config.quality_prompt = effective_prompt(
            &project.config.quality_prompt,
            model::DEFAULT_QUALITY_PROMPT,
        );
        let run_id = run.view.id.clone();
        project.runs.insert(0, run);
        let mut index = 0;
        project.runs.retain(|run| {
            index += 1;
            index <= HISTORY_LIMIT || run.cleanup_pending
        });
        Ok(run_id)
    })?;
    spawn_job(guard, run_id.clone());
    Ok(run_id)
}

#[tauri::command]
pub(crate) async fn reverse_doc_start(
    app: AppHandle,
    project_id: String,
    request: Request,
) -> Result<String, String> {
    start(app, project_id, request, None)
}

fn spawn_job(guard: JobGuard, run_id: String) {
    tauri::async_runtime::spawn(async move {
        if let Err(error) = run_job(&guard, &run_id).await {
            let status = if guard.flag.load(Ordering::Acquire) {
                Status::Cancelled
            } else {
                Status::Failed
            };
            let result = guard.terminal(|| {
                edit_run(&guard.app, &guard.id, &run_id, |run| {
                    research::interrupt(run);
                    run.view.status = status;
                    if status == Status::Failed {
                        run.view.execution.error_kind =
                            scene::failure_kind(&run.view.phase, &error).into();
                    }
                    run.log(&error);
                    run.view.detail = error;
                    run.view.finished_at = Some(now_text());
                    Ok(())
                })
            });
            if let Err(e) = result {
                eprintln!("[reverse-doc] save failed job: {e}");
            }
        }
    });
}

#[tauri::command]
pub(crate) async fn reverse_doc_retry(
    app: AppHandle,
    project_id: String,
    run_id: String,
) -> Result<(), String> {
    let guard = acquire(&app, &project_id)?;
    let saved = project(&app, &project_id)?;
    let prior = saved.run(&run_id)?;
    let skills = if matches!(
        prior.next_action(),
        Some(NextAction::Generate | NextAction::Repair | NextAction::Retry)
    ) && prior.scene_prompt.is_some()
        && !prior.publishing
        && prior.view.commit_sha.is_none()
    {
        with_db(&app, crate::im_workspace::load)?
    } else {
        None
    };
    let retry_publish = change(&app, &project_id, |project| {
        if project.removed {
            return Err("工作区已移除，请重新添加".into());
        }
        let current = project.config.clone();
        let run = project.run_mut(&run_id)?;
        if run.next_action() == Some(NextAction::Notify) {
            let saved = &mut run.config.webhooks;
            for (prior, updated) in [
                (&mut saved.wecom, current.webhooks.wecom),
                (&mut saved.feishu, current.webhooks.feishu),
                (&mut saved.dingtalk, current.webhooks.dingtalk),
            ] {
                if !prior.is_empty() && !updated.is_empty() {
                    *prior = updated;
                } else {
                    prior.clear();
                }
            }
            run.view.notify_status = "pending".into();
            return Ok(true);
        }
        if !matches!(run.view.status, Status::Failed | Status::Cancelled) {
            return Err("只有失败或已停止的任务可继续".into());
        }
        if !run.publishing && run.view.commit_sha.is_none() && !run.ready_to_deliver() {
            if run.disabled_review_replaces_pending_repair(current.quality_check) {
                run.pending_repair.clear();
            }
            if run.scene_prompt.is_some() {
                if run.writer_step() != NextAction::Verify {
                    run.refresh_notice_prompt(&current);
                    let previous = run.view.policy_id.clone();
                    run.capture_policy(&current, skills.as_ref());
                    if previous != run.view.policy_id {
                        run.writer_session = None;
                        for finding in &mut run.research.findings {
                            if matches!(finding.impact.as_str(), "business" | "maintenance") {
                                finding.impact = "pending".into();
                                finding.disposition = None;
                            }
                        }
                    }
                    run.config.doc_skill = current.doc_skill;
                }
                run.config.quality_prompt =
                    effective_prompt(&current.quality_prompt, model::DEFAULT_QUALITY_PROMPT);
            } else {
                run.config.system_prompt = current.system_prompt;
                run.config.quality_prompt = current.quality_prompt;
                run.config.doc_skill = current.doc_skill;
            }
            run.config.engine = current.engine;
            run.config.model_id = current.model_id;
            run.config.dsh_model = current.dsh_model;
            run.config.dsh_effort = current.dsh_effort;
            run.config.quality_check = current.quality_check;
            run.config.auto_repair = current.auto_repair;
            run.config.parallel_analysis = current.parallel_analysis;
            run.config.mcp_enabled = current.mcp_enabled;
            run.config.mcp_server_ids = current.mcp_server_ids;
            run.config.git_tools = current.git_tools;
        }
        run.view.execution.error_kind.clear();
        run.view.status = Status::Running;
        run.view.finished_at = None;
        run.view.detail = "正在恢复任务进度".into();
        Ok(false)
    })?;
    if retry_publish {
        spawn_delivery(guard, run_id);
    } else {
        spawn_job(guard, run_id);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn reverse_doc_cancel(
    state: State<'_, Runtime>,
    project_id: String,
    run_id: String,
    app: AppHandle,
) -> Result<(), String> {
    let jobs = state.jobs.lock().map_err(|e| e.to_string())?;
    let active = jobs.get(&project_id).ok_or("没有运行中的任务")?;
    if project(&app, &project_id)?.run(&run_id)?.view.status != Status::Running {
        return Err("此任务当前无法停止".into());
    }
    active.store(true, Ordering::Release);
    Ok(())
}

#[tauri::command]
pub(crate) async fn reverse_doc_publish(
    app: AppHandle,
    project_id: String,
    run_id: String,
) -> Result<(), String> {
    let guard = acquire(&app, &project_id)?;
    change(&app, &project_id, |project| {
        if project.removed {
            return Err("工作区已移除，请重新添加".into());
        }
        let run = project.run_mut(&run_id)?;
        if run.view.status != Status::Draft {
            return Err("此任务没有可写回的草稿".into());
        }
        run.view.status = Status::Running;
        run.view.finished_at = None;
        run.view.phase = "publish".into();
        Ok(())
    })?;
    tauri::async_runtime::spawn(async move {
        if let Err(error) = publish(&guard, &run_id).await {
            let _ = guard.terminal(|| {
                edit_run(&guard.app, &guard.id, &run_id, |run| {
                    run.view.status = Status::Draft;
                    run.view.detail = error;
                    run.view.finished_at = Some(now_text());
                    Ok(())
                })
            });
        }
    });
    Ok(())
}

#[tauri::command]
pub(crate) async fn reverse_doc_discard(
    app: AppHandle,
    project_id: String,
    run_id: String,
) -> Result<RunView, String> {
    let current = project(&app, &project_id)?;
    let run = current.run(&run_id)?;
    if run.view.status == Status::Discarded {
        return Ok(run.view.clone());
    }
    let guard = acquire(&app, &project_id)?;
    let discarded = edit_run(&app, &project_id, &run_id, |run| {
        run.discard()?;
        Ok(run.clone())
    })?;
    let view = discarded.view.clone();
    drop(guard);
    tauri::async_runtime::spawn(async move {
        finalize_cleanup(&app, &project_id, &run_id, discarded).await;
    });
    Ok(view)
}

#[tauri::command]
pub(crate) async fn reverse_doc_diff(
    app: AppHandle,
    project_id: String,
    run_id: String,
    path: String,
) -> Result<String, String> {
    let p = project(&app, &project_id)?;
    let run = p.run(&run_id)?;
    if !run.view.files.contains(&path) {
        return Err("文件不在此运行的草稿中".into());
    }
    if run.view.direct_write {
        if let Some(before) = run.before_documents.clone() {
            let repo = run.config.repo_path.clone();
            let dir = run.config.doc_dir.clone();
            let latest = run.latest_documents.clone();
            return tokio::task::spawn_blocking(move || match latest {
                Some(latest) => documents::snapshot_diff(&before, &latest, &path),
                None => documents::diff(&repo, &dir, &before, &path),
            })
            .await
            .map_err(|e| e.to_string())?;
        }
    }
    let base = run.view.base_sha.clone().ok_or("草稿未生成")?;
    let head = run
        .view
        .commit_sha
        .clone()
        .or_else(|| run.checkpoint.clone())
        .ok_or("草稿未生成")?;
    let repo = run.config.repo_path.clone();
    tokio::task::spawn_blocking(move || git::file_diff(&repo, &base, &head, &path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn reverse_doc_draft_directory(
    app: AppHandle,
    project_id: String,
    run_id: String,
) -> Result<Option<String>, String> {
    let p = project(&app, &project_id)?;
    let run = p.run(&run_id)?;
    if run.view.direct_write {
        let root = PathBuf::from(&run.config.repo_path);
        let doc_dir = run.config.doc_dir.clone();
        return tokio::task::spawn_blocking(move || {
            let path = model::workspace_target(&root, &doc_dir)?;
            Ok(path.is_dir().then(|| path.to_string_lossy().into_owned()))
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    if matches!(run.view.status, Status::Completed | Status::Discarded) {
        return Ok(None);
    }
    let root = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("reverse-doc")
        .join(&run.view.id);
    let repo = run.config.repo_path.clone();
    let doc_dir = run.config.doc_dir.clone();
    tokio::task::spawn_blocking(move || {
        if !root.exists() {
            return Ok(None);
        }
        if !git::managed_worktree(&repo, &root)? {
            return Err("草稿工作区已改变，无法定位本轮生成的文档".into());
        }
        let directory = model::workspace_target(&root, &doc_dir)?;
        if !directory.is_dir() {
            return Ok(None);
        }
        Ok(Some(directory.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn draft_path(app: &AppHandle, run_id: &str) -> Result<PathBuf, String> {
    if run_id.len() != 32 || !run_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("无效的任务编号".into());
    }
    let root = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("reverse-doc");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    Ok(root.join(run_id))
}

fn cleanup(repo: &str, path: &Path) -> Result<(), String> {
    git::remove_worktree(repo, path)
}

fn document_storage(app: &AppHandle, run_id: &str) -> Result<PathBuf, String> {
    if run_id.len() != 32 || !run_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("无效的任务编号".into());
    }
    Ok(app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("reverse-doc-snapshots")
        .join(run_id))
}

fn conflict_guard(repo: &str) -> Result<(), String> {
    crate::git_merge::ensure_repo_clear(repo, "生成工程文档").map_err(|e| e.to_string())
}

async fn capture_documents(app: &AppHandle, id: &str, run_id: &str) -> Result<Run, String> {
    checkpoint_documents(app, id, run_id, None).await
}

async fn checkpoint_documents(
    app: &AppHandle,
    id: &str,
    run_id: &str,
    completed: Option<(usize, String)>,
) -> Result<Run, String> {
    let run = project(app, id)?.run(run_id)?.clone();
    let storage = document_storage(app, run_id)?;
    let cfg = run.config.clone();
    let tracked = run
        .tracked_writes
        .then(|| run.latest_documents.clone().ok_or("缺少文档检查点"))
        .transpose()?;
    let latest = tokio::task::spawn_blocking(move || {
        if let Some(snapshot) = tracked {
            let changed = documents::changed(&cfg.repo_path, &cfg.doc_dir, &snapshot)?;
            if !changed.is_empty() {
                return Err(format!(
                    "检测到非本轮写入的文档改动，已暂停；请核对后恢复对应版本再继续：{}",
                    changed.join("、")
                ));
            }
            return Ok(snapshot);
        }
        documents::snapshot(&cfg.repo_path, &cfg.doc_dir, &storage)
    })
    .await
    .map_err(|e| e.to_string())??;
    edit_run(app, id, run_id, |run| {
        if let Some(before) = &run.before_documents {
            run.view.files = documents::snapshot_changes(before, &latest)?;
        }
        if run.structured_quality && run.latest_documents.as_ref() != Some(&latest) {
            run.view.quality_review = None;
            run.view.quality.clear();
        }
        run.latest_documents = Some(latest);
        if let Some((index, summary)) = completed {
            if run.engine_driven {
                run.summaries.clear();
                run.result_summary = summary.clone();
                run.view.execution.summary = summary
                    .lines()
                    .filter(|line| !line.trim().is_empty() && !line.trim().starts_with('#'))
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(" · ")
                    .chars()
                    .take(260)
                    .collect();
                run.pending_repair.clear();
                if model::quality_blocks(&run.view.quality) {
                    run.research.last_blockers = std::mem::take(&mut run.view.quality);
                }
                run.view.quality.clear();
                run.view.quality_review = None;
            }
            run.summaries.push(summary);
            run.view.completed_batches = index + 1;
            run.view.completed_files = run
                .batches
                .iter()
                .take(index + 1)
                .map(|batch| batch.files.len())
                .sum();
        }
        Ok(run.clone())
    })
}

async fn ensure_direct_documents(guard: &JobGuard, run_id: &str) -> Result<Run, String> {
    let (app, id) = (&guard.app, &guard.id);
    let mut run = project(app, id)?.run(run_id)?.clone();
    let cfg = run.config.clone();
    tokio::task::spawn_blocking(move || {
        git::checked_repo_root(&cfg.repo_path)?;
        conflict_guard(&cfg.repo_path)
    })
    .await
    .map_err(|e| e.to_string())??;
    let initial = run.before_documents.is_none();
    if run.view.direct_write && !initial {
        let cfg = run.config.clone();
        let snapshot = run
            .latest_documents
            .clone()
            .ok_or("缺少上次文档快照，请结束任务后重新运行")?;
        let changed = tokio::task::spawn_blocking(move || {
            documents::changed(&cfg.repo_path, &cfg.doc_dir, &snapshot)
        })
        .await
        .map_err(|e| e.to_string())??;
        if !changed.is_empty() {
            if run.can_adopt_documents_for_verification() {
                return capture_documents(app, id, run_id).await;
            }
            return Err(format!(
                "文档在任务停止后发生变化，请先核对这些文件。可结束本次运行后重新生成：{}",
                changed.join("、")
            ));
        }
        return Ok(run);
    }
    if initial {
        let storage = document_storage(app, run_id)?;
        let seed = run.clone();
        let (before, delivery_base, protected_documents) =
            tokio::task::spawn_blocking(move || initial_document_state(&seed, &storage))
                .await
                .map_err(|e| e.to_string())??;
        run = edit_run(app, id, run_id, |run| {
            run.before_documents = Some(before.clone());
            run.latest_documents = Some(before);
            run.delivery_base = delivery_base;
            run.protected_documents = protected_documents;
            run.view.protected_document_count = run.protected_documents.len();
            if run.config.auto_push && !run.protected_documents.is_empty() {
                run.log("文档目录已有未提交改动，本轮保护这些文件；生成结果仅保留在本地");
            }
            Ok(run.clone())
        })?;
    }
    if !run.view.direct_write {
        let legacy = draft_path(app, run_id)?;
        if run.legacy_destinations.is_empty() && !run.view.files.is_empty() {
            let previous = run.clone();
            let legacy_path = legacy.clone();
            let mapping = tokio::task::spawn_blocking(move || {
                legacy_document_destinations(&previous, &legacy_path)
            })
            .await
            .map_err(|e| e.to_string())??;
            run = edit_run(app, id, run_id, |run| {
                run.legacy_destinations = mapping;
                Ok(run.clone())
            })?;
        }
        let previous = run.clone();
        tokio::task::spawn_blocking(move || {
            if !previous.view.files.is_empty() {
                if !git::managed_worktree(&previous.config.repo_path, &legacy)? {
                    return Err("旧任务的文档工作区不可用，请先核对原文件".into());
                }
                let sha = previous
                    .view
                    .commit_sha
                    .as_deref()
                    .or(previous.checkpoint.as_deref())
                    .ok_or("旧任务缺少文档检查点")?;
                let base = previous.view.base_sha.as_deref().ok_or("旧任务缺少基线")?;
                documents::import_checkpoint_classified(
                    &previous.config.repo_path,
                    &previous.config.doc_dir,
                    &legacy,
                    sha,
                    base,
                    &previous.view.files,
                    previous.before_documents.as_ref().ok_or("缺少文档备份")?,
                    &previous.legacy_destinations,
                )?;
            }
            Ok::<_, String>(())
        })
        .await
        .map_err(|e| e.to_string())??;
        edit_run(app, id, run_id, |run| {
            for summary in &mut run.summaries {
                for (old, new) in &run.legacy_destinations {
                    *summary = summary.replace(old, new);
                }
            }
            for (old, new) in &run.legacy_destinations {
                run.view.quality = run.view.quality.replace(old, new);
            }
            run.view.direct_write = true;
            run.view.output_directory = Some(
                Path::new(&run.config.repo_path)
                    .join(&run.config.doc_dir)
                    .to_string_lossy()
                    .into_owned(),
            );
            run.publishing = false;
            Ok(())
        })?;
    }
    capture_documents(app, id, run_id).await
}

fn initial_document_state(
    run: &Run,
    storage: &Path,
) -> Result<(Snapshot, Option<git::DeliveryBase>, BTreeSet<String>), String> {
    let cfg = &run.config;
    let mut protected = git::dirty_document_paths(&cfg.repo_path, &cfg.doc_dir)?;
    let delivery_base = (cfg.auto_push && protected.is_empty())
        .then(|| git::delivery_base(&cfg.repo_path))
        .transpose()?;
    let before = documents::snapshot(&cfg.repo_path, &cfg.doc_dir, storage)?;
    protected.extend(git::dirty_document_paths(&cfg.repo_path, &cfg.doc_dir)?);
    if !run.tracked_writes && !protected.is_empty() {
        return Err(
            "此旧任务不支持保护未提交的文档，请结束本次运行后重新生成，或先处理文档目录的改动。"
                .into(),
        );
    }
    let delivery_base = delivery_base.filter(|_| protected.is_empty());
    Ok((before, delivery_base, protected))
}

fn legacy_document_destinations(
    run: &Run,
    legacy: &Path,
) -> Result<BTreeMap<String, String>, String> {
    let sha = run
        .view
        .commit_sha
        .as_deref()
        .or(run.checkpoint.as_deref())
        .ok_or("旧草稿缺少检查点")?;
    let base = run.view.base_sha.as_deref().ok_or("旧草稿缺少基线")?;
    let prefix = format!("{}/", run.config.doc_dir);
    let mut mappings = BTreeMap::new();
    for path in &run.view.files {
        let Some(name) = path
            .strip_prefix(&prefix)
            .filter(|name| !name.contains('/'))
        else {
            continue;
        };
        if name.eq_ignore_ascii_case("readme.md") || name.eq_ignore_ascii_case("index.md") {
            continue;
        }
        if documents::read_checkpoint_file(&run.config.repo_path, base, path)?.is_some() {
            continue;
        }
        let bytes =
            documents::read_checkpoint_file(legacy.to_str().ok_or("旧目录无效")?, sha, path)?
                .ok_or("旧草稿文件缺失")?;
        let text = String::from_utf8(bytes).map_err(|_| "旧文档不是 UTF-8")?;
        let mut owners = run
            .batches
            .iter()
            .filter(|batch| text.contains(&format!("@{}:L", batch.source.sha)))
            .map(|batch| batch.source.path.clone())
            .collect::<Vec<_>>();
        owners.sort();
        owners.dedup();
        let engineering = [
            "构建", "依赖", "POM", "pom", "金额", "响应", "巡检", "Kafka",
        ]
        .iter()
        .any(|word| name.contains(word));
        let category = if !engineering
            && name.contains("商机")
            && Path::new(&run.config.repo_path)
                .join(&run.config.doc_dir)
                .join("全网商机产品功能文档")
                .is_dir()
        {
            format!("{}/全网商机产品功能文档", run.config.doc_dir)
        } else {
            let owner = owners
                .last()
                .map(|owner| project_name(owner))
                .unwrap_or("公共模块");
            format!("{}/工程文档/{owner}", run.config.doc_dir)
        };
        mappings.insert(path.clone(), format!("{category}/{name}"));
    }
    Ok(mappings)
}

fn pin_snapshots(run: &Run) -> Result<(), String> {
    for (index, snapshot) in run.snapshots.iter().enumerate() {
        git::pin_source(snapshot, &run.view.id, index)?;
    }
    Ok(())
}

fn unpin_snapshots(run: &Run) {
    for (index, snapshot) in run.snapshots.iter().enumerate() {
        if let Err(error) = git::unpin_source(snapshot, &run.view.id, index) {
            eprintln!("[reverse-doc] release source snapshot: {error}");
        }
    }
}

fn cancelled(guard: &JobGuard) -> Result<(), String> {
    if guard.flag.load(Ordering::Acquire) {
        return Err("已停止，已完成的批次可以继续".into());
    }
    Ok(())
}

async fn wait_while_running(guard: &JobGuard, seconds: u64) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        cancelled(guard)?;
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        tokio::time::sleep(remaining.min(Duration::from_millis(200))).await;
    }
    Ok(())
}

fn batch_progress_detail(index: usize, total: usize, batch: &Batch, verb: &str) -> String {
    if let Some(label) = batch.domain_label.as_deref() {
        let services = if batch.members.is_empty() {
            1
        } else {
            batch.members.len()
        };
        format!(
            "{verb}第 {} / {} 批 · 业务域「{}」（{} 个微服务，{} 个种子文件）",
            index + 1,
            total,
            label,
            services,
            batch.seed_file_count(),
        )
    } else {
        format!(
            "{verb}第 {} / {} 批（{} 个文件）\n来源仓库：{}",
            index + 1,
            total,
            batch.files.len(),
            project_name(&batch.source.path),
        )
    }
}

fn batch_failure_detail(index: usize, total: usize, batch: &Batch, error: &str) -> String {
    let reason = friendly_turn_error(error);
    let mut meta = if let Some(label) = batch.domain_label.as_deref() {
        format!("业务域：{label}\n")
    } else {
        String::new()
    };
    if batch.members.is_empty() {
        meta.push_str(&format!(
            "来源仓库：{}\n来源分支：{}\n源码版本：{}",
            batch.source.path, batch.source.branch, batch.source.sha
        ));
    } else {
        meta.push_str("微服务：\n");
        for member in &batch.members {
            meta.push_str(&format!(
                "- {} @ {} ({})\n",
                member.source.path, member.source.branch, member.source.sha
            ));
        }
        meta.pop();
    }
    format!(
        "第 {} / {} 批生成失败\n{}\n\n{}\n本批文件：{}",
        index + 1,
        total,
        reason,
        meta,
        batch.files.join("、"),
    )
}

fn generate_kind(run: &Run, batch: &Batch) -> String {
    if run.request.kind == Kind::Baseline && run.request.baseline_mode == BaselineMode::Atlas {
        return "baseline-atlas".into();
    }
    if run.request.kind == Kind::Incremental && batch.base.is_none() {
        return "baseline".into();
    }
    run.request.kind.name().into()
}

async fn generate_batch_with_retry(
    app: &AppHandle,
    guard: &JobGuard,
    id: &str,
    run_id: &str,
    settings: &ModelSettings,
    session: &ModelSession,
    path: &Path,
    doc_dir: &str,
    kind: &str,
    batch: &Batch,
    index: usize,
    total: usize,
) -> Result<(String, bool), String> {
    let mut attempt = 0_usize;
    let mut recovered = false;
    loop {
        cancelled(guard)?;
        let result = model::generate(
            app,
            settings,
            session,
            path,
            doc_dir,
            kind,
            batch,
            guard.flag.clone(),
        )
        .await;
        let result = resolve_phase_result(result, guard);
        match result {
            Ok(summary) => return Ok((summary, recovered)),
            Err(error)
                if is_transient_turn_error(&error) && attempt < TRANSIENT_BACKOFF_SECS.len() =>
            {
                let wait = TRANSIENT_BACKOFF_SECS[attempt];
                attempt += 1;
                recovered = true;
                update_phase(
                    app,
                    id,
                    run_id,
                    "generate",
                    &format!(
                        "第 {} / {} 批遇到限流或连接抖动，{} 秒后自动重试（第 {} / {} 次）\n{}",
                        index + 1,
                        total,
                        wait,
                        attempt,
                        TRANSIENT_BACKOFF_SECS.len(),
                        friendly_turn_error(&error),
                    ),
                )?;
                wait_while_running(guard, wait).await?;
                update_phase(
                    app,
                    id,
                    run_id,
                    "generate",
                    &batch_progress_detail(index, total, batch, "正在重试"),
                )?;
            }
            Err(error) => return Err(error),
        }
    }
}

fn build_batches(
    snapshot: &SourceSnapshot,
    evidence: git::Evidence,
    base: Option<String>,
    date: &str,
) -> Result<Vec<Batch>, String> {
    crate::reverse_doc_batch::plan(snapshot, evidence, base, date, BATCH_BYTES, BATCH_FILES)
}

fn replan_remaining(run: &Run) -> Result<Vec<Batch>, String> {
    if run.view.completed_batches > run.batches.len()
        || run.summaries.len() != run.view.completed_batches
    {
        return Err("已保存的批次进度无效".into());
    }
    // Atlas domain batches already carry multi-repo seeds; do not re-bin-pack them.
    if run.batches[run.view.completed_batches..]
        .iter()
        .any(Batch::is_atlas_domain)
    {
        return Ok(run.batches.clone());
    }
    let mut planned = run.batches[..run.view.completed_batches].to_vec();
    for group in run.batches[run.view.completed_batches..].chunk_by(|a, b| {
        a.source.path == b.source.path
            && a.source.sha == b.source.sha
            && a.source.branch == b.source.branch
            && a.base == b.base
            && a.date == b.date
    }) {
        let first = &group[0];
        let mut commits = Vec::new();
        let mut seen = HashSet::new();
        for batch in group {
            for commit in &batch.commits {
                if seen.insert(commit.clone()) {
                    commits.push(commit.clone());
                }
            }
        }
        let evidence = git::Evidence {
            files: group.iter().flat_map(|batch| batch.files.clone()).collect(),
            skipped: 0,
            commits,
        };
        planned.extend(build_batches(
            &first.source,
            evidence,
            first.base.clone(),
            &first.date,
        )?);
    }
    Ok(planned)
}

struct Preparation {
    base: String,
    expected: Option<String>,
    snapshots: Vec<SourceSnapshot>,
    brief: SceneBrief,
    skipped: usize,
}

fn engine_workspace(cfg: &ProjectConfig) -> String {
    if cfg.workspace_path.trim().is_empty() {
        cfg.repo_path.clone()
    } else {
        cfg.workspace_path.clone()
    }
}

fn scene_kind(request: &Request) -> String {
    match (request.kind, request.baseline_mode) {
        (Kind::Baseline, BaselineMode::Atlas) => "baseline-atlas".into(),
        (Kind::Baseline, BaselineMode::Exhaustive) => "baseline".into(),
        (Kind::Incremental, _) => "incremental".into(),
        (Kind::Backfill, _) => "backfill".into(),
    }
}

fn prepare(
    project: &Project,
    run: &Run,
    flag: &AtomicBool,
    on_source: impl Fn(usize, &str) + Sync,
) -> Result<Preparation, String> {
    let cfg = &run.config;
    let request = &run.request;
    let date = request.date_label(&run.view.started_at);
    if request.kind == Kind::Backfill {
        request.dates()?;
    }
    let mut result = Preparation {
        base: String::new(),
        expected: None,
        snapshots: Vec::new(),
        brief: SceneBrief {
            kind: scene_kind(request),
            date: date.clone(),
            doc_dir: scene::engine_doc_dir(cfg)?,
            workspace: engine_workspace(cfg),
            sources: Vec::new(),
            change_hints: Vec::new(),
            // Only incremental runs can be skipped by comparing pinned tips alone.
            has_work: request.kind != Kind::Incremental,
            lookback_days: None,
            regen_start: None,
            regen_end: None,
            docs_diverged: false,
        },
        skipped: 0,
    };
    let prepared = collect::sources(&cfg.sources, flag, on_source, |source| {
        let snapshot = if run.structured_quality || cfg.git_tools {
            git::resolve_pinned_source(source)?
        } else {
            git::resolve_source(source)?
        };
        let stored_cursor = project.cursors.get(&source.path);
        let branch_matches = project.cursor_branches.get(&source.path) == Some(&source.branch);
        let prior = stored_cursor.filter(|_| branch_matches);
        let base = match (request.kind, prior) {
            (Kind::Baseline | Kind::Backfill, _) => None,
            (Kind::Incremental, None) => {
                if stored_cursor.is_some() && !branch_matches {
                    let previous = project
                        .cursor_branches
                        .get(&source.path)
                        .map(String::as_str)
                        .unwrap_or("（未知）");
                    return Err(format!(
                        "{} 的采集点分支是「{previous}」，当前来源是「{}」。请重置采集点或改回来源分支，不要当作无采集点重新全量扫描。",
                        source.path, source.branch
                    ));
                }
                if !project.baseline_ready {
                    return Err("尚无全量基线：请先生成概览或完整基线，再跑增量更新。".into());
                }
                // Empty checkpoints scan the lookback window instead of seeding HEAD and skipping history.
                None
            }
            (Kind::Incremental, Some(sha)) => {
                git::validate_incremental(&snapshot, sha).map_err(|error| {
                    if error.contains("历史已改写") {
                        format!(
                            "{} 的 {}：{error}。请丢弃本轮，然后重新全量建档。",
                            source.path, source.branch
                        )
                    } else {
                        error
                    }
                })?;
                Some(sha.clone())
            }
        };
        Ok((snapshot, base))
    })?;
    for (snapshot, base) in prepared {
        if snapshot.path == cfg.repo_path {
            result.base = snapshot.sha.clone();
        }
        result.brief.has_work |= base.as_ref().is_some_and(|sha| sha != &snapshot.sha);
        if request.kind == Kind::Incremental && base.is_none() {
            result.brief.lookback_days = Some(INCREMENTAL_LOOKBACK_DAYS);
        }
        result.brief.sources.push(SceneSource {
            path: snapshot.path.clone(),
            branch: snapshot.branch.clone(),
            sha: snapshot.sha.clone(),
            base,
            ..Default::default()
        });
        result.snapshots.push(snapshot);
    }
    if result.base.is_empty() {
        git::checked_repo_root(&cfg.repo_path)?;
        result.base = git_stdout(&cfg.repo_path, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    }
    if request.kind == Kind::Baseline {
        result.brief.has_work = !result.snapshots.is_empty();
    }
    Ok(result)
}

fn last_generating_run(project: &Project) -> Option<&Run> {
    project.runs.iter().find(|run| {
        run.view.status == Status::Completed
            && run.has_document_updates()
            && run.before_documents.is_some()
            && run.latest_documents.is_some()
    })
}

fn restore_generation_range(brief: &mut SceneBrief, previous: &Run) {
    brief.lookback_days = None;
    brief.regen_start = None;
    brief.regen_end = None;
    let incremental_range = previous.request.kind == Kind::Incremental
        && brief.sources.iter().any(|source| {
            previous
                .research
                .bases
                .get(&source.path)
                .is_some_and(|base| base != &source.sha)
        });
    if incremental_range {
        for source in &mut brief.sources {
            source.base = previous.research.bases.get(&source.path).cloned();
        }
        brief.has_work = true;
        return;
    }
    // Date and lookback collection only run for sources without a checkpoint.
    for source in &mut brief.sources {
        source.base = None;
    }
    match previous.request.kind {
        Kind::Backfill
            if previous.request.start_date.is_some() && previous.request.end_date.is_some() =>
        {
            brief.regen_start = previous.request.start_date.clone();
            brief.regen_end = previous.request.end_date.clone();
            brief.has_work = true;
        }
        _ => {
            brief.lookback_days = Some(INCREMENTAL_LOOKBACK_DAYS);
            brief.has_work = true;
        }
    }
}

async fn refresh_incremental_work(
    app: &AppHandle,
    id: &str,
    run_id: &str,
    mut brief: SceneBrief,
    stop: Arc<AtomicBool>,
) -> Result<SceneBrief, String> {
    if brief.lookback_days.is_some() {
        let cfg = project(app, id)?.run(run_id)?.config.clone();
        let check = brief.clone();
        brief.has_work = tokio::task::spawn_blocking(move || {
            queries::Queries::new(&check, &cfg).has_backfill_commits(&stop)
        })
        .await
        .map_err(|e| e.to_string())??;
    }
    let saved = project(app, id)?;
    let run = saved.run(run_id)?;
    if let Some(previous) = last_generating_run(&saved) {
        let freshness = match document_freshness(
            &run.config.repo_path,
            &run.config.doc_dir,
            previous.before_documents.as_ref().unwrap(),
            previous.latest_documents.as_ref().unwrap(),
        ) {
            Ok(value) => value,
            Err(error) if error.contains("不一致") => DocumentFreshness::Current,
            Err(error) => return Err(error),
        };
        match freshness {
            DocumentFreshness::Current => {}
            DocumentFreshness::Reverted => {
                if !brief.has_work {
                    restore_generation_range(&mut brief, previous);
                    if brief.lookback_days.is_some()
                        || brief.regen_start.is_some()
                        || brief.sources.iter().any(|source| source.base.is_some())
                    {
                        let cfg = run.config.clone();
                        let check = brief.clone();
                        let stop = Arc::new(AtomicBool::new(false));
                        brief.has_work = tokio::task::spawn_blocking(move || {
                            queries::Queries::new(&check, &cfg).has_backfill_commits(&stop)
                        })
                        .await
                        .map_err(|e| e.to_string())??;
                    }
                    if !brief.has_work {
                        brief.has_work = true;
                    }
                }
            }
            DocumentFreshness::Diverged => {
                brief.docs_diverged = true;
            }
        }
    }
    let stored = brief.clone();
    edit_run(app, id, run_id, |run| {
        run.scene_brief = Some(stored);
        Ok(())
    })?;
    Ok(brief)
}

fn get_model_text(row: &serde_json::Map<String, serde_json::Value>, key: &str) -> String {
    row.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned()
}

fn model_config(row: crate::db_commands::SqlRow) -> AIModelConfig {
    let row = row.columns;
    let text = |key| get_model_text(&row, key);
    let optional = |key| row.get(key).and_then(|v| v.as_str()).map(str::to_owned);
    let boolean = |key| row.get(key).and_then(|v| v.as_i64()).unwrap_or_default() != 0;
    AIModelConfig {
        id: optional("id"),
        name: text("name"),
        provider: text("provider"),
        api_key: text("api_key"),
        auth_type: optional("auth_type"),
        base_url: text("base_url"),
        model: text("model"),
        temperature: row
            .get("temperature")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.3),
        max_tokens: row
            .get("max_tokens")
            .and_then(|v| v.as_i64())
            .unwrap_or(4096),
        context_window_tokens: row
            .get("context_window_tokens")
            .and_then(|v| v.as_u64())
            .and_then(|n| usize::try_from(n).ok()),
        output_budget_mode: optional("output_budget_mode"),
        capability_cache: serde_json::from_str(&text("capability_cache")).ok(),
        is_default: boolean("is_default"),
        created_at: optional("created_at"),
        updated_at: optional("updated_at"),
        vision: boolean("vision"),
        vision_mode: optional("vision_mode"),
    }
}

fn project_mcp_specs(
    rows: Vec<crate::db_commands::SqlRow>,
    ids: &[String],
) -> Vec<crate::mcp::McpServerSpec> {
    rows.into_iter()
        .filter_map(|row| {
            let cols = row.columns;
            let enabled = cols.get("enabled").and_then(|v| v.as_i64()).unwrap_or(0) != 0;
            if !enabled
                || !cols
                    .get("id")
                    .and_then(|value| value.as_str())
                    .is_some_and(|id| ids.iter().any(|bound| bound == id))
            {
                return None;
            }
            let name = cols
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_owned();
            let command = cols
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_owned();
            if name.is_empty() || command.is_empty() {
                return None;
            }
            let args = cols
                .get("args")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let spec = crate::mcp::McpServerSpec {
                name,
                command,
                args,
            };
            crate::mcp::document_server_allowed(&spec).then_some(spec)
        })
        .collect()
}

async fn model_settings(app: &AppHandle, config: &ProjectConfig) -> Result<ModelSettings, String> {
    let mcp = if config.mcp_enabled {
        let rows =
            crate::db_commands::db_load(app.state(), crate::db_commands::DbTable::McpServers)
                .await?;
        project_mcp_specs(rows, &config.mcp_server_ids)
    } else {
        Vec::new()
    };
    let agent = if config.engine == "tianji" {
        let rows =
            crate::db_commands::db_load(app.state(), crate::db_commands::DbTable::AiModels).await?;
        let models: Vec<_> = rows.into_iter().map(model_config).collect();
        let matches_id = |item: &&AIModelConfig, id: &str| item.id.as_deref() == Some(id);
        let scene_id = app
            .state::<Runtime>()
            .scene_model
            .lock()
            .map_err(|e| e.to_string())?
            .clone();
        let active = if config.model_id.is_empty() {
            models
                .iter()
                .find(|m| matches_id(m, &scene_id))
                .or_else(|| models.iter().find(|m| m.is_default))
                .or_else(|| models.first())
                .ok_or("请在模型广场配置天玑模型，再继续任务")?
        } else {
            models
                .iter()
                .find(|m| matches_id(m, &config.model_id))
                .ok_or("项目绑定的模型已不存在，请在项目设置里重新选择")?
        };
        let fallback = models
            .iter()
            .filter(|_| config.model_id.is_empty())
            .find(|m| {
                m.id != active.id
                    && (m.provider == "anthropic") == (active.provider == "anthropic")
                    && (m.base_url != active.base_url || m.model != active.model)
                    && !m.base_url.trim().is_empty()
                    && !m.model.trim().is_empty()
            });
        Some(
            serde_json::from_value::<WecomAgentConfig>(serde_json::json!({
                "config": active,
                "fallbackConfig": fallback,
                "mcpEnabled": config.mcp_enabled,
            }))
            .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    Ok(ModelSettings {
        project_id: config.id.clone(),
        engine: config.engine.clone(),
        dsh_model: config.dsh_model.clone(),
        dsh_effort: config.dsh_effort.clone(),
        system_prompt: config.system_prompt.clone(),
        scene_prompt: String::new(),
        scene_skill: None,
        scene_rules: None,
        verify_dispositions: false,
        business_notice: config.webhooks.configured(),
        notice_prompt: config.notice_prompt.clone(),
        quality_prompt: config.quality_prompt.clone(),
        quality_check: config.quality_check,
        doc_skill: config.doc_skill.clone(),
        mcp_enabled: config.mcp_enabled,
        git_tools: config.git_tools,
        mcp,
        subagents: config.parallel_analysis,
        agent,
    })
}

fn resolve_phase_result(
    result: Result<String, String>,
    guard: &JobGuard,
) -> Result<String, String> {
    cancelled(guard)?;
    result
}

async fn run_job(guard: &JobGuard, run_id: &str) -> Result<(), String> {
    let (app, id) = (&guard.app, &guard.id);
    let saved = project(app, id)?;
    let mut run = saved.run(run_id)?.clone();
    cancelled(guard)?;
    if run.ready_to_deliver() {
        return complete_direct(guard, run_id).await;
    }
    // Incrementals may only seed cursors or have no work at all.
    let early_settings = if run.engine_driven && run.request.kind == Kind::Baseline && !run.prepared
    {
        Some(scene::check_model(guard, run_id, &run).await?)
    } else {
        None
    };
    if !run.prepared {
        update_phase(
            app,
            id,
            run_id,
            "collect",
            "正在固定来源分支的提交，未提交的源码不参与分析",
        )?;
        let prep_run = run.clone();
        let flag = guard.flag.clone();
        let without_cursors = run.request.kind == Kind::Incremental && saved.cursors.is_empty();
        let reporter = app.clone();
        let total = prep_run.config.sources.len();
        let inputs = tokio::task::spawn_blocking(move || {
            prepare(&saved, &prep_run, &flag, |done, path| {
                progress(
                    &reporter,
                    &prep_run.config.id,
                    &prep_run.view.id,
                    "collect",
                    path,
                    done,
                    total,
                );
            })
        })
        .await
        .map_err(|e| e.to_string())??;
        run = edit_run(app, id, run_id, |run| {
            run.view.base_sha = Some(inputs.base);
            run.expected_tip = inputs.expected;
            run.view.total_batches = 1;
            run.view.total_files = inputs
                .brief
                .sources
                .iter()
                .map(|source| source.change_files.len())
                .sum();
            run.view.skipped_files = inputs.skipped;
            run.view.source_heads = inputs
                .snapshots
                .iter()
                .map(|source| (source.path.clone(), source.sha.clone()))
                .collect();
            run.research.bases = inputs
                .brief
                .sources
                .iter()
                .filter_map(|source| Some((source.path.clone(), source.base.clone()?)))
                .collect();
            run.snapshots = inputs.snapshots;
            run.batches.clear();
            run.scene_brief = Some(inputs.brief);
            run.engine_driven = true;
            run.view.engine_driven = true;
            run.started_without_cursors = without_cursors;
            run.view.started_without_cursors = without_cursors;
            run.prepared = true;
            run.batch_plan_version = BATCH_PLAN_VERSION;
            Ok(run.clone())
        })?;
    }
    // Legacy packed runs (prepared before engine-driven): finish with the old batch loop.
    if !run.engine_driven && !run.batches.is_empty() {
        return run_job_legacy_batches(guard, run_id, run).await;
    }
    let pinned = run.clone();
    tokio::task::spawn_blocking(move || pin_snapshots(&pinned))
        .await
        .map_err(|e| e.to_string())??;
    cancelled(guard)?;
    let mut brief = run
        .scene_brief
        .clone()
        .ok_or_else(|| "缺少场景说明，请丢弃后重新开始".to_string())?;
    if brief.has_work || run.request.kind == Kind::Baseline {
        brief.doc_dir = scene::engine_doc_dir(&run.config)?;
    }
    if run.request.kind == Kind::Backfill {
        let check = brief.clone();
        let cfg = run.config.clone();
        let stop = guard.flag.clone();
        brief.has_work = tokio::task::spawn_blocking(move || {
            queries::Queries::new(&check, &cfg).has_backfill_commits(&stop)
        })
        .await
        .map_err(|e| e.to_string())??;
        cancelled(guard)?;
    }
    if run.request.kind == Kind::Incremental {
        brief = refresh_incremental_work(app, id, run_id, brief, guard.flag.clone()).await?;
        cancelled(guard)?;
        run = project(app, id)?.run(run_id)?.clone();
    }
    let queried = Arc::new(queries::Queries::new(&brief, &run.config));
    if !brief.has_work && run.request.kind != Kind::Baseline {
        if !hold_empty_cursors(&run) {
            let checked = run.clone();
            tokio::task::spawn_blocking(move || keep_cursors(&checked))
                .await
                .map_err(|e| e.to_string())??;
        }
        guard.terminal(|| complete_without_changes(app, id, run_id, &run))?;
        finalize_cleanup(app, id, run_id, run).await;
        return Ok(());
    }
    if run.snapshots.is_empty() {
        return Err("所选版本没有可分析的源码，请检查来源分支或目录".into());
    }
    run = ensure_direct_documents(guard, run_id).await?;
    if brief.docs_diverged {
        let saved = project(app, id)?;
        if let Some(previous) = last_generating_run(&saved) {
            let changed = documents::changed(
                &run.config.repo_path,
                &run.config.doc_dir,
                previous.latest_documents.as_ref().unwrap(),
            )?;
            if !changed.is_empty() {
                edit_run(app, id, run_id, |run| {
                    run.protected_documents.extend(changed);
                    run.view.protected_document_count = run.protected_documents.len();
                    run.log("文档含人工修改，这些文件本轮只读");
                    Ok(())
                })?;
                run = project(app, id)?.run(run_id)?.clone();
            }
        }
    }
    if !run.config.quality_check && run.writer_step() == NextAction::Verify {
        let queries = queried.clone();
        let resolved = tokio::task::spawn_blocking(move || queries.materialize())
            .await
            .map_err(|error| error.to_string())??;
        cancelled(guard)?;
        scene::verify(guard, run_id, &resolved, &mut run).await?;
        if !run.pending_repair.is_empty() {
            return Err(format!("文档已保留，待继续修订。\n{}", run.pending_repair));
        }
        edit_run(app, id, run_id, |run| {
            run.skip_review();
            Ok(())
        })?;
        return complete_direct(guard, run_id).await;
    }
    let mut settings = match early_settings {
        Some(settings) => settings,
        None => scene::check_model(guard, run_id, &run).await?,
    };
    if let Some(prompt) = &run.scene_prompt {
        settings.scene_prompt = prompt.clone();
        settings.scene_skill = run.scene_skill.clone();
        settings.scene_rules = run.scene_rules.clone();
        settings.verify_dispositions = true;
    }
    scene::execute(guard, run_id, &settings, &brief, &mut run, queried).await?;
    complete_direct(guard, run_id).await
}

async fn generate_scene_with_retry(
    app: &AppHandle,
    guard: &JobGuard,
    id: &str,
    run_id: &str,
    settings: &ModelSettings,
    session: &ModelSession,
    brief: &SceneBrief,
    notes: &str,
) -> Result<(String, bool), String> {
    let mut attempt = 0_usize;
    let mut recovered = false;
    let mut segments = 0;
    let mut context = notes.to_owned();
    let mut previous = project(app, id)?.run(run_id)?.latest_documents.clone();
    loop {
        cancelled(guard)?;
        let result =
            model::generate_scene(app, settings, session, brief, &context, guard.flag.clone())
                .await;
        match result {
            Ok(summary) => return Ok((summary, recovered)),
            Err(error) if segments < 2 && error.contains("已达到执行上限") => {
                let saved = capture_documents(app, id, run_id).await?;
                if previous == saved.latest_documents {
                    return Err(error);
                }
                previous = saved.latest_documents;
                segments += 1;
                update_phase(
                    app,
                    id,
                    run_id,
                    "generate",
                    &format!(
                        "已保存 {} 项文档变更，继续下一段分析",
                        saved.view.files.len()
                    ),
                )?;
                context = format!("{notes}\n上轮已保存 {}。先读取这些文档，继续未完成的分析，最后给出合并摘要与各仓证据。", saved.view.files.join("、"));
            }
            Err(error) if crate::wecom_dsh::is_transient_turn_error(&error) => {
                if attempt >= TRANSIENT_BACKOFF_SECS.len() {
                    return Err(error);
                }
                let wait = TRANSIENT_BACKOFF_SECS[attempt];
                attempt += 1;
                recovered = true;
                update_phase(
                    app,
                    id,
                    run_id,
                    "generate",
                    &format!("模型服务繁忙，{wait} 秒后重试引擎回合（第 {attempt} 次）"),
                )?;
                wait_while_running(guard, wait).await?;
            }
            Err(error) => return Err(error),
        }
    }
}

async fn run_job_legacy_batches(
    guard: &JobGuard,
    run_id: &str,
    mut run: Run,
) -> Result<(), String> {
    let (app, id) = (&guard.app, &guard.id);
    if run.batch_plan_version < 2 {
        update_phase(
            app,
            id,
            run_id,
            "collect",
            "正在按模块与源码体积合并剩余批次",
        )?;
        let previous = run.clone();
        let batches = tokio::task::spawn_blocking(move || replan_remaining(&previous))
            .await
            .map_err(|e| e.to_string())??;
        run = edit_run(app, id, run_id, |run| {
            run.view.total_files = batches.iter().map(|batch| batch.files.len()).sum();
            run.view.completed_files = batches
                .iter()
                .take(run.view.completed_batches)
                .map(|batch| batch.files.len())
                .sum();
            run.view.total_batches = batches.len();
            run.batches = batches;
            run.batch_plan_version = 2;
            Ok(run.clone())
        })?;
    }
    let pinned = run.clone();
    tokio::task::spawn_blocking(move || pin_snapshots(&pinned))
        .await
        .map_err(|e| e.to_string())??;
    cancelled(guard)?;
    if run.batches.is_empty() && run.request.kind != Kind::Baseline {
        if !hold_empty_cursors(&run) {
            let checked = run.clone();
            tokio::task::spawn_blocking(move || keep_cursors(&checked))
                .await
                .map_err(|e| e.to_string())??;
        }
        guard.terminal(|| complete_without_changes(app, id, run_id, &run))?;
        finalize_cleanup(app, id, run_id, run).await;
        return Ok(());
    }
    if run.batches.is_empty() {
        return Err("所选版本没有可分析的源码，请检查来源分支或目录".into());
    }
    run = ensure_direct_documents(guard, run_id).await?;
    let settings = model_settings(app, &run.config).await?;
    let mut session = ModelSession::new(&settings);
    let path = PathBuf::from(&run.config.repo_path);
    for (index, batch) in run
        .batches
        .iter()
        .enumerate()
        .skip(run.view.completed_batches)
    {
        cancelled(guard)?;
        update_phase(
            app,
            id,
            run_id,
            "generate",
            &batch_progress_detail(index, run.batches.len(), batch, "正在分析"),
        )?;
        let kind = generate_kind(&run, batch);
        let result = generate_batch_with_retry(
            app,
            guard,
            id,
            run_id,
            &settings,
            &session,
            &path,
            &run.config.doc_dir,
            &kind,
            batch,
            index,
            run.batches.len(),
        )
        .await;
        if result.is_err() {
            capture_documents(app, id, run_id).await?;
        }
        let (summary, recovered) = result
            .map_err(|error| batch_failure_detail(index, run.batches.len(), batch, &error))?;
        checkpoint_documents(app, id, run_id, Some((index, summary.clone()))).await?;
        run.summaries.push(summary);
        if recovered {
            update_phase(
                app,
                id,
                run_id,
                "generate",
                &format!(
                    "第 {} / {} 批已恢复，冷却 {} 秒后继续下一批",
                    index + 1,
                    run.batches.len(),
                    TRANSIENT_COOLDOWN_SECS,
                ),
            )?;
            wait_while_running(guard, TRANSIENT_COOLDOWN_SECS).await?;
        }
    }
    cancelled(guard)?;
    if !settings.quality_check {
        session.stop().await;
        edit_run(app, id, run_id, |run| {
            run.skip_review();
            Ok(())
        })?;
        return complete_direct(guard, run_id).await;
    }
    update_phase(app, id, run_id, "quality", "正在核对文档和源码证据")?;
    let quality = model::quality(
        app,
        &settings,
        &session,
        &path,
        &run.config.doc_dir,
        &run.batches,
        &run.summaries,
        guard.flag.clone(),
    )
    .await;
    let quality = resolve_phase_result(quality, guard)?;
    session.stop().await;
    edit_run(app, id, run_id, |run| {
        run.view.quality = quality.clone();
        Ok(())
    })?;
    if model::quality_blocks(&quality) {
        return Err("质检发现阻断项。生成的文档已保留在文档仓库，可核对后重试质检".into());
    }
    complete_direct(guard, run_id).await
}

fn release_evidence(run: &mut Run) {
    run.writer_session = None;
    run.analysis.clear();
    run.batches.clear();
    run.summaries.clear();
    run.snapshots.clear();
    run.scene_brief = None;
}

fn keep_cursors(run: &Run) -> Result<(), String> {
    if run.request.kind != Kind::Backfill {
        for snapshot in &run.snapshots {
            git::maintain_source_cursor(snapshot, &run.config.id)?;
        }
    }
    Ok(())
}

/// Cursorless incremental after a baseline now seeds HEADs via keep_cursors.
/// Holding that path would leave the project without checkpoints forever.
fn hold_empty_cursors(_run: &Run) -> bool {
    false
}

fn finish(
    app: &AppHandle,
    id: &str,
    run_id: &str,
    detail: &str,
    advance: bool,
    outcome: RunOutcome,
) -> Result<(), String> {
    change(app, id, |project| {
        let run = project.run(run_id)?.clone();
        if advance {
            advance_cursors(
                &mut project.cursors,
                run.request.kind,
                &run.view.source_heads,
            );
            if run.request.kind != Kind::Backfill {
                project.cursor_branches.extend(
                    run.snapshots
                        .iter()
                        .map(|s| (s.path.clone(), s.branch.clone())),
                );
            }
        }
        if run.request.kind == Kind::Baseline {
            project.baseline_ready = true;
        }
        let run = project.run_mut(run_id)?;
        let needs_notification = run.should_notify();
        if run.notification_body.is_empty() {
            run.notification_body = notification_body(run);
        }
        // Preserve ok/fail set by auto-push; default remains not-run from new_run.
        if run.view.push_status.is_empty() {
            run.view.push_status = "not-run".into();
        }
        if needs_notification {
            run.view.notify_status = "pending".into();
        } else {
            run.view.notify_status = "not-run".into();
        }
        run.view.status = Status::Completed;
        if run.scene_prompt.is_some() {
            run.view.outcome = Some(outcome);
        }
        run.view.finished_at = Some(now_text());
        run.view.phase = "complete".into();
        run.view.detail = detail.into();
        run.log(detail);
        run.publishing = false;
        run.batches.clear();
        run.summaries.clear();
        run.cleanup_pending = true;
        Ok(())
    })
}

fn complete_without_changes(
    app: &AppHandle,
    id: &str,
    run_id: &str,
    run: &Run,
) -> Result<(), String> {
    let hold = hold_empty_cursors(run);
    let diverged = run
        .scene_brief
        .as_ref()
        .is_some_and(|brief| brief.docs_diverged);
    let detail = if run.request.kind == Kind::Backfill {
        "该日期范围没有需要补录的源码变更".to_owned()
    } else if diverged {
        "文档已被人工修改，本轮未覆盖这些文件。".to_owned()
    } else if hold {
        "文档无需改动；采集点保持为空，可再次增量。若要强制重写请用全量基线".to_owned()
    } else if run.started_without_cursors {
        "最近 7 天没有需要更新文档的提交，已从当前提交开始跟踪。更早的变更请用「按日期回填」。"
            .to_owned()
    } else {
        "已检查源码版本，本轮没有需要更新文档的变更".to_owned()
    };
    let outcome = if diverged {
        RunOutcome::Unchanged
    } else if run.started_without_cursors && run.request.kind == Kind::Incremental {
        RunOutcome::Seeded
    } else {
        RunOutcome::NoCommits
    };
    finish(app, id, run_id, &detail, !hold, outcome)
}

async fn publish(guard: &JobGuard, run_id: &str) -> Result<(), String> {
    cancelled(guard)?;
    let run = ensure_direct_documents(guard, run_id).await?;
    if run.view.completed_batches < run.view.total_batches {
        return Err("文档生成尚未完成，请继续运行".into());
    }
    if !run.config.quality_check {
        edit_run(&guard.app, &guard.id, run_id, |run| {
            run.skip_review();
            Ok(())
        })?;
        return complete_direct(guard, run_id).await;
    }
    let settings = model_settings(&guard.app, &run.config).await?;
    let mut session = ModelSession::new(&settings);
    let quality = model::quality(
        &guard.app,
        &settings,
        &session,
        Path::new(&run.config.repo_path),
        &run.config.doc_dir,
        &run.batches,
        &run.summaries,
        guard.flag.clone(),
    )
    .await?;
    session.stop().await;
    edit_run(&guard.app, &guard.id, run_id, |run| {
        run.view.quality = quality.clone();
        Ok(())
    })?;
    if model::quality_blocks(&quality) {
        return Err("质检仍有阻断项，文档已保留在本地目录，可核对后重试质检".into());
    }
    complete_direct(guard, run_id).await
}

async fn complete_direct(guard: &JobGuard, run_id: &str) -> Result<(), String> {
    let (app, id) = (&guard.app, &guard.id);
    cancelled(guard)?;
    update_phase(app, id, run_id, "publish", "正在核对待交付文档")?;
    let mut checked = project(app, id)?.run(run_id)?.clone();
    if checked.view.commit_sha.is_none() {
        if let Some(base) = checked.delivery_base.clone() {
            let repo = checked.config.repo_path.clone();
            let marker = run_id.to_owned();
            let recovered =
                tokio::task::spawn_blocking(move || git::recover_delivery(&repo, &marker, &base))
                    .await
                    .map_err(|error| error.to_string())??;
            if let Some(sha) = recovered {
                checked = record_local_delivery(
                    guard,
                    run_id,
                    &sha,
                    "检测到上次中断前的本地提交，请核对暂存区与远端分支",
                )
                .await?;
            }
        }
    }
    let delivery = tokio::task::spawn_blocking(move || prepare_delivery(&checked))
        .await
        .map_err(|error| error.to_string())??;
    let run = edit_run(app, id, run_id, |run| {
        if let Some(daily) = &delivery.daily {
            run.daily_receipt = Some(daily.clone());
            if run.scene_prompt.is_some() {
                run.view.daily_log = Some(daily.path.clone());
            }
        }
        let before = run.before_documents.as_ref().ok_or("缺少初始文档快照")?;
        run.view.files = documents::snapshot_changes(before, &delivery.reviewed)?;
        run.latest_documents = Some(delivery.reviewed.clone());
        Ok(run.clone())
    })?;
    cancelled(guard)?;
    let publish =
        if run.config.auto_push && run.has_document_updates() && run.view.commit_sha.is_none() {
            update_phase(app, id, run_id, "publish", "正在提交本轮文档")?;
            Some(publish_written_docs(guard, run_id, &run, delivery).await?)
        } else {
            let repo = run.config.repo_path.clone();
            let doc_dir = run.config.doc_dir.clone();
            tokio::task::spawn_blocking(move || delivery.verify(&repo, &doc_dir))
                .await
                .map_err(|error| error.to_string())??;
            None
        };
    if let Some(publish) = &publish {
        edit_run(app, id, run_id, |run| {
            run.view.commit_sha = publish.commit_sha.clone();
            run.view.push_status = publish.push_status.clone();
            run.delivery_detail = publish.detail.clone();
            Ok(())
        })?;
    }
    let hold = hold_empty_cursors(&run);
    let model_workspace = PathBuf::from(&run.config.repo_path);
    let own_app = app.clone();
    let result_run = run.clone();
    tokio::task::spawn_blocking(move || {
        if !hold {
            keep_cursors(&result_run)?;
        }
        if let Ok(_lock) = own_app.state::<Runtime>().references.lock() {
            let sources = result_run
                .scene_brief
                .as_ref()
                .map(|brief| brief.sources.as_slice())
                .unwrap_or(&[]);
            model::persist_references(
                &result_run.config.id,
                &model_workspace,
                Path::new(&engine_workspace(&result_run.config)),
                &result_run.config.doc_dir,
                &result_run.batches,
                &research::references(&result_run),
                sources,
            )?;
        }
        Ok::<_, String>(())
    })
    .await
    .map_err(|e| e.to_string())??;
    let detail = if hold {
        "文档无需改动；采集点保持为空，可再次增量。若要强制重写请用全量基线".to_owned()
    } else if !run.has_document_updates() {
        "已检查源码，文档无需改动".to_owned()
    } else if let Some(publish) = &publish {
        publish.detail.clone()
    } else if !run.delivery_detail.is_empty() {
        run.delivery_detail.clone()
    } else {
        "文档已直接写入所选文档仓库".to_owned()
    };
    // Only notify when files actually changed and the final checklist still has
    // business items. An explicit "无" after maintenance writes must stay silent.
    let should_notify = run.should_notify();
    let outcome = if !run.has_document_updates() {
        RunOutcome::Unchanged
    } else {
        RunOutcome::Updated
    };
    if should_notify {
        finish(app, id, run_id, &detail, true, outcome)?;
        deliver(guard, run_id, &run).await;
    } else {
        guard.terminal(|| finish(app, id, run_id, &detail, !hold, outcome))?;
    }
    finalize_cleanup(app, id, run_id, run).await;
    Ok(())
}

struct PublishOutcome {
    commit_sha: Option<String>,
    push_status: String,
    detail: String,
}

fn prepare_delivery(run: &Run) -> Result<documents::Delivery, String> {
    if run.structured_quality && !run.review_allows_delivery() {
        return Err(if run.config.quality_check {
            "独立质检尚未通过，已暂停交付".into()
        } else {
            "文档尚未完成覆盖核验，已暂停交付".into()
        });
    }
    let repo = &run.config.repo_path;
    git::checked_repo_root(repo)?;
    conflict_guard(repo)?;
    if run.view.commit_sha.is_none() {
        if let Some(base) = &run.delivery_base {
            if git::delivery_base(repo)? != *base {
                return Err("文档仓分支或提交在本轮生成期间发生变化，已暂停交付".into());
            }
        }
    }
    let before = run.before_documents.as_ref().ok_or("缺少初始文档快照")?;
    let reviewed = run.latest_documents.as_ref().ok_or("缺少本轮文档快照")?;
    let changed = documents::snapshot_changes(before, reviewed)?;
    for path in &changed {
        run.check_document_editable(path)?;
    }
    if run.missing_portal_sync(&changed) {
        return Err("门户缺少本轮同步回执，不能交付；请修订后再试".into());
    }
    let date = run.request.date_label(&run.view.started_at);
    let business = run
        .result_summary
        .lines()
        .take_while(|line| !matches!(line.trim_start(), "## 覆盖" | "## 代码引用"))
        .collect::<Vec<_>>()
        .join("\n");
    let daily = (run.engine_driven
        && run
            .daily_log_path()
            .is_some_and(|path| !run.protects_document(&path)))
    .then_some((date.as_str(), run.view.id.as_str(), business.as_str()));
    documents::freeze_delivery(
        repo,
        &run.config.doc_dir,
        before,
        reviewed,
        daily,
        run.daily_receipt.as_ref(),
    )
}

async fn publish_written_docs(
    guard: &JobGuard,
    run_id: &str,
    run: &Run,
    delivery: documents::Delivery,
) -> Result<PublishOutcome, String> {
    let repo = run.config.repo_path.clone();
    let doc_dir = run.config.doc_dir.clone();
    let base = run.delivery_base.clone();
    let file_count = delivery.paths.len();
    let marker = run_id.to_owned();
    let local = tokio::task::spawn_blocking(move || {
        delivery.verify(&repo, &doc_dir)?;
        let Some(base) = base else {
            return Ok(None);
        };
        let message = format!(
            "docs: 自动同步逆向文档（{}，{file_count} 篇文档）",
            base.branch
        );
        let commit = git::commit_reviewed_docs(
            &repo,
            &doc_dir,
            &base,
            &delivery.paths,
            &message,
            &marker,
            || delivery.verify(&repo, &doc_dir),
        )?;
        Ok::<_, String>(commit)
    })
    .await
    .map_err(|error| error.to_string())??;
    let Some(git::LocalDelivery {
        sha: commit_sha,
        index_warning,
    }) = local
    else {
        let protected = !run.protected_documents.is_empty();
        return Ok(PublishOutcome {
            commit_sha: None,
            push_status: if protected { "local-only" } else { "not-run" }.into(),
            detail: if protected {
                "文档已生成并保留在本地；文档目录在运行前已有未提交改动，本轮未自动提交或推送。请核对后手动提交。".into()
            } else if run.delivery_base.is_some() {
                "文档已写入所选文档仓库，本轮没有可提交的改动".into()
            } else {
                "此运行缺少交付基线，文档已保留在本地，请核对后手动提交".into()
            },
        });
    };
    record_local_delivery(guard, run_id, &commit_sha, "推送尚未确认，请核对远端分支").await?;
    let push = if let Some(error) = index_warning {
        Err(error)
    } else if cancelled(guard).is_err() {
        Err("任务已停止，请核对后手动推送".into())
    } else {
        let repo = run.config.repo_path.clone();
        let base = run.delivery_base.clone().ok_or("缺少文档提交基线")?;
        let sha = commit_sha.clone();
        tokio::task::spawn_blocking(move || git::push_reviewed_commit(&repo, &base, &sha))
            .await
            .map_err(|error| error.to_string())?
    };
    let (push_status, detail) = match push {
        Ok(()) => ("ok", format!("文档已提交并推送远端（{file_count} 篇）")),
        Err(error) => ("fail", format!("文档提交已保留在本地。{error}")),
    };
    Ok(PublishOutcome {
        commit_sha: Some(commit_sha),
        push_status: push_status.into(),
        detail,
    })
}

async fn record_local_delivery(
    guard: &JobGuard,
    run_id: &str,
    sha: &str,
    detail: &str,
) -> Result<Run, String> {
    let run = edit_run(&guard.app, &guard.id, run_id, |run| {
        run.view.commit_sha = Some(sha.to_owned());
        run.view.push_status = "not-run".into();
        run.delivery_detail = format!("文档提交已保留在本地。{detail}");
        Ok(run.clone())
    })?;
    let repo = run.config.repo_path.clone();
    let marker = run_id.to_owned();
    let sha = sha.to_owned();
    let _ = tokio::task::spawn_blocking(move || git::clear_delivery(&repo, &marker, &sha)).await;
    Ok(run)
}

fn notification_body(run: &Run) -> String {
    let date = run.view.started_at.get(..10);
    let start = run.request.start_date.as_deref().or(date);
    let end = run.request.end_date.as_deref().or(date);
    if run.engine_driven {
        return crate::reverse_doc_notice::business_notice(
            &run.config.name,
            run.request.kind.name(),
            start,
            end,
            run.notice_summary(),
            run.view.files.len(),
            &run.view.quality,
            research::maintenance_only(run),
            run.view.push_status == "local-only",
        );
    }
    let uncovered = run
        .scene_brief
        .as_ref()
        .filter(|_| run.coverage.is_empty())
        .map(|brief| crate::reverse_doc_notice::uncovered_sources(&brief.sources, &run.summaries))
        .unwrap_or_default();
    crate::reverse_doc_notice::compose(
        &run.config.name,
        run.request.kind.name(),
        start,
        end,
        &run.summaries,
        &run.view.files,
        &run.view.quality,
        &uncovered,
    )
}

async fn finalize_cleanup(app: &AppHandle, id: &str, run_id: &str, run: Run) {
    let outcome = async {
        let dir = draft_path(app, run_id)?;
        tokio::task::spawn_blocking(move || {
            cleanup(&run.config.repo_path, &dir)?;
            unpin_snapshots(&run);
            Ok::<_, String>(())
        })
        .await
        .map_err(|e| e.to_string())??;
        edit_run(app, id, run_id, |run| {
            release_evidence(run);
            run.cleanup_pending = false;
            Ok(())
        })
    }
    .await;
    if let Err(error) = outcome {
        eprintln!("[reverse-doc] draft cleanup: {error}");
    }
}

fn spawn_delivery(guard: JobGuard, run_id: String) {
    tauri::async_runtime::spawn(async move {
        if let Ok(project) = project(&guard.app, &guard.id) {
            if let Ok(run) = project.run(&run_id) {
                deliver(&guard, &run_id, run).await;
            }
        }
    });
}

async fn deliver(guard: &JobGuard, run_id: &str, saved: &Run) {
    let (app, id) = (&guard.app, &guard.id);
    if saved.view.notify_status == "ok" {
        return;
    }
    let body = if saved.notification_body.is_empty() {
        notification_body(saved)
    } else {
        saved.notification_body.clone()
    };
    let body = crate::git_commands::path_for_markdown(&body);
    let hooks = &saved.config.webhooks;
    let mut deliveries = saved.deliveries.clone();
    for (key, kind, url) in [
        ("wecom", WebhookKind::Wecom, &hooks.wecom),
        ("feishu", WebhookKind::Feishu, &hooks.feishu),
        ("dingtalk", WebhookKind::DingTalk, &hooks.dingtalk),
    ] {
        if deliveries.get(key).is_some_and(|result| result == "ok") {
            continue;
        }
        if url.is_empty() {
            deliveries.remove(key);
            continue;
        }
        progress(app, id, run_id, "notify", key, deliveries.len(), 0);
        let sent = match crate::secret_protect::unprotect_secret(url) {
            Ok(address) => wecom_docgen::send_webhook_kind(kind, &address, &body)
                .await
                .is_ok(),
            Err(_) => false,
        };
        let state = if sent { "ok" } else { "fail" };
        deliveries.insert(key.into(), state.into());
        if edit_run(app, id, run_id, |run| {
            run.deliveries.clone_from(&deliveries);
            run.log(&format!("{key} · {state}"));
            Ok(())
        })
        .is_err()
        {
            return;
        }
    }
    let notify = if deliveries.is_empty() {
        "not-run"
    } else if deliveries.values().all(|state| state == "ok") {
        "ok"
    } else {
        "fail"
    };
    let _ = guard.terminal(|| {
        edit_run(app, id, run_id, |run| {
            run.view.notify_status = notify.into();
            run.deliveries = deliveries;
            Ok(())
        })
    });
}

pub(crate) async fn recover(app: &AppHandle) -> Result<(), String> {
    let (delivery, pending_cleanup) = with_db(app, |conn| {
        let mut delivery = Vec::new();
        let mut pending_cleanup = Vec::new();
        for mut project in load_all(conn)? {
            let mut changed = false;
            for run in &mut project.runs {
                if !project.removed
                    && run.view.status == Status::Completed
                    && run.view.notify_status == "pending"
                {
                    delivery.push((project.config.id.clone(), run.view.id.clone()));
                }
                if run.cleanup_pending {
                    pending_cleanup.push((project.config.id.clone(), run.clone()));
                }
                if run.view.status != Status::Running {
                    continue;
                }
                research::interrupt(run);
                run.view.status = Status::Failed;
                run.view.detail = "应用上次退出时任务尚未完成，可以继续已保存的任务".into();
                run.view.finished_at = Some(now_text());
                changed = true;
            }
            if changed {
                save(conn, &project)?;
            }
        }
        Ok((delivery, pending_cleanup))
    })?;
    for (id, run) in pending_cleanup {
        let run_id = run.view.id.clone();
        finalize_cleanup(app, &id, &run_id, run).await;
    }
    for (id, run_id) in delivery {
        if let Ok(guard) = acquire(app, &id) {
            spawn_delivery(guard, run_id);
        }
    }
    let legacy_runs = with_db(app, load_visible)?
        .into_iter()
        .flat_map(|project| {
            let id = project.config.id.clone();
            project
                .runs
                .into_iter()
                .filter(|run| {
                    !run.view.direct_write && run.unfinished() && !run.view.files.is_empty()
                })
                .map(move |run| (id.clone(), run.view.id))
        })
        .collect::<Vec<_>>();
    for (id, run_id) in legacy_runs {
        if let Ok(guard) = acquire(app, &id) {
            if let Err(error) = ensure_direct_documents(&guard, &run_id).await {
                let _ = edit_run(app, &id, &run_id, |run| {
                    run.view.detail = format!("旧任务文档尚未恢复到仓库目录：{error}");
                    Ok(())
                });
            }
        }
    }
    Ok(())
}

pub(crate) async fn auto_tick(app: &AppHandle) -> Result<(), String> {
    let projects = with_db(app, load_visible)?;
    for project in projects {
        if !project.config.schedule_enabled
            || !project.baseline_ready
            || project.runs.iter().any(Run::unfinished)
        {
            continue;
        }
        let Some(slot) = latest_slot(
            &project.config.schedule_time,
            &project.config.cron,
            Local::now(),
        ) else {
            continue;
        };
        if project.last_slot.is_none_or(|last| last < slot) {
            let _ = start(
                app.clone(),
                project.config.id,
                Request {
                    kind: Kind::Incremental,
                    baseline_mode: BaselineMode::Atlas,
                    start_date: None,
                    end_date: None,
                },
                Some(slot),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_mcp_specs_only_offer_bound_enabled_external_services() {
        let rows = || {
            [
                ("reader", "docs", 1, "fixture"),
                ("not-bound", "other", 1, "fixture"),
                ("off", "offline", 0, "fixture"),
                ("internal", "Docgen-Research", 1, "fixture"),
                ("bridge", "nested", 1, "--docgen-readonly-mcp key"),
            ]
            .into_iter()
            .map(|(id, name, enabled, args)| {
                serde_json::from_value(serde_json::json!({
                    "id": id, "name": name, "enabled": enabled, "command": "node", "args": args,
                }))
                .unwrap()
            })
            .collect()
        };
        let ids = ["reader", "missing", "off", "internal", "bridge"].map(String::from);
        let services = project_mcp_specs(rows(), &ids);
        assert_eq!(
            services
                .iter()
                .map(|spec| spec.name.as_str())
                .collect::<Vec<_>>(),
            ["docs"]
        );
        assert!(project_mcp_specs(rows(), &[]).is_empty());
    }

    #[test]
    fn batch_failure_puts_reason_before_file_list() {
        let batch = Batch {
            source: SourceSnapshot {
                path: r"D:\demo\sdk".into(),
                branch: "release".into(),
                sha: "abc123".into(),
            },
            files: vec!["src/a.java".into(), "src/b.java".into()],
            commits: Vec::new(),
            base: None,
            date: "2026-12-04".into(),
            domain_key: None,
            domain_label: None,
            members: Vec::new(),
            host_skips: Vec::new(),
        };
        let detail = batch_failure_detail(
            7,
            822,
            &batch,
            "Internal error: turn failed: Concurrency limit exceeded for user, please retry later（code -32603）",
        );
        let reason_at = detail.find("模型服务并发受限").expect("friendly reason");
        let files_at = detail.find("本批文件：").expect("file list");
        assert!(reason_at < files_at, "{detail}");
        assert!(detail.starts_with("第 8 / 822 批生成失败\n"));
    }

    #[test]
    fn replanning_keeps_completed_batches_and_every_remaining_file() {
        let root =
            std::env::temp_dir().join(format!("reverse-doc-replan-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(root.join("src/orders")).unwrap();
        let repo = root.to_str().unwrap();
        git_stdout(repo, &["init", "-b", "main"]).unwrap();
        for index in 0..20 {
            std::fs::write(
                root.join(format!("src/orders/file-{index:02}.rs")),
                "pub const COUNT: usize = 1;\n",
            )
            .unwrap();
        }
        git_stdout(repo, &["add", "src"]).unwrap();
        git_stdout(
            repo,
            &[
                "-c",
                "user.name=Planner Test",
                "-c",
                "user.email=test@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "fixture",
            ],
        )
        .unwrap();
        let sha = git_stdout(repo, &["rev-parse", "HEAD"]).unwrap();
        let source = SourceSnapshot {
            path: repo.into(),
            branch: "main".into(),
            sha,
        };
        let mut run = new_run(
            fixture_config("replan"),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.batches = (0..20)
            .map(|index| Batch {
                source: source.clone(),
                files: vec![format!("src/orders/file-{index:02}.rs")],
                commits: Vec::new(),
                base: None,
                date: "2026-12-04".into(),
                domain_key: None,
                domain_label: None,
                members: Vec::new(),
                host_skips: Vec::new(),
            })
            .collect();
        run.view.completed_batches = 2;
        run.summaries = vec![
            "first completed batch".into(),
            "second completed batch".into(),
        ];
        let planned = replan_remaining(&run).unwrap();
        assert_eq!(planned.len(), 3);
        assert_eq!(planned[0].files, ["src/orders/file-00.rs"]);
        assert_eq!(planned[1].files, ["src/orders/file-01.rs"]);
        assert_eq!(planned[2].files.len(), 18);
        let all: HashSet<_> = planned
            .iter()
            .flat_map(|batch| batch.files.iter())
            .collect();
        assert_eq!(all.len(), 20);
        assert!(planned.iter().all(|batch| batch.source.sha == source.sha));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn notification_uses_final_business_list_even_with_technical_findings() {
        let mut run = new_run(
            fixture_config("notice"),
            Request {
                kind: Kind::Backfill,
                baseline_mode: BaselineMode::Atlas,
                start_date: Some("2026-12-10".into()),
                end_date: Some("2026-12-16".into()),
            },
        );
        run.view.files.push("doc/报价.md".into());
        run.view.quality = "未发现过时或矛盾".into();
        run.summaries
            .push("## 群通知功能清单\n- 新增｜旧版｜错误结论｜旧规则".into());
        run.research.findings.push(research::Finding {
            topic: "追溯".into(),
            impact: "business".into(),
            conclusion: "调整 inquirySendTime 为 addTime".into(),
            ..Default::default()
        });
        run.research.findings.push(research::Finding {
            topic: "维护".into(),
            impact: "maintenance".into(),
            conclusion: "父 POM 版本更新".into(),
            ..Default::default()
        });
        run.result_summary = "## 功能点\n- 补充技术说明\n## 群通知功能清单\n- 新增｜报价追溯｜可查看原始询价｜采购可核实报价来源\n- 修复｜重复报价｜同一报价仅展示一次｜采购可准确核对数量".into();
        let body = notification_body(&run);
        assert!(
            body.contains("【新增】报价追溯 · 可查看原始询价。采购可核实报价来源"),
            "{body}"
        );
        assert!(body.contains("【修复】重复报价") && body.contains("质量检查：已通过"));
        for text in ["旧版", "技术说明", "addTime", "POM", "维护说明"] {
            assert!(!body.contains(text), "{body}");
        }
        run.result_summary = "## 业务摘要\n- 支持按日期查询报价\n- 调整 inquirySendTime 为 addTime\n## 群通知功能清单\n无".into();
        let body = notification_body(&run);
        assert!(
            body.contains("支持按日期查询报价") && !body.contains("addTime"),
            "{body}"
        );
        run.result_summary = "## 群通知功能清单\n无".into();
        let body = notification_body(&run);
        assert!(
            !body.contains("未发现业务变化") && !body.contains("addTime"),
            "{body}"
        );
        run.research.findings.remove(0);
        let body = notification_body(&run);
        assert!(body.contains("本次仅涉及维护，未发现业务变化。"), "{body}");
        assert!(!body.contains("POM") && !body.contains("旧版"));
    }

    #[test]
    fn completed_notification_is_retained_after_batch_evidence_is_released() {
        let mut run = new_run(
            fixture_config("notice"),
            Request {
                kind: Kind::Backfill,
                baseline_mode: BaselineMode::Atlas,
                start_date: Some("2026-12-01".into()),
                end_date: Some("2026-12-04".into()),
            },
        );
        run.summaries.push("## 业务更新\n- 商机去重：支持按坐席设置重复间隔，关闭后保留已选分钟数。\n## 功能点\n- 补充文档说明。".into());
        run.view.files.push("doc/商机规则.md".into());
        run.view.quality = "未发现过时或矛盾".into();
        run.notification_body = notification_body(&run);
        release_evidence(&mut run);
        let restored: Run = serde_json::from_str(&serde_json::to_string(&run).unwrap()).unwrap();
        assert!(restored.summaries.is_empty());
        assert!(restored.notification_body.contains("按坐席设置重复间隔"));
        assert!(restored
            .notification_body
            .contains("2026-12-01 至 2026-12-04"));
        assert!(!restored.notification_body.contains("doc/"));
    }

    #[tokio::test]
    #[ignore = "requires an installed and configured DeepSeek Harness"]
    async fn dsh_catalog_starts_its_standalone_engine_before_listing_models() {
        let path = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let catalog = reverse_doc_dsh_models(path, true)
            .await
            .expect("standalone DSH model catalog");
        assert!(catalog.groups.iter().any(|group| !group.options.is_empty()));
    }

    #[test]
    fn grouping_hides_only_unused_single_repository_entries() {
        let conn = Connection::open_in_memory().unwrap();
        db_schema(&conn).unwrap();
        let source = |name: &str| Source {
            path: format!("D:/prod/{name}"),
            branch: "main".into(),
        };
        let default_child = |name: &str| {
            let source = source(name);
            let mut cfg = fixture_config(&for_id(&source.path));
            cfg.name = name.into();
            cfg.repo_path = source.path.clone();
            cfg.sources = vec![source];
            cfg.schedule_enabled = false;
            Project::new(cfg)
        };
        let empty = default_child("backend");
        let mut customized = default_child("frontend");
        customized.config.system_prompt = "Keep existing instructions".into();
        let unselected = default_child("service");
        save(&conn, &empty).unwrap();
        save(&conn, &customized).unwrap();
        save(&conn, &unselected).unwrap();

        let mut group = fixture_config(&for_id("D:/prod"));
        group.workspace_path = "D:/prod".into();
        group.repo_path = source("backend").path;
        group.sources = vec![source("backend"), source("frontend")];
        hide_unused_children(
            &conn,
            &group,
            &HashMap::from([
                (source("backend").path, "doc".into()),
                (source("frontend").path, "doc".into()),
            ]),
        )
        .unwrap();
        assert!(load(&conn, &empty.config.id).unwrap().unwrap().removed);
        assert!(!load(&conn, &customized.config.id).unwrap().unwrap().removed);
        assert!(!load(&conn, &unselected.config.id).unwrap().unwrap().removed);
    }

    pub(super) fn fixture_config(id: &str) -> ProjectConfig {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "repoPath": id, "docDir": "doc",
            "targetBranch": TARGET_BRANCH, "sources": [], "engine": "tianji", "modelId": "",
            "dshModel": "", "dshEffort": "", "systemPrompt": "", "qualityPrompt": "",
            "qualityCheck": true, "scheduleEnabled": true, "scheduleTime": "23:00",
            "cron": "", "autoPush": false, "webhooks": {}
        }))
        .unwrap()
    }

    #[test]
    fn discarding_failed_run_persists_closed_status_and_keeps_written_documents() {
        let conn = Connection::open_in_memory().unwrap();
        db_schema(&conn).unwrap();
        let config = fixture_config("close-run");
        let mut run = new_run(
            config.clone(),
            Request {
                kind: Kind::Backfill,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.view.status = Status::Failed;
        run.view.direct_write = true;
        run.view.files.push("doc/orders.md".into());
        let finished_at = "2026-12-18T21:00:00+08:00";
        run.view.finished_at = Some(finished_at.into());
        run.discard().unwrap();
        let mut project = Project::new(config);
        let run_id = run.view.id.clone();
        project.runs.push(run);
        save(&conn, &project).unwrap();

        let saved = load(&conn, &project.config.id).unwrap().unwrap();
        let saved_run = saved.run(&run_id).unwrap();
        assert!(saved_run.view.status == Status::Discarded);
        assert_eq!(saved_run.view.finished_at.as_deref(), Some(finished_at));
        assert_eq!(saved_run.view.files, ["doc/orders.md"]);
        assert_eq!(saved_run.next_action(), None);
        assert!(!saved_run.unfinished());
        assert!(saved_run.cleanup_pending);
    }

    #[test]
    fn discard_only_closes_inactive_runs_and_hides_legacy_draft_files() {
        let mut run = new_run(
            fixture_config("legacy"),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.view.direct_write = false;
        run.view.files.push("doc/draft.md".into());
        for status in [Status::Running, Status::Completed] {
            run.view.status = status;
            assert!(run.discard().is_err());
            assert!(run.view.status == status);
            assert!(!run.cleanup_pending);
        }
        run.view.status = Status::Draft;
        run.discard().unwrap();
        assert!(run.view.status == Status::Discarded);
        assert!(run.view.finished_at.is_some());
        assert!(run.view.files.is_empty());
        assert!(run.cleanup_pending);
    }

    #[test]
    fn new_runs_capture_each_scene_without_changing_legacy_json() {
        let mut config = fixture_config("policy");
        assert!(config.scene_prompts.is_empty());
        let mut ids = HashSet::new();
        for (kind, baseline_mode, key) in [
            (Kind::Baseline, BaselineMode::Atlas, "baseline-atlas"),
            (Kind::Baseline, BaselineMode::Exhaustive, "baseline"),
            (Kind::Incremental, BaselineMode::Atlas, "incremental"),
            (Kind::Backfill, BaselineMode::Atlas, "backfill"),
        ] {
            let mut run = new_run(
                config.clone(),
                Request {
                    kind,
                    baseline_mode,
                    start_date: None,
                    end_date: None,
                },
            );
            assert!(run.scene_prompt.is_none());
            assert_eq!(scene_kind(&run.request), key);
            run.capture_policy(&config, None);
            assert_eq!(
                run.scene_prompt.as_deref(),
                Some(model::default_scene_prompt(key))
            );
            assert_eq!(run.view.custom_policy, Some(false));
            assert!(ids.insert(run.view.policy_id.clone()));
            let original = run.view.policy_id.clone();
            config.scene_prompts.insert(key.into(), "项目专用".into());
            run.capture_policy(&config, None);
            assert_eq!(run.scene_prompt.as_deref(), Some("项目专用"));
            assert_eq!(run.view.custom_policy, Some(true));
            assert_ne!(run.view.policy_id, original);
            config.scene_prompts.remove(key);
            run.capture_policy(&config, None);
            assert_eq!(run.view.policy_id, original);
        }
    }

    #[test]
    fn catalog_doc_skill_policy_captures_saved_copy_and_scoped_file_for_both_engines() {
        let root =
            std::env::temp_dir().join(format!("reverse-doc-skill-{:x}", rand::random::<u64>()));
        let repo = root.join("doc-repo");
        let folder = Path::new(".ai-workbench/skills/reverse-doc");
        let project_body = "工作区专用规则\n".repeat(1500);
        for (directory, body) in [(&root, project_body.as_str()), (&repo, "文档仓专用规则")]
        {
            let directory = directory.join(folder);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(
                directory.join("SKILL.md"),
                format!("---\ndescription: 项目规则\n---\n{body}"),
            )
            .unwrap();
        }

        let builtin = crate::im_services::builtins()
            .into_iter()
            .find(|skill| skill.name == "reverse-doc")
            .unwrap();
        let mut copy = builtin.clone();
        copy.name = format!("reverse-doc-copy-{:x}", rand::random::<u64>());
        copy.source = "custom".into();
        copy.body = format!("{}\n{}", copy.body, "保存后的自定义规则\n".repeat(1200));
        let mut conn = Connection::open_in_memory().unwrap();
        crate::im_workspace::init(&conn).unwrap();
        crate::im_workspace::save(
            &mut conn,
            serde_json::json!({
                "schemaVersion": 1, "revision": 0, "accounts": [], "profiles": [], "connectors": [],
                "skills": [copy, builtin]
            }),
        )
        .unwrap();
        let mut workspace = crate::im_workspace::load(&conn).unwrap().unwrap();
        let mut config = fixture_config(repo.to_str().unwrap());
        config.workspace_path = root.to_str().unwrap().into();
        let mut run = new_run(
            config.clone(),
            Request {
                kind: Kind::Incremental,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );

        for engine in ["tianji", "dsh"] {
            config.engine = engine.into();
            for (name, source, body) in [
                (copy.name.as_str(), "custom", copy.body.as_str()),
                ("reverse-doc", "project", project_body.as_str()),
            ] {
                config.doc_skill = name.into();
                run.capture_policy(&config, Some(&workspace));
                let section = run.scene_skill.as_deref().unwrap();
                assert_eq!(
                    section,
                    format!("\n\n## 文档规范（技能：{name} · {source}）\n{body}")
                );
            }
        }

        let enabled_policy = run.view.policy_id.clone();
        workspace["skills"][1]["enabled"] = false.into();
        let disabled = crate::im_workspace::save(&mut conn, workspace).unwrap();
        run.capture_policy(&config, Some(&disabled));
        assert_eq!(run.scene_skill.as_deref(), Some(""));
        assert_ne!(run.view.policy_id, enabled_policy);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn disabling_review_keeps_the_schedule() {
        let mut config = fixture_config("disabled-review");
        config.quality_check = false;
        let mut project = Project::new(config);
        project.baseline_ready = true;
        assert!(project.clone().view().next_run_at.is_some());
        assert!(project.last_slot.is_none());
    }

    #[test]
    fn backfill_awaiting_review_resumes_at_the_saved_checkpoint() {
        let config = fixture_config("review-resume");
        let mut run = new_run(
            config.clone(),
            Request {
                kind: Kind::Backfill,
                baseline_mode: BaselineMode::Atlas,
                start_date: Some("2026-12-16".into()),
                end_date: Some("2026-12-18".into()),
            },
        );
        run.structured_quality = true;
        run.tracked_writes = true;
        run.prepared = true;
        run.capture_policy(&config, None);
        run.view.status = Status::Failed;
        run.view.phase = "quality".into();
        run.view.completed_batches = 1;
        run.view.files.push("doc/orders.md".into());
        assert_eq!(run.next_action(), Some(NextAction::Verify));
        assert!(prepare_delivery(&run)
            .err()
            .unwrap()
            .contains("独立质检尚未通过"));
        let mut project = Project::new(config.clone());
        project.config.quality_check = false;
        project.runs.push(run.clone());
        let view = project.view().runs.pop().unwrap();
        assert_eq!(view.next_action, Some(NextAction::Verify));
        assert_eq!(view.files, ["doc/orders.md"]);

        run.config.quality_check = false;
        assert!(
            !run.review_allows_delivery(),
            "the host still has to verify coverage"
        );
        run.skip_review();
        assert!(!run.review_approved());
        assert_eq!(run.next_action(), Some(NextAction::Deliver));
        run.config.quality_check = true;
        assert!(
            !run.review_allows_delivery(),
            "a skipped review cannot satisfy an enabled review"
        );

        run.view.quality_review = Some(research::QualityReview {
            verdict: research::QualityVerdict::Approved,
            issues: vec![],
            checked_evidence: 1,
            evidence: vec![],
        });
        assert_eq!(run.next_action(), Some(NextAction::Deliver));
        run.view.status = Status::Completed;
        run.view.notify_status = "fail".into();
        assert_eq!(run.next_action(), Some(NextAction::Notify));
    }

    #[test]
    fn disabling_independent_review_does_not_discard_pending_coverage_repair() {
        let config = fixture_config("pending-coverage");
        let mut run = new_run(
            config,
            Request {
                kind: Kind::Backfill,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.structured_quality = true;
        run.view.completed_batches = 1;
        run.view.quality_review = Some(research::QualityReview {
            verdict: research::QualityVerdict::Blocked,
            issues: vec![],
            checked_evidence: 0,
            evidence: vec![],
        });
        run.research.last_blockers = "独立质检发现阻断项".into();
        run.pending_repair = "覆盖核验发现以下问题".into();
        assert!(!run.disabled_review_replaces_pending_repair(false));
        run.pending_repair.clone_from(&run.research.last_blockers);
        assert!(!run.disabled_review_replaces_pending_repair(true));
        assert!(run.disabled_review_replaces_pending_repair(false));
    }

    #[test]
    fn skipped_review_can_deliver_only_the_pinned_document_bytes() {
        let root = std::env::temp_dir().join(format!(
            "reverse-doc-skip-delivery-{:x}",
            rand::random::<u64>()
        ));
        let repo = root.join("repo");
        let storage = root.join("snapshot");
        std::fs::create_dir_all(repo.join("doc")).unwrap();
        let repo_path = repo.to_str().unwrap();
        git_stdout(repo_path, &["init", "-b", "main"]).unwrap();
        git_stdout(
            repo_path,
            &[
                "-c",
                "user.name=Docs Test",
                "-c",
                "user.email=test@localhost",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "--allow-empty",
                "-m",
                "fixture",
            ],
        )
        .unwrap();
        let mut config = fixture_config(repo_path);
        config.quality_check = false;
        let mut run = new_run(
            config,
            Request {
                kind: Kind::Backfill,
                baseline_mode: BaselineMode::Atlas,
                start_date: Some("2026-12-16".into()),
                end_date: Some("2026-12-18".into()),
            },
        );
        run.structured_quality = true;
        run.delivery_base = Some(git::delivery_base(repo_path).unwrap());
        run.before_documents = Some(documents::snapshot(repo_path, "doc", &storage).unwrap());
        let path = repo.join("doc/orders.md");
        std::fs::write(&path, "# Orders\n").unwrap();
        run.latest_documents = Some(documents::snapshot(repo_path, "doc", &storage).unwrap());
        run.skip_review();
        let delivery = prepare_delivery(&run).unwrap();
        assert_eq!(
            delivery
                .paths
                .get("doc/orders.md")
                .and_then(Option::as_deref),
            Some(b"# Orders\n".as_slice())
        );
        assert!(notification_body(&run).contains("质量检查：已跳过"));
        std::fs::write(&path, "# Manual edit\n").unwrap();
        assert!(prepare_delivery(&run).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dirty_docs_are_protected_without_blocking_generation() {
        let root =
            std::env::temp_dir().join(format!("reverse-doc-protected-{:x}", rand::random::<u64>()));
        let repo = root.join("repo");
        let repo_path = repo.to_str().unwrap();
        std::fs::create_dir_all(repo.join("doc/updates")).unwrap();
        git_stdout(repo_path, &["init", "-b", "main"]).unwrap();
        git_stdout(repo_path, &["config", "core.autocrlf", "false"]).unwrap();
        let write = |path: &str, body: &str| std::fs::write(repo.join(path), body).unwrap();
        write("doc/staged.md", "original");
        write("doc/deleted.md", "original");
        write("doc/index.html", "original");
        git_stdout(repo_path, &["add", "doc"]).unwrap();
        git_stdout(
            repo_path,
            &[
                "-c",
                "user.name=Docs Test",
                "-c",
                "user.email=test@localhost",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "-m",
                "fixture",
            ],
        )
        .unwrap();
        let head = git_stdout(repo_path, &["rev-parse", "HEAD"]).unwrap();
        write("outside.txt", "unrelated");
        git_stdout(repo_path, &["add", "outside.txt"]).unwrap();

        let mut config = fixture_config(repo_path);
        config.auto_push = true;
        config.quality_check = false;
        config.git_tools = false;
        config.sources.push(Source {
            path: repo_path.into(),
            branch: "main".into(),
        });
        let mut run = new_run(
            config.clone(),
            Request {
                kind: Kind::Incremental,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.structured_quality = true;
        run.tracked_writes = true;
        run.capture_policy(&config, None);
        let storage = root.join("snapshots");
        let (_, clean_base, clean_paths) = initial_document_state(&run, &storage).unwrap();
        assert!(clean_base.is_some());
        assert!(
            clean_paths.is_empty(),
            "changes outside doc do not disable delivery"
        );

        let daily = run.daily_log_path().unwrap();
        write("doc/staged.md", "staged version");
        git_stdout(repo_path, &["add", "doc/staged.md"]).unwrap();
        write("doc/staged.md", "worktree version");
        write("doc/index.html", "manual portal edit");
        write("doc/草稿 test.md", "manual draft");
        write(&daily, "manual log");
        std::fs::remove_file(repo.join("doc/deleted.md")).unwrap();
        let mut project = Project::new(config);
        project.baseline_ready = true;
        let inputs = prepare(&project, &run, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert_eq!(
            inputs.base, head,
            "native Git being off does not block pinned source collection"
        );

        let (before, base, paths) = initial_document_state(&run, &storage).unwrap();
        assert!(
            base.is_none(),
            "do not auto-commit when document edits predate the run"
        );
        assert_eq!(paths.len(), 5);
        run.protected_documents = paths;
        run.delivery_base = base;
        for path in [
            "doc/STAGED.md",
            "doc/deleted.md",
            "doc/草稿 test.md",
            "doc/index.html",
            &daily,
        ] {
            assert!(run.check_document_editable(path).is_err(), "{path}");
        }
        let fresh = "doc/generated.md";
        run.check_document_editable(fresh).unwrap();
        run.latest_documents = Some(before.tracked_write(fresh, "# Generated", None).unwrap());
        run.before_documents = Some(before);
        run.skip_review();
        let delivery = prepare_delivery(&run).unwrap();
        assert!(delivery.daily.is_none());
        assert_eq!(
            delivery
                .paths
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [fresh]
        );
        delivery.verify(repo_path, "doc").unwrap();
        assert_eq!(git_stdout(repo_path, &["rev-parse", "HEAD"]).unwrap(), head);
        assert_eq!(
            git_stdout(repo_path, &["show", ":doc/staged.md"]).unwrap(),
            "staged version"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("doc/staged.md")).unwrap(),
            "worktree version"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join(&daily)).unwrap(),
            "manual log"
        );
        write("doc/草稿 test.md", "edited during run");
        assert!(prepare_delivery(&run).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resume_action_matches_checkpoints_and_delivery_state() {
        let config = fixture_config("resume");
        let mut run = new_run(
            config.clone(),
            Request {
                kind: Kind::Incremental,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.capture_policy(&config, None);
        run.view.status = Status::Failed;
        assert_eq!(run.next_action(), Some(NextAction::Retry));
        run.prepared = true;
        assert_eq!(run.next_action(), Some(NextAction::Generate));
        run.view.completed_batches = 1;
        assert_eq!(run.next_action(), Some(NextAction::Verify));
        assert!(run.can_adopt_documents_for_verification());
        run.view.quality_review = Some(research::QualityReview {
            verdict: research::QualityVerdict::Approved,
            issues: Vec::new(),
            checked_evidence: 1,
            evidence: Vec::new(),
        });
        assert_eq!(run.next_action(), Some(NextAction::Deliver));
        assert!(!run.can_adopt_documents_for_verification());
        run.view.quality_review = None;
        run.view.phase = "publish".into();
        assert_eq!(run.next_action(), Some(NextAction::Deliver));
        assert!(!run.can_adopt_documents_for_verification());
        run.view.phase = "quality".into();
        run.pending_repair = "核对消费端".into();
        assert_eq!(run.next_action(), Some(NextAction::Repair));
        run.view.status = Status::Completed;
        run.view.push_status = "fail".into();
        assert_eq!(run.next_action(), None);
        run.view.notify_status = "fail".into();
        assert_eq!(run.next_action(), Some(NextAction::Notify));
        run.view.files = vec![run.daily_log_path().unwrap()];
        assert!(!run.has_document_updates());
        run.view.files.push("doc/orders.md".into());
        assert!(run.has_document_updates());
    }

    #[test]
    fn verified_empty_checklist_skips_group_notification() {
        let mut config = fixture_config("notice");
        config.webhooks.wecom = "https://example.invalid/hook".into();
        let mut run = new_run(
            config,
            Request {
                kind: Kind::Incremental,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.view.files = vec!["doc/orders.md".into()];
        run.result_summary =
            "## 群通知功能清单\n无。（本批仅换锚，无任何可确认的功能或规则变化。）".into();
        assert!(run.has_document_updates());
        assert!(!run.should_notify());
        run.result_summary =
            "## 群通知功能清单\n- 修复｜商品导入｜按批次统计失败数｜运营可核对导入结果".into();
        assert!(run.should_notify());
        run.result_summary = "## 本轮成果\n- 仅换锚与批次登记".into();
        assert!(run.should_notify());
    }

    #[derive(Default)]
    struct CountingRepositories {
        roots: usize,
        resolved_root: Option<String>,
        branches: usize,
        validations: Vec<(String, String)>,
    }

    impl ConfigRepositories for CountingRepositories {
        fn root(&mut self, path: &str) -> Result<String, String> {
            self.roots += 1;
            Ok(self.resolved_root.clone().unwrap_or_else(|| path.into()))
        }
        fn branch(&mut self, _: &str) -> Result<String, String> {
            self.branches += 1;
            Ok("main".into())
        }
        fn validate_branch(&mut self, path: &str, branch: &str) -> Result<(), String> {
            self.validations.push((path.into(), branch.into()));
            if branch == "missing" {
                Err("missing branch".into())
            } else {
                Ok(())
            }
        }
    }

    fn saved_settings_fixture() -> ProjectConfig {
        let mut config = fixture_config("D:/qa/repo");
        config.id = for_id(&config.repo_path);
        config.sources = vec![Source {
            path: config.repo_path.clone(),
            branch: "main".into(),
        }];
        config
    }

    #[test]
    fn settings_save_skips_git_for_non_repository_edits() {
        let old = saved_settings_fixture();
        let mut draft = old.clone();
        draft.name = " new name ".into();
        draft.model_id = "new-model".into();
        draft.system_prompt = "custom instructions".into();
        draft.schedule_time = "12:30".into();
        draft.webhooks.feishu = "https://example.invalid/hook".into();
        let mut repos = CountingRepositories::default();
        let saved = normalize_config_for_save(draft, Some(&old), &mut repos).unwrap();
        assert_eq!(saved.name, "new name");
        assert_eq!(repos.roots + repos.branches + repos.validations.len(), 0);
        assert!(saved.webhooks.feishu.starts_with("enc:v1:") || !cfg!(windows));
    }

    #[test]
    fn notice_prompt_is_an_optional_normalized_project_setting() {
        let old = saved_settings_fixture();
        assert!(old.notice_prompt.is_empty());
        assert!(serde_json::to_value(&old)
            .unwrap()
            .get("noticePrompt")
            .is_none());
        let defaults = reverse_doc_prompt_defaults();
        assert_eq!(defaults.notice_prompt, model::DEFAULT_NOTICE_PROMPT);

        let mut repos = CountingRepositories::default();
        let mut draft = old.clone();
        draft.notice_prompt = "  从采购人员角度说明变化\n".into();
        let saved = normalize_config_for_save(draft, Some(&old), &mut repos).unwrap();
        assert_eq!(saved.notice_prompt, "从采购人员角度说明变化");
        let mut reloaded: ProjectConfig =
            serde_json::from_value(serde_json::to_value(saved).unwrap()).unwrap();
        assert_eq!(reloaded.notice_prompt, "从采购人员角度说明变化");
        reloaded.notice_prompt = defaults.notice_prompt.into();
        let restored = normalize_config_for_save(reloaded, Some(&old), &mut repos).unwrap();
        assert_eq!(restored.fingerprint(), old.fingerprint());
        assert_eq!(repos.roots + repos.branches + repos.validations.len(), 0);
    }

    #[test]
    fn notice_prompt_retry_drops_only_the_old_writer_session() {
        let mut config = fixture_config("notice-retry");
        let mut run = new_run(
            config.clone(),
            Request {
                kind: Kind::Incremental,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.writer_session = Some(model::WriterCheckpoint {
            scope: "scope".into(),
            id: "session".into(),
        });
        config.notice_prompt = "优先说明采购流程".into();
        config.webhooks.feishu = "https://example.invalid/hook".into();
        run.refresh_notice_prompt(&config);
        assert!(run.config.notice_prompt.is_empty());
        assert!(run.writer_session.is_some());
        assert!(
            !run.config.webhooks.configured(),
            "updating guidance must not add a channel to a run"
        );

        run.config.webhooks = config.webhooks.clone();
        run.view.completed_batches = 1;
        run.pending_repair = "核对消费端".into();
        run.refresh_notice_prompt(&run.config.clone());
        assert!(
            run.writer_session.is_some(),
            "unchanged guidance keeps the writer session"
        );
        run.refresh_notice_prompt(&config);
        assert_eq!(run.config.notice_prompt, config.notice_prompt);
        assert!(run.writer_session.is_none());
        assert_eq!(run.view.completed_batches, 1);
        assert_eq!(run.writer_step(), NextAction::Repair);
    }

    #[test]
    fn settings_save_validates_only_changed_sources() {
        let old = saved_settings_fixture();
        let mut draft = old.clone();
        draft.sources.push(Source {
            path: "D:/qa/other".into(),
            branch: "develop".into(),
        });
        let mut repos = CountingRepositories::default();
        normalize_config_for_save(draft, Some(&old), &mut repos).unwrap();
        assert_eq!(repos.roots, 1);
        assert_eq!(
            repos.validations,
            vec![("D:/qa/other".into(), "develop".into())]
        );

        let mut draft = old.clone();
        draft.sources[0].branch = "missing".into();
        assert!(normalize_config_for_save(draft, Some(&old), &mut repos).is_err());
    }

    #[test]
    fn settings_save_rechecks_shared_root_before_changing_branch() {
        let old = saved_settings_fixture();
        for branch in ["other", ""] {
            let mut draft = old.clone();
            draft.sources[0].branch = branch.into();
            let mut repos = CountingRepositories {
                resolved_root: Some("D:/qa".into()),
                ..Default::default()
            };
            let error = normalize_config_for_save(draft, Some(&old), &mut repos)
                .err()
                .unwrap();
            assert!(error.contains("根目录"), "{error}");
            assert_eq!(repos.roots, 1);
            assert_eq!(repos.branches + repos.validations.len(), 0);
        }
    }

    #[test]
    fn settings_save_resolves_blank_branch_and_reuses_duplicate_root() {
        let mut draft = saved_settings_fixture();
        draft.sources[0].branch.clear();
        let mut repos = CountingRepositories::default();
        normalize_config_for_save(draft, None, &mut repos).unwrap();
        assert_eq!(
            repos.roots, 1,
            "document and source root must share one lookup"
        );
        assert_eq!(repos.branches, 1);
        assert_eq!(repos.validations.len(), 1);
    }

    #[test]
    fn settings_save_keeps_directory_and_duplicate_checks_on_fast_path() {
        let old = saved_settings_fixture();
        let mut draft = old.clone();
        draft.doc_dir = "../outside".into();
        let mut repos = CountingRepositories::default();
        assert!(normalize_config_for_save(draft, Some(&old), &mut repos).is_err());
        let mut draft = old.clone();
        draft.sources.push(draft.sources[0].clone());
        assert!(normalize_config_for_save(draft, Some(&old), &mut repos).is_err());
        assert_eq!(repos.roots, 0);
    }

    #[test]
    fn settings_save_live_fast_path_does_not_require_repository_to_exist() {
        // An ordinary preference change must remain editable after a source is
        // moved/deleted. Any accidental live Git call makes this test fail.
        let mut old = saved_settings_fixture();
        old.repo_path = std::env::temp_dir()
            .join(format!("reverse-doc-missing-{:x}", rand::random::<u128>()))
            .to_string_lossy()
            .into_owned();
        old.id = for_id(&old.repo_path);
        old.sources[0].path = old.repo_path.clone();
        let mut draft = old.clone();
        draft.name = "Updated preferences".into();
        let started = std::time::Instant::now();
        for _ in 0..100 {
            normalize_config_for_save(draft.clone(), Some(&old), &mut LiveConfigRepositories)
                .unwrap();
        }
        eprintln!(
            "ordinary settings normalization: {:?} / 100 saves (no Git)",
            started.elapsed()
        );
    }

    #[test]
    fn settings_save_keeps_workspace_and_schedule_validation() {
        let mut old = saved_settings_fixture();
        old.workspace_path = "D:/qa".into();
        let mut draft = old.clone();
        draft.sources.push(Source {
            path: "D:/outside/repo".into(),
            branch: "main".into(),
        });
        let mut repos = CountingRepositories::default();
        assert!(normalize_config_for_save(draft, Some(&old), &mut repos)
            .err()
            .unwrap()
            .contains("来源仓必须位于"));
        let mut draft = old.clone();
        draft.schedule_time = "25:99".into();
        assert!(normalize_config_for_save(draft, Some(&old), &mut repos).is_err());
    }

    #[test]
    fn settings_save_rejects_webhook_rotation_before_save_starts() {
        let conn = Connection::open_in_memory().unwrap();
        db_schema(&conn).unwrap();
        let old = saved_settings_fixture();
        let opened = Project::new(old.clone()).view();
        let mut changed = old.clone();
        changed.webhooks.wecom = "enc:v1:rotated".into();
        save(&conn, &Project::new(changed)).unwrap();

        let expected = Some(opened.config_fingerprint.as_str());
        assert!(load_for_save(&conn, &old.id, expected).is_err());
        let mut draft = old.clone();
        draft.schedule_time = "12:30".into();
        assert!(commit_config(&conn, draft, expected).is_err());
        let saved = load(&conn, &old.id).unwrap().unwrap();
        assert_eq!(saved.config.webhooks.wecom, "enc:v1:rotated");
        assert_eq!(saved.config.schedule_time, old.schedule_time);
    }

    #[test]
    fn settings_save_commit_checks_concurrency_and_keeps_latest_run_state() {
        let conn = Connection::open_in_memory().unwrap();
        db_schema(&conn).unwrap();
        let old = saved_settings_fixture();
        let fingerprint = old.fingerprint();
        let expected = Some(fingerprint.as_str());
        let mut project = Project::new(old.clone());
        project.baseline_ready = true;
        project
            .cursors
            .insert(old.repo_path.clone(), "latest-sha".into());
        project.runs.push(new_run(
            old.clone(),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        ));
        save(&conn, &project).unwrap();
        let mut draft = old.clone();
        draft.name = "updated".into();
        let view = commit_config(&conn, draft.clone(), expected).unwrap();
        assert_eq!(view.config_fingerprint, draft.fingerprint());
        assert_eq!(view.runs.len(), 1);
        assert_eq!(view.cursors.get(&old.repo_path).unwrap(), "latest-sha");
        assert!(view.baseline_ready);
        assert!(
            commit_config(&conn, old.clone(), expected).is_err(),
            "another save during validation must conflict"
        );

        project.removed = true;
        save(&conn, &project).unwrap();
        assert!(commit_config(&conn, draft, expected).is_err());
    }

    #[test]
    fn settings_save_commit_keeps_running_restrictions_and_cursor_resets() {
        let conn = Connection::open_in_memory().unwrap();
        db_schema(&conn).unwrap();
        let old = saved_settings_fixture();
        let fingerprint = old.fingerprint();
        let expected = Some(fingerprint.as_str());
        let mut project = Project::new(old.clone());
        project.baseline_ready = true;
        project.cursors.insert(old.repo_path.clone(), "sha".into());
        project.runs.push(new_run(
            old.clone(),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        ));
        save(&conn, &project).unwrap();
        let mut draft = old.clone();
        draft.doc_dir = "manual".into();
        assert!(commit_config(&conn, draft.clone(), expected).is_err());
        project.runs.clear();
        save(&conn, &project).unwrap();
        let saved = commit_config(&conn, draft, expected).unwrap();
        assert!(!saved.baseline_ready);
        assert!(saved.cursors.is_empty());
    }

    #[test]
    fn webhook_test_resolves_saved_and_unsaved_addresses() {
        let hooks = Webhooks {
            wecom: crate::secret_protect::protect_secret("https://example.invalid/wecom").unwrap(),
            feishu: "https://example.invalid/feishu".into(),
            dingtalk: String::new(),
        };
        assert_eq!(
            hooks.test_address(WebhookKind::Wecom, None).unwrap(),
            "https://example.invalid/wecom"
        );
        assert_eq!(
            hooks.test_address(WebhookKind::Feishu, None).unwrap(),
            "https://example.invalid/feishu"
        );
        assert_eq!(
            hooks
                .test_address(WebhookKind::Wecom, Some(" https://example.invalid/new "))
                .unwrap(),
            "https://example.invalid/new"
        );
        assert_eq!(
            hooks
                .test_address(WebhookKind::DingTalk, Some("https://example.invalid/new"))
                .unwrap(),
            "https://example.invalid/new"
        );
        assert!(hooks.test_address(WebhookKind::Wecom, Some("")).is_err());
        assert!(hooks.test_address(WebhookKind::DingTalk, None).is_err());
        assert!(serde_json::from_str::<WebhookKind>(r#""unknown""#).is_err());
        assert!(matches!(
            serde_json::from_str::<WebhookKind>(r#""dingtalk""#).unwrap(),
            WebhookKind::DingTalk
        ));
    }

    #[test]
    fn removing_one_workspace_keeps_other_workspaces_and_restores_saved_state() {
        let conn = Connection::open_in_memory().unwrap();
        db_schema(&conn).unwrap();
        let mut first = Project::new(fixture_config("first"));
        first.baseline_ready = true;
        first.cursors.insert("source".into(), "checkpoint".into());
        let mut run = new_run(
            first.config.clone(),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.view.status = Status::Draft;
        let run_id = run.view.id.clone();
        first.runs.push(run);
        save(&conn, &first).unwrap();
        save(&conn, &Project::new(fixture_config("second"))).unwrap();

        first.remove_from_workbench().unwrap();
        save(&conn, &first).unwrap();
        let visible = load_visible(&conn).unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].config.id, "second");

        let mut restored = load(&conn, "first").unwrap().unwrap();
        restored.restore_to_workbench();
        save(&conn, &restored).unwrap();
        assert_eq!(load_visible(&conn).unwrap().len(), 2);
        assert!(restored.baseline_ready);
        assert_eq!(restored.cursors["source"], "checkpoint");
        assert_eq!(restored.runs[0].view.id, run_id);
        assert!(!restored.config.schedule_enabled);
    }

    #[test]
    fn a_running_workspace_cannot_be_removed() {
        let mut project = Project::new(fixture_config("running"));
        project.runs.push(new_run(
            project.config.clone(),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        ));
        assert!(project.remove_from_workbench().is_err());
        assert!(!project.removed);
        assert!(project.config.schedule_enabled);
    }

    #[test]
    fn scheduling_coalesces_a_missed_day_and_honors_a_consumed_slot() {
        use chrono::TimeZone;
        let now = Local
            .with_ymd_and_hms(2026, 12, 3, 8, 0, 0)
            .single()
            .unwrap();
        assert_eq!(
            latest_slot("23:00", "", now).unwrap().to_string(),
            "2026-12-02 23:00:00"
        );
    }

    #[test]
    fn backfill_does_not_move_daily_source_positions() {
        let cursors = BTreeMap::from([("source".to_string(), "old".to_string())]);
        let heads = BTreeMap::from([("source".to_string(), "new".to_string())]);
        let mut actual = cursors.clone();
        advance_cursors(&mut actual, Kind::Backfill, &heads);
        assert_eq!(actual, cursors);
        advance_cursors(&mut actual, Kind::Incremental, &heads);
        assert_eq!(actual, heads);
    }

    #[test]
    fn reset_cursors_clears_checkpoints_but_keeps_baseline() {
        let mut project = Project::new(fixture_config("reset-cursors"));
        project.baseline_ready = true;
        project.cursors.insert(
            "D:/repo/a".into(),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        );
        project
            .cursor_branches
            .insert("D:/repo/a".into(), "release".into());
        project.reset_cursors();
        assert!(project.baseline_ready);
        assert!(project.cursors.is_empty());
        assert!(project.cursor_branches.is_empty());
    }

    #[test]
    fn reverted_generated_documents_are_detected_as_behind() {
        let root = std::env::temp_dir().join(format!(
            "reverse-doc-freshness-{:x}",
            rand::random::<u128>()
        ));
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("doc")).unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .current_dir(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Doc"]);
        git(&["config", "user.email", "doc@example.test"]);
        git(&["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join("doc/guide.md"), "before\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-m", "docs"]);
        let storage = root.join("snapshots");
        let repo_path = repo.to_string_lossy().into_owned();
        let before = documents::snapshot(&repo_path, "doc", &storage).unwrap();
        std::fs::write(repo.join("doc/guide.md"), "generated\n").unwrap();
        std::fs::write(repo.join("doc/new.md"), "created\n").unwrap();
        let latest = documents::snapshot(&repo_path, "doc", &storage).unwrap();
        std::fs::write(repo.join("doc/guide.md"), "before\n").unwrap();
        std::fs::remove_file(repo.join("doc/new.md")).unwrap();
        assert_eq!(
            document_freshness(&repo_path, "doc", &before, &latest).unwrap(),
            DocumentFreshness::Reverted
        );
        std::fs::write(repo.join("doc/guide.md"), "generated\n").unwrap();
        std::fs::write(repo.join("doc/new.md"), "created\n").unwrap();
        assert_eq!(
            document_freshness(&repo_path, "doc", &before, &latest).unwrap(),
            DocumentFreshness::Current
        );
        std::fs::write(repo.join("doc/guide.md"), "manual edit\n").unwrap();
        assert_eq!(
            document_freshness(&repo_path, "doc", &before, &latest).unwrap(),
            DocumentFreshness::Diverged
        );
        std::fs::write(repo.join("doc/guide.md"), "generated\n").unwrap();
        std::fs::remove_file(repo.join("doc/new.md")).unwrap();
        assert_eq!(
            document_freshness(&repo_path, "doc", &before, &latest).unwrap(),
            DocumentFreshness::Reverted
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn restored_docs_at_head_scan_lookback_when_no_prior_range() {
        let dir =
            std::env::temp_dir().join(format!("rd lookback restore {}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let git = |args: &[&str]| {
            let result = std::process::Command::new("git")
                .current_dir(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(result.status.success(), "{:?}", result);
            String::from_utf8(result.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-b", "main"]);
        let today = chrono::Local::now();
        let commit = |when: chrono::DateTime<chrono::Local>| {
            let status = std::process::Command::new("git")
                .current_dir(&dir)
                .env("GIT_COMMITTER_DATE", when.to_rfc3339())
                .args([
                    "-c",
                    "user.name=Doc",
                    "-c",
                    "user.email=doc@example.test",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "--allow-empty",
                    "-m",
                    "fixture",
                ])
                .output()
                .unwrap();
            assert!(status.status.success(), "{:?}", status);
            git(&["rev-parse", "HEAD"])
        };
        let _old = commit(today - chrono::Duration::days(20));
        let recent = commit(today);
        let workspace = dir.to_string_lossy().into_owned();
        let cfg = fixture_config(&workspace);
        let mut brief = SceneBrief {
            kind: "incremental".into(),
            workspace: workspace.clone(),
            sources: vec![SceneSource {
                path: workspace.clone(),
                branch: "main".into(),
                sha: recent.clone(),
                base: Some(recent.clone()),
                ..Default::default()
            }],
            has_work: false,
            ..Default::default()
        };
        let previous = new_run(
            cfg.clone(),
            Request {
                kind: Kind::Baseline,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        restore_generation_range(&mut brief, &previous);
        let queries = queries::Queries::new(&brief, &cfg);
        let stop = AtomicBool::new(false);
        assert!(queries.has_backfill_commits(&stop).unwrap());
        assert_eq!(
            queries.materialize().unwrap().sources[0].commits,
            vec![recent]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restored_docs_at_head_reuse_last_backfill_dates() {
        let dir =
            std::env::temp_dir().join(format!("rd backfill restore {}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let git = |args: &[&str]| {
            let result = std::process::Command::new("git")
                .current_dir(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(result.status.success(), "{:?}", result);
            String::from_utf8(result.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-b", "main"]);
        let commit = |year: u32| {
            let date = format!("{year}-06-10T12:00:00Z");
            let status = std::process::Command::new("git")
                .current_dir(&dir)
                .env("GIT_COMMITTER_DATE", date)
                .args([
                    "-c",
                    "user.name=Doc",
                    "-c",
                    "user.email=doc@example.test",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "--allow-empty",
                    "-m",
                    "fixture",
                ])
                .output()
                .unwrap();
            assert!(status.status.success(), "{:?}", status);
            git(&["rev-parse", "HEAD"])
        };
        let _older = commit(2020);
        let recent = commit(2021);
        let workspace = dir.to_string_lossy().into_owned();
        let cfg = fixture_config(&workspace);
        let mut brief = SceneBrief {
            kind: "incremental".into(),
            workspace: workspace.clone(),
            sources: vec![SceneSource {
                path: workspace.clone(),
                branch: "main".into(),
                sha: recent.clone(),
                base: Some(recent.clone()),
                ..Default::default()
            }],
            has_work: false,
            ..Default::default()
        };
        let previous = new_run(
            cfg.clone(),
            Request {
                kind: Kind::Backfill,
                baseline_mode: BaselineMode::Atlas,
                start_date: Some("2021-06-09".into()),
                end_date: Some("2021-06-11".into()),
            },
        );
        restore_generation_range(&mut brief, &previous);
        let queries = queries::Queries::new(&brief, &cfg);
        let stop = AtomicBool::new(false);
        assert!(queries.has_backfill_commits(&stop).unwrap());
        assert_eq!(
            queries.materialize().unwrap().sources[0].commits,
            vec![recent]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_cursor_incremental_seeds_checkpoints_instead_of_holding() {
        let mut run = new_run(
            fixture_config("hold"),
            Request {
                kind: Kind::Incremental,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        run.started_without_cursors = true;
        assert!(!hold_empty_cursors(&run));
        run.view.files.push("doc/a.md".into());
        assert!(!hold_empty_cursors(&run));
        let mut cursors = BTreeMap::new();
        advance_cursors(
            &mut cursors,
            Kind::Incremental,
            &BTreeMap::from([("source".into(), "tip".into())]),
        );
        assert_eq!(cursors["source"], "tip");
    }
}

/// MCP generation always uses a dedicated detached worktree. It reuses the
/// exact scene/quality/snapshot pipeline, without changing the user's project
/// configuration or running its fetch, publishing, scheduling or notification.
pub(crate) async fn start_scoped_preview(
    app: AppHandle,
    profile: crate::wecom_channel::WecomApplyRequest,
) -> Result<serde_json::Value, String> {
    if !matches!(profile.permission.as_str(), "workspace" | "review" | "full") {
        return Err("逆向文档生成需要能力方案的编辑权限".into());
    }
    let repo = profile.workspace.clone();
    let doc_dir = profile.doc_dir.clone();
    let preview_id = format!("{:032x}", rand::random::<u128>());
    let preview = draft_path(&app, &preview_id)?;
    let parent = preview.parent().ok_or("无法定位草稿目录")?;
    if std::fs::read_dir(parent)
        .map_err(|e| e.to_string())?
        .count()
        >= 30
    {
        return Err("本机逆向文档预览已达 30 份，请先清理旧预览".into());
    }
    let own_app = app.clone();
    let (config, sha) = tokio::task::spawn_blocking(move || {
        let (config, sha) = prepare_scoped_preview(&repo, &preview, &doc_dir, profile)?;
        if let Err(error) = with_db(&own_app, |conn| save(conn, &Project::new(config.clone()))) {
            let _ = git::remove_worktree(&repo, &preview);
            return Err(error);
        }
        Ok::<_, String>((config, sha))
    })
    .await
    .map_err(|e| e.to_string())??;
    let id = config.id.clone();
    let guard = acquire(&app, &id)?;
    let request = Request {
        kind: Kind::Baseline,
        baseline_mode: BaselineMode::Atlas,
        start_date: None,
        end_date: None,
    };
    let mut run = new_run(config.clone(), request);
    // Fixed current HEAD, no fetch/fast-forward of the granted source repository.
    run.prepared = true;
    run.view.base_sha = Some(sha.clone());
    run.view.total_batches = 1;
    run.snapshots = vec![SourceSnapshot {
        path: config.repo_path.clone(),
        branch: config.sources[0].branch.clone(),
        sha: sha.clone(),
    }];
    run.scene_brief = Some(SceneBrief {
        kind: "baseline-atlas".into(),
        date: run.request.date_label(&run.view.started_at),
        doc_dir: config.doc_dir.clone(),
        workspace: config.repo_path.clone(),
        sources: vec![SceneSource {
            path: config.repo_path.clone(),
            branch: config.sources[0].branch.clone(),
            sha,
            base: None,
            change_files: vec![],
            commits: vec![],
            commit_subjects: vec![],
            change_kind: String::new(),
        }],
        change_hints: vec![],
        has_work: true,
        lookback_days: None,
        regen_start: None,
        regen_end: None,
        docs_diverged: false,
    });
    let run_id = run.view.id.clone();
    change(&app, &id, |p| {
        p.runs.insert(0, run);
        Ok(())
    })?;
    let result = serde_json::json!({"runId":run_id,"projectId":id,"state":"running","outputDirectory":Path::new(&config.repo_path).join(&config.doc_dir),"preview":true});
    spawn_job(guard, run_id);
    Ok(result)
}

fn prepare_scoped_preview(
    repo: &str,
    preview: &Path,
    doc_dir: &str,
    profile: crate::wecom_channel::WecomApplyRequest,
) -> Result<(ProjectConfig, String), String> {
    let mut config = new_config(repo)?;
    conflict_guard(repo)?;
    let sha = git_stdout(repo, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    git::add_worktree(repo, preview, sha.trim())?;
    let result = (|| {
        let destination = git::repo_root(&preview.to_string_lossy())?;
        config.id = for_id(&destination);
        config.name = format!("MCP 预览 · {}", config.name);
        config.repo_path = destination.clone();
        config.workspace_path.clear();
        config.doc_dir = normalize_doc_dir(&destination, doc_dir)?;
        config.sources = vec![Source {
            path: destination,
            branch: config.sources[0].branch.clone(),
        }];
        config.engine = profile.engine;
        config.model_id = profile
            .agent
            .as_ref()
            .and_then(|a| a.config.id.clone())
            .unwrap_or_default();
        config.dsh_model = profile.dsh_model;
        config.dsh_effort = profile.dsh_effort;
        config.system_prompt = format!("{}\n{}", model::DEFAULT_SYSTEM_PROMPT, profile.skill_block);
        config.mcp_enabled = false;
        config.auto_push = false;
        config.schedule_enabled = false;
        config.webhooks = Webhooks::default();
        Ok::<_, String>((config, sha.trim().to_string()))
    })();
    if result.is_err() {
        let _ = git::remove_worktree(repo, preview);
    }
    result
}

pub(crate) fn scoped_preview_status(
    app: &AppHandle,
    project_id: &str,
    run_id: &str,
) -> Result<serde_json::Value, String> {
    let project = project(app, project_id)?;
    let run = project.run(run_id)?;
    serde_json::to_value(&run.view).map_err(|e| e.to_string())
}

pub(crate) async fn scoped_preview_cancel(
    app: AppHandle,
    project_id: String,
    run_id: String,
) -> Result<(), String> {
    reverse_doc_cancel(app.state(), project_id, run_id, app.clone()).await
}

#[cfg(test)]
mod scoped_preview_tests {
    use super::*;
    #[test]
    fn preview_writes_only_detached_worktree_and_never_inherits_delivery() {
        let root =
            std::env::temp_dir().join(format!("aw-im-preview-{:032x}", rand::random::<u128>()));
        let repo = root.join("repo");
        let preview = root.join("preview");
        std::fs::create_dir_all(repo.join("doc")).unwrap();
        let repo = repo.to_string_lossy().into_owned();
        git_stdout(&repo, &["init", "-b", "main"]).unwrap();
        git_stdout(&repo, &["config", "user.name", "IM test"]).unwrap();
        git_stdout(&repo, &["config", "user.email", "im-test@example.invalid"]).unwrap();
        std::fs::write(Path::new(&repo).join("doc/README.md"), "original").unwrap();
        std::fs::write(Path::new(&repo).join("app.rs"), "fn main(){}").unwrap();
        git_stdout(&repo, &["add", "."]).unwrap();
        git_stdout(&repo, &["commit", "-m", "fixture"]).unwrap();
        let before = git_stdout(&repo, &["rev-parse", "HEAD"]).unwrap();
        let request=serde_json::from_value(serde_json::json!({"enabled":true,"botId":"","botSecret":"","permission":"workspace","engine":"dsh","workspace":repo,"docDir":"doc","autoPush":true,"webhookUrl":"https://example.invalid/private","mcpEnabled":true})).unwrap();
        let (config, sha) = prepare_scoped_preview(&repo, &preview, "doc", request).unwrap();
        assert_eq!(sha.trim(), before.trim());
        assert!(!config.auto_push && !config.schedule_enabled && !config.mcp_enabled);
        assert!(!config.webhooks.configured());
        assert_ne!(config.repo_path, repo);
        assert!(git::managed_worktree(&repo, &preview).unwrap());
        std::fs::write(preview.join("doc/README.md"), "preview change").unwrap();
        assert_eq!(
            std::fs::read_to_string(Path::new(&repo).join("doc/README.md")).unwrap(),
            "original"
        );
        assert_eq!(git_stdout(&repo, &["rev-parse", "HEAD"]).unwrap(), before);
        assert!(git_stdout(&repo, &["status", "--porcelain"])
            .unwrap()
            .trim()
            .is_empty());
        git::remove_worktree(&repo, &preview).unwrap();
        let _ = std::fs::remove_dir_all(root);
    }
}
