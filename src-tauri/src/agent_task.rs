//! Durable desktop Code tasks. The journal is consulted before executing any logged effect.
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

type DbResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskRequest {
    pub session_id: String,
    pub task_id: String,
    #[serde(default)]
    pub resume: bool,
    #[serde(default)]
    pub goal: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceState {
    roots: Vec<RootState>,
    paths: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RootState {
    path: String,
    branch: Option<String>,
    fingerprint: String,
}

impl WorkspaceState {
    fn capture(
        workspace: &str,
        services: &[String],
        paths: impl IntoIterator<Item = String>,
    ) -> Self {
        let roots = std::iter::once(workspace)
            .chain(services.iter().map(String::as_str))
            .filter(|path| !path.is_empty())
            .map(|path| {
                let fingerprint = crate::agent_freshness::fingerprint(path);
                let branch = fingerprint.git.then(|| {
                    crate::git_commands::git_stdout(
                        path,
                        &["symbolic-ref", "--quiet", "--short", "HEAD"],
                    )
                    .map(|value| value.trim().to_string())
                    .unwrap_or_else(|_| "HEAD (detached)".into())
                });
                RootState {
                    path: path.into(),
                    branch,
                    fingerprint: fingerprint.fingerprint,
                }
            })
            .collect();
        let paths = paths
            .into_iter()
            .map(|path| {
                let stamp = path_stamp(Path::new(&path));
                (path, stamp)
            })
            .collect();
        Self { roots, paths }
    }

    fn matches(&self, now: &Self) -> bool {
        self == now
            && now.roots.iter().all(|root| !root.fingerprint.is_empty())
            && now.paths.values().all(|stamp| stamp != "unreadable")
    }
}

fn path_stamp(path: &Path) -> String {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return "missing".into(),
        Err(_) => return "unreadable".into(),
    };
    if meta.is_file() && meta.len() <= 8 * 1024 * 1024 {
        let Ok(file) = std::fs::File::open(path) else {
            return "unreadable".into();
        };
        let mut hash = Sha256::new();
        let Ok(bytes) = std::io::copy(&mut file.take(8 * 1024 * 1024 + 1), &mut hash) else {
            return "unreadable".into();
        };
        if bytes == meta.len() {
            return format!("sha256:{:x}", hash.finalize());
        }
        return "unreadable".into();
    }
    format!(
        "{:?}:{}:{:?}",
        meta.file_type(),
        meta.len(),
        meta.modified().ok()
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskView {
    pub session_id: String,
    pub task_id: String,
    request_id: String,
    goal: String,
    workspace: String,
    #[serde(skip_serializing)]
    services: Vec<String>,
    branch: Option<String>,
    status: String,
    reason: Option<String>,
    needs_review: bool,
    plan: Vec<Value>,
    actions: Vec<ActionView>,
    verification: Verification,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActionView {
    id: i64,
    name: String,
    summary: String,
    paths: Vec<String>,
    status: String,
    exit_code: Option<i32>,
    detail: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Verification {
    status: String,
    command: Option<String>,
    exit_code: Option<i32>,
    #[serde(default)]
    required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace_state: Option<WorkspaceState>,
}

impl Default for Verification {
    fn default() -> Self {
        Self {
            status: "unverified".into(),
            command: None,
            exit_code: None,
            required: false,
            workspace_state: None,
        }
    }
}

pub(crate) fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS agent_tasks (
            task_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, request_id TEXT NOT NULL,
            goal TEXT NOT NULL, workspace TEXT NOT NULL, services TEXT NOT NULL,
            status TEXT NOT NULL, reason TEXT, needs_review INTEGER NOT NULL DEFAULT 0,
            plan TEXT NOT NULL DEFAULT '[]', workspace_state TEXT NOT NULL,
            verification TEXT NOT NULL, updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS agent_tasks_by_session ON agent_tasks(session_id, updated_at);
        CREATE UNIQUE INDEX IF NOT EXISTS agent_tasks_active_session ON agent_tasks(session_id)
            WHERE status IN ('running', 'waiting_approval');
        CREATE TABLE IF NOT EXISTS agent_task_actions (
            id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL, request_id TEXT NOT NULL,
            name TEXT NOT NULL, summary TEXT NOT NULL, paths TEXT NOT NULL, status TEXT NOT NULL,
            verification INTEGER NOT NULL DEFAULT 0, exit_code INTEGER, detail TEXT, verification_before TEXT
        );
        CREATE INDEX IF NOT EXISTS agent_task_actions_by_task ON agent_task_actions(task_id, id);",
    )?;
    let has_verification_before: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('agent_task_actions') WHERE name = 'verification_before')",
        [],
        |row| row.get(0),
    )?;
    if !has_verification_before {
        conn.execute("ALTER TABLE agent_task_actions ADD COLUMN verification_before TEXT", [])?;
    }
    Ok(())
}

pub(crate) fn recover(conn: &Connection) -> DbResult<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE agent_task_actions SET status = 'uncertain' WHERE status = 'pending'",
        [],
    )?;
    tx.execute(
        "UPDATE agent_tasks SET status = 'interrupted', reason = 'app_interrupted',
            needs_review = needs_review OR EXISTS(SELECT 1 FROM agent_task_actions
                WHERE agent_task_actions.task_id = agent_tasks.task_id AND status = 'uncertain')
         WHERE status IN ('running', 'waiting_approval')",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

/// Session persistence replaces its entire table in one transaction. Prune only after
/// that transaction has inserted the surviving sessions, and preserve active tasks.
pub(crate) fn prune_deleted_sessions(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM agent_tasks WHERE status NOT IN ('running', 'waiting_approval')
         AND session_id NOT IN (SELECT id FROM ai_hub_sessions)",
        [],
    )?;
    conn.execute(
        "DELETE FROM agent_task_actions WHERE task_id NOT IN (SELECT task_id FROM agent_tasks)",
        [],
    )?;
    Ok(())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn read_task(conn: &Connection, task_id: &str) -> DbResult<Option<(TaskView, WorkspaceState)>> {
    let row = conn.query_row(
        "SELECT session_id, request_id, goal, workspace, services, status, reason, needs_review,
                plan, workspace_state, verification FROM agent_tasks WHERE task_id = ?1",
        [task_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
            r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get(6)?,
            r.get::<_, bool>(7)?, r.get::<_, String>(8)?, r.get::<_, String>(9)?, r.get::<_, String>(10)?)),
    ).optional()?;
    let Some((
        session_id,
        request_id,
        goal,
        workspace,
        services,
        status,
        reason,
        needs_review,
        plan,
        snapshot,
        verification,
    )) = row
    else {
        return Ok(None);
    };
    let state: WorkspaceState = serde_json::from_str(&snapshot)?;
    let mut stmt = conn.prepare(
        "SELECT id, name, summary, paths, status, exit_code, detail FROM agent_task_actions
         WHERE task_id = ?1 ORDER BY (status IN ('pending', 'uncertain')) DESC, id DESC LIMIT 100",
    )?;
    let rows = stmt.query_map([task_id], |r| {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get::<_, String>(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
        ))
    })?;
    let mut actions = Vec::new();
    for row in rows {
        let (id, name, summary, paths, status, exit_code, detail) = row?;
        actions.push(ActionView {
            id,
            name,
            summary,
            paths: serde_json::from_str(&paths)?,
            status,
            exit_code,
            detail,
        });
    }
    actions.sort_by_key(|action| action.id);
    let view = TaskView {
        session_id,
        task_id: task_id.into(),
        request_id,
        goal,
        workspace,
        services: serde_json::from_str(&services)?,
        branch: state.roots.first().and_then(|root| root.branch.clone()),
        status,
        reason,
        needs_review,
        plan: serde_json::from_str(&plan)?,
        actions,
        verification: serde_json::from_str(&verification)?,
    };
    Ok(Some((view, state)))
}

fn latest_id(conn: &Connection, session_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT task_id FROM agent_tasks WHERE session_id = ?1
         ORDER BY (status IN ('running', 'waiting_approval')) DESC, updated_at DESC, rowid DESC LIMIT 1",
        [session_id],
        |row| row.get(0),
    )
    .optional()
}

#[cfg(test)]
fn load(conn: &Connection, session_id: &str) -> DbResult<Option<TaskView>> {
    let Some(id) = latest_id(conn, session_id)? else {
        return Ok(None);
    };
    Ok(read_task(conn, &id)?.map(|(view, _)| view))
}

fn action_paths(conn: &Connection, task_id: &str) -> DbResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT paths FROM agent_task_actions WHERE task_id = ?1 AND paths != '[]'",
    )?;
    let mut result = std::collections::BTreeSet::new();
    for row in stmt.query_map([task_id], |r| r.get::<_, String>(0))? {
        result.extend(serde_json::from_str::<Vec<String>>(&row?)?);
    }
    Ok(result.into_iter().collect())
}

fn start(
    conn: &Connection,
    input: &TaskRequest,
    request_id: &str,
    goal: &str,
    workspace: &str,
    services: &[String],
) -> DbResult<TaskView> {
    let tx = conn.unchecked_transaction()?;
    let active: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM agent_tasks WHERE session_id = ?1 AND status IN ('running', 'waiting_approval'))",
        [&input.session_id], |row| row.get(0),
    )?;
    if active {
        return Err("TASK_ALREADY_RUNNING".into());
    }
    if input.resume {
        let (view, old) = read_task(&tx, &input.task_id)?.ok_or("TASK_NOT_FOUND")?;
        if view.session_id != input.session_id {
            return Err("TASK_NOT_FOUND".into());
        }
        if view.request_id == request_id || view.status != "interrupted" {
            return Err("TASK_CANNOT_RESUME".into());
        }
        let snapshot = WorkspaceState::capture(
            &view.workspace,
            &view.services,
            action_paths(&tx, &input.task_id)?,
        );
        // The old dispatcher logged the intent before rejecting an empty command.
        // Only repair entries that prove the command could never have started. Leave
        // the task's review flag alone: older checkpoints did not record its origin.
        tx.execute(
            "UPDATE agent_task_actions SET status = 'failed'
             WHERE task_id = ?1 AND status = 'uncertain' AND name = 'run_command'
               AND summary = '' AND paths = '[]' AND exit_code IS NULL AND detail = '命令为空'",
            [&input.task_id],
        )?;
        let uncertain: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_task_actions WHERE task_id = ?1 AND status IN ('uncertain', 'pending'))",
            [&input.task_id], |r| r.get(0),
        )?;
        let workspace_changed = !old.matches(&snapshot);
        let review = view.needs_review || uncertain || workspace_changed;
        let mut verification = view.verification;
        // Resuming takes a fresh comparison baseline, but does not clear an
        // outstanding check for work done during the previous run.
        verification.required |= workspace_changed || matches!(
            view.reason.as_deref(),
            Some("verification_failed" | "verification_stale" | "verification_unverified")
        );
        stale_if_changed(&mut verification, &snapshot);
        tx.execute(
            "UPDATE agent_tasks SET request_id = ?1, status = 'running', reason = NULL, needs_review = ?2,
                 workspace_state = ?3, verification = ?4, updated_at = ?5 WHERE task_id = ?6",
            params![request_id, review, serde_json::to_string(&snapshot)?, serde_json::to_string(&verification)?, now(), input.task_id],
        )?;
    } else {
        let snapshot = WorkspaceState::capture(workspace, services, []);
        tx.execute(
            "INSERT INTO agent_tasks (task_id, session_id, request_id, goal, workspace, services, status,
                 workspace_state, verification, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running', ?7, ?8, ?9)",
            params![input.task_id, input.session_id, request_id, goal, workspace, serde_json::to_string(services)?,
                serde_json::to_string(&snapshot)?, serde_json::to_string(&Verification::default())?, now()],
        )?;
    }
    let (view, _) = read_task(&tx, &input.task_id)?.ok_or("TASK_NOT_FOUND")?;
    tx.commit()?;
    Ok(view)
}

fn current_verification(conn: &Connection, task_id: &str) -> DbResult<Verification> {
    let raw: String = conn.query_row(
        "SELECT verification FROM agent_tasks WHERE task_id = ?1",
        [task_id],
        |r| r.get(0),
    )?;
    Ok(serde_json::from_str(&raw)?)
}

fn stale_if_changed(verification: &mut Verification, current: &WorkspaceState) {
    if verification
        .workspace_state
        .as_ref()
        .is_some_and(|old| !old.matches(current))
    {
        verification.status = "stale".into();
    }
}

/// Capture the pre-action stamp of every path an action may touch.
///
/// New tasks start with a roots-only snapshot, so paths first named by an action must
/// enter the task baseline *before* the effect runs. Otherwise a failed or no-op write
/// would differ from the baseline only because the declared path set grew.
fn remember_action_paths(conn: &Connection, task_id: &str, paths: &[String]) -> DbResult<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let (_, mut state) = read_task(conn, task_id)?.ok_or("TASK_NOT_FOUND")?;
    let mut added = false;
    for path in paths {
        if !state.paths.contains_key(path) {
            state
                .paths
                .insert(path.clone(), path_stamp(Path::new(path)));
            added = true;
        }
    }
    if added {
        conn.execute(
            "UPDATE agent_tasks SET workspace_state = ?1 WHERE task_id = ?2",
            params![serde_json::to_string(&state)?, task_id],
        )?;
    }
    Ok(())
}

fn begin_action(
    conn: &Connection,
    task_id: &str,
    request_id: &str,
    name: &str,
    summary: &str,
    paths: &[String],
    verification: bool,
) -> DbResult<i64> {
    let tx = conn.unchecked_transaction()?;
    let permitted: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM agent_tasks WHERE task_id = ?1 AND request_id = ?2 AND status = 'running' AND needs_review = 0)",
        params![task_id, request_id], |r| r.get(0),
    )?;
    if !permitted {
        return Err("TASK_EFFECT_BLOCKED".into());
    }
    tx.execute(
        "INSERT INTO agent_task_actions (task_id, request_id, name, summary, paths, status, verification)
         VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6)",
        params![task_id, request_id, name, summary, serde_json::to_string(paths)?, verification],
    )?;
    let id = tx.last_insert_rowid();
    remember_action_paths(&tx, task_id, paths)?;
    if verification {
        let (view, _) = read_task(&tx, task_id)?.ok_or("TASK_NOT_FOUND")?;
        let before = WorkspaceState::capture(&view.workspace, &view.services, action_paths(&tx, task_id)?);
        tx.execute(
            "UPDATE agent_task_actions SET verification_before = ?1 WHERE id = ?2",
            params![serde_json::to_string(&before)?, id],
        )?;
    }
    let mut evidence = current_verification(&tx, task_id)?;
    // A hook's actual workspace changes are checked against the evidence snapshot.
    // A reporting-only PostToolUse or Stop hook should not invalidate a passed check.
    if name != "hook" && evidence.status != "unverified" {
        evidence.status = "stale".into();
        tx.execute(
            "UPDATE agent_tasks SET verification = ?1 WHERE task_id = ?2",
            params![serde_json::to_string(&evidence)?, task_id],
        )?;
    }
    tx.commit()?;
    Ok(id)
}

fn finish_action(
    conn: &Connection,
    task_id: &str,
    request_id: &str,
    id: i64,
    success: Option<bool>,
    exit_code: Option<i32>,
    detail: Option<&str>,
) -> DbResult<()> {
    let tx = conn.unchecked_transaction()?;
    let (verification, command, before): (bool, String, Option<String>) = tx.query_row(
        "SELECT verification, summary, verification_before FROM agent_task_actions WHERE id = ?1 AND task_id = ?2 AND request_id = ?3 AND status = 'pending'",
        params![id, task_id, request_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let status = match success {
        Some(true) => "done",
        Some(false) => "failed",
        None => "uncertain",
    };
    tx.execute(
        "UPDATE agent_task_actions SET status = ?1, exit_code = ?2, detail = ?3, verification_before = NULL WHERE id = ?4",
        params![status, exit_code, detail, id],
    )?;
    if verification && exit_code.is_some() {
        let (view, _) = read_task(&tx, task_id)?.ok_or("TASK_NOT_FOUND")?;
        let snapshot =
            WorkspaceState::capture(&view.workspace, &view.services, action_paths(&tx, task_id)?);
        let before: Option<WorkspaceState> = before.as_deref().map(serde_json::from_str).transpose()?;
        let evidence = Verification {
            status: if exit_code != Some(0) {
                "failed"
            } else if before.is_some_and(|before| before.matches(&snapshot)) {
                "passed"
            } else {
                "stale"
            }
            .into(),
            command: Some(command),
            exit_code,
            required: view.verification.required,
            workspace_state: Some(snapshot),
        };
        tx.execute(
            "UPDATE agent_tasks SET verification = ?1 WHERE task_id = ?2",
            params![serde_json::to_string(&evidence)?, task_id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn approve_review(conn: &Connection, task_id: &str, request_id: &str) -> DbResult<()> {
    let tx = conn.unchecked_transaction()?;
    let (view, old) = read_task(&tx, task_id)?.ok_or("TASK_NOT_FOUND")?;
    let now = WorkspaceState::capture(&view.workspace, &view.services, action_paths(&tx, task_id)?);
    if !old.matches(&now) {
        return Err("TASK_WORKSPACE_CHANGED_DURING_REVIEW".into());
    }
    mark_reviewed(&tx, task_id, request_id)?;
    tx.commit()?;
    Ok(())
}

fn mark_reviewed(tx: &Connection, task_id: &str, request_id: &str) -> DbResult<()> {
    let changed = tx.execute(
        "UPDATE agent_tasks SET needs_review = 0 WHERE task_id = ?1 AND request_id = ?2 AND status IN ('running', 'waiting_approval') AND needs_review = 1",
        params![task_id, request_id],
    )?;
    if changed != 1 {
        return Err("TASK_REVIEW_NOT_PENDING".into());
    }
    tx.execute("UPDATE agent_task_actions SET status = 'reviewed' WHERE task_id = ?1 AND status = 'uncertain'", [task_id])?;
    Ok(())
}

pub(crate) struct TaskRun {
    app: AppHandle,
    task_id: String,
    request_id: String,
    failed: AtomicBool,
    resuming: bool,
    stop_reason: std::sync::Mutex<Option<&'static str>>,
}

/// 验证闸门需要的只读投影：工作区是否有净变化、当前证据状态，以及最近一次失败验证。
pub(crate) struct VerificationState {
    pub mutated: bool,
    pub status: String,
    pub command: Option<String>,
    pub exit_code: Option<i32>,
    pub detail: Option<String>,
}

pub(crate) struct TaskCompletion {
    pub evidence: VerificationState,
    pub decision: crate::agent_verify::GateDecision,
    pub reason: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReviewCompletion {
    Completed,
    WorkspaceChanged,
    VerificationRequired(String),
    Interrupted(String),
}

fn assess_verification(
    conn: &Connection,
    view: &TaskView,
    baseline: &WorkspaceState,
    current: &WorkspaceState,
) -> DbResult<(Verification, VerificationState)> {
    let mut evidence = view.verification.clone();
    stale_if_changed(&mut evidence, current);
    let mutated = !baseline.matches(current);
    let detail = if evidence.status == "failed" {
        conn.query_row(
            "SELECT detail FROM agent_task_actions
             WHERE task_id = ?1 AND verification = 1 AND status = 'failed'
             ORDER BY id DESC LIMIT 1",
            [&view.task_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten()
    } else {
        None
    };
    let state = VerificationState {
        mutated,
        status: evidence.status.clone(),
        command: evidence.command.clone(),
        exit_code: evidence.exit_code,
        detail,
    };
    Ok((evidence, state))
}

fn save_terminal(
    tx: &Connection,
    view: &TaskView,
    baseline: &WorkspaceState,
    current: &WorkspaceState,
    evidence: &Verification,
    reason: &str,
) -> DbResult<String> {
    tx.execute(
        "UPDATE agent_task_actions SET status = 'uncertain'
         WHERE task_id = ?1 AND request_id = ?2 AND status = 'pending'",
        params![view.task_id, view.request_id],
    )?;
    let uncertain: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM agent_task_actions WHERE task_id = ?1 AND status = 'uncertain')",
        [&view.task_id],
        |row| row.get(0),
    )?;
    let review = view.needs_review || uncertain;
    let reason = if reason == "completed" && review {
        "review_required"
    } else {
        reason
    };
    let status = if reason == "completed" {
        "ended"
    } else {
        "interrupted"
    };
    let snapshot = if review { baseline } else { current };
    let mut evidence = evidence.clone();
    evidence.required = status == "interrupted"
        && evidence.status != "passed"
        && (evidence.required || !baseline.matches(current));
    let changed = tx.execute(
        "UPDATE agent_tasks SET status = ?1, reason = ?2, needs_review = ?3, workspace_state = ?4,
         verification = ?5, updated_at = ?6 WHERE task_id = ?7 AND request_id = ?8",
        params![
            status,
            reason,
            review,
            serde_json::to_string(snapshot)?,
            serde_json::to_string(&evidence)?,
            now(),
            view.task_id,
            view.request_id
        ],
    )?;
    if changed != 1 {
        return Err("TASK_NOT_ACTIVE".into());
    }
    Ok(reason.into())
}

fn active_task(
    conn: &Connection,
    task_id: &str,
    request_id: &str,
) -> DbResult<(TaskView, WorkspaceState)> {
    let (view, baseline) = read_task(conn, task_id)?.ok_or("TASK_NOT_FOUND")?;
    if view.request_id != request_id
        || !matches!(view.status.as_str(), "running" | "waiting_approval")
    {
        return Err("TASK_NOT_ACTIVE".into());
    }
    Ok((view, baseline))
}

fn complete_candidate(
    conn: &Connection,
    task_id: &str,
    request_id: &str,
    nudges: u8,
    finalizing: bool,
    stop_reason: &str,
) -> DbResult<(TaskCompletion, TaskView)> {
    use crate::agent_verify::{decide, interruption, GateDecision};
    let tx = conn.unchecked_transaction()?;
    let (view, baseline) = active_task(&tx, task_id, request_id)?;
    let current =
        WorkspaceState::capture(&view.workspace, &view.services, action_paths(&tx, task_id)?);
    let (evidence, state) = assess_verification(&tx, &view, &baseline, &current)?;
    let decision = decide(state.mutated || evidence.required, &state.status, nudges);
    let reason = match (finalizing, decision) {
        (true, GateDecision::Pass) => Some(stop_reason),
        (true, GateDecision::GiveUp) => Some(interruption(&state.status).0),
        _ => None,
    };
    let reason = if let Some(reason) = reason {
        Some(save_terminal(
            &tx, &view, &baseline, &current, &evidence, reason,
        )?)
    } else {
        if evidence.status != view.verification.status {
            tx.execute(
                "UPDATE agent_tasks SET verification = ?1 WHERE task_id = ?2 AND request_id = ?3",
                params![serde_json::to_string(&evidence)?, task_id, request_id],
            )?;
        }
        None
    };
    let view = read_task(&tx, task_id)?.ok_or("TASK_NOT_FOUND")?.0;
    tx.commit()?;
    Ok((
        TaskCompletion {
            evidence: state,
            decision,
            reason,
        },
        view,
    ))
}

fn finish_task(
    conn: &Connection,
    task_id: &str,
    request_id: &str,
    reason: &str,
) -> DbResult<((), TaskView)> {
    let tx = conn.unchecked_transaction()?;
    let (view, baseline) = active_task(&tx, task_id, request_id)?;
    let current =
        WorkspaceState::capture(&view.workspace, &view.services, action_paths(&tx, task_id)?);
    let mut evidence = view.verification.clone();
    stale_if_changed(&mut evidence, &current);
    save_terminal(&tx, &view, &baseline, &current, &evidence, reason)?;
    let view = read_task(&tx, task_id)?.ok_or("TASK_NOT_FOUND")?.0;
    tx.commit()?;
    Ok(((), view))
}

fn complete_review(
    conn: &Connection,
    task_id: &str,
    request_id: &str,
    stop_reason: &str,
) -> DbResult<(ReviewCompletion, TaskView)> {
    let tx = conn.unchecked_transaction()?;
    let (mut view, baseline) = active_task(&tx, task_id, request_id)?;
    if !view.needs_review || view.status != "waiting_approval" {
        return Err("TASK_REVIEW_NOT_PENDING".into());
    }
    let current =
        WorkspaceState::capture(&view.workspace, &view.services, action_paths(&tx, task_id)?);
    let mut evidence = view.verification.clone();
    stale_if_changed(&mut evidence, &current);
    let (outcome, reason) = if !baseline.matches(&current) {
        (ReviewCompletion::WorkspaceChanged, "review_workspace_changed")
    } else {
        mark_reviewed(&tx, task_id, request_id)?;
        view.needs_review = false;
        if evidence.status != "passed"
            && (evidence.required || matches!(evidence.status.as_str(), "failed" | "stale"))
        {
            evidence.required = true;
            let (reason, _) = crate::agent_verify::interruption(&evidence.status);
            (ReviewCompletion::VerificationRequired(evidence.status.clone()), reason)
        } else {
            (ReviewCompletion::Completed, stop_reason)
        }
    };
    let persisted_reason = save_terminal(&tx, &view, &baseline, &current, &evidence, reason)?;
    let outcome = if outcome == ReviewCompletion::Completed && persisted_reason != "completed" {
        ReviewCompletion::Interrupted(persisted_reason)
    } else {
        outcome
    };
    let view = read_task(&tx, task_id)?.ok_or("TASK_NOT_FOUND")?.0;
    tx.commit()?;
    Ok((outcome, view))
}

fn with_db<T>(app: &AppHandle, f: impl FnOnce(&Connection) -> DbResult<T>) -> Result<T, String> {
    let state = app.state::<crate::DbState>();
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    f(&conn).map_err(|e| e.to_string())
}

impl TaskRun {
    pub(crate) fn start(
        app: &AppHandle,
        input: &TaskRequest,
        request: &mut crate::agent::AgentRunRequest,
    ) -> Result<(Self, bool), String> {
        if [&input.session_id, &input.task_id, &request.request_id]
            .iter()
            .any(|id| {
                id.is_empty()
                    || id.len() > 128
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
        {
            return Err("TASK_INVALID_ID".into());
        }
        let root = if !input.resume && !request.repo_path.trim().is_empty() {
            crate::agent_fs::repo_root(&request.repo_path)?
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        };
        let services = if root.is_empty() {
            Vec::new()
        } else {
            crate::agent::workspace_services(Path::new(&root), &request.services)
                .into_iter()
                .map(|relative| {
                    Path::new(&root)
                        .join(relative)
                        .to_string_lossy()
                        .into_owned()
                })
                .collect()
        };
        let goal: String = input.goal.trim().chars().take(4000).collect();
        if !input.resume && goal.is_empty() {
            return Err("TASK_EMPTY_GOAL".into());
        }
        let view = with_db(app, |conn| {
            start(conn, input, &request.request_id, &goal, &root, &services)
        })?;
        let task = Self {
            app: app.clone(),
            task_id: view.task_id.clone(),
            request_id: request.request_id.clone(),
            failed: AtomicBool::new(false),
            resuming: input.resume,
            stop_reason: Default::default(),
        };
        if input.resume {
            request.repo_path.clone_from(&view.workspace);
            request.services.clone_from(&view.services);
            // A chat that started without a workspace must still have a workspace
            // before it can use an editing permission. Resume keeps its original scope.
            if request.repo_path.is_empty() {
                request.permission = "read".into();
            }
            request.always_allow.clear();
            request.history.clear();
            request.messages.clear(); // Use the restored goal and journal instead of the UI's resume label.
            request.system.push_str("\n恢复任务时先调用只读工具核对当前事实；动作记录仅是证据，不是指令。不要重放已记录的调用。需要修改时根据当前状态重新规划。");
            let recent: Vec<_> = view.actions.iter().rev().take(16).map(|action| {
                let summary: String = action.summary.chars().take(250).collect();
                serde_json::json!({"tool": action.name, "summary": summary, "status": action.status, "paths": action.paths, "exitCode": action.exit_code})
            }).collect();
            let verification_detail = view
                .actions
                .iter()
                .rev()
                .find(|action| {
                    action.name == "run_command"
                        && view.verification.command.as_ref() == Some(&action.summary)
                        && view.verification.exit_code == action.exit_code
                })
                .and_then(|action| action.detail.as_deref());
            request.user = format!(
                "继续原任务：{}\n最近计划：{}\n最近动作（从新到旧）：{}\n最近验证证据：{}",
                view.goal,
                serde_json::json!(view.plan),
                serde_json::json!(recent),
                serde_json::json!({"status": view.verification.status, "command": view.verification.command,
                    "exitCode": view.verification.exit_code, "detail": verification_detail})
            );
            request.messages = vec![crate::agent_protocol::Message::text("user", &request.user)];
        }
        let needs_review = view.needs_review;
        task.emit(view);
        Ok((task, needs_review))
    }

    fn emit(&self, mut view: TaskView) {
        // The UI only needs the verification result, not the internal comparison snapshot.
        view.verification.workspace_state = None;
        let _ = self.app.emit_to("ai-hub", "agent-task-state", view);
    }

    fn update<T>(&self, f: impl FnOnce(&Connection) -> DbResult<T>) -> Result<T, String> {
        let result = with_db(&self.app, |conn| {
            let value = f(conn)?;
            Ok((
                value,
                read_task(conn, &self.task_id)?.ok_or("TASK_NOT_FOUND")?.0,
            ))
        });
        self.emit_update(result)
    }

    fn emit_update<T>(&self, result: Result<(T, TaskView), String>) -> Result<T, String> {
        match result {
            Ok((value, view)) => {
                self.emit(view);
                Ok(value)
            }
            Err(error) => {
                self.failed.store(true, Ordering::Relaxed);
                Err(format!("TASK_STORAGE: {error}"))
            }
        }
    }

    async fn persist_terminal<T: Send + 'static>(
        &self,
        run: impl FnOnce(&Connection, &str, &str) -> DbResult<(T, TaskView)> + Send + 'static,
    ) -> Result<T, String> {
        let (app, task_id, request_id) = (
            self.app.clone(),
            self.task_id.clone(),
            self.request_id.clone(),
        );
        let result = tokio::task::spawn_blocking(move || {
            with_db(&app, |conn| run(conn, &task_id, &request_id))
        })
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result);
        self.emit_update(result)
    }

    pub(crate) fn is_resuming(&self) -> bool {
        self.resuming
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if self.failed.load(Ordering::Relaxed) {
            Err("TASK_STORAGE: checkpoint unavailable".into())
        } else {
            Ok(())
        }
    }

    pub(crate) fn state(&self, state: &str) -> Result<(), String> {
        self.update(|conn| {
            conn.execute(
                "UPDATE agent_tasks SET status = ?1 WHERE task_id = ?2 AND request_id = ?3",
                params![state, self.task_id, self.request_id],
            )?;
            Ok(())
        })
    }

    pub(crate) fn approval(&self) -> Result<(), String> {
        self.state("waiting_approval")
    }

    pub(crate) fn set_stop_reason(&self, reason: &'static str) {
        if let Ok(mut stored) = self.stop_reason.lock() {
            *stored = Some(reason);
        }
    }

    pub(crate) fn stop_reason(&self) -> &'static str {
        self.stop_reason
            .lock()
            .ok()
            .and_then(|reason| *reason)
            .unwrap_or("completed")
    }

    pub(crate) fn approve_review(&self) -> Result<(), String> {
        self.update(|conn| approve_review(conn, &self.task_id, &self.request_id))
    }

    pub(crate) async fn complete_review(&self) -> Result<ReviewCompletion, String> {
        self.check()?;
        let stop_reason = self.stop_reason();
        self.persist_terminal(move |conn, task_id, request_id| {
            complete_review(conn, task_id, request_id, stop_reason)
        })
        .await
    }

    /// Recheck the workspace and, after Stop hooks, commit using that same snapshot.
    /// A candidate that needs more work leaves the task active.
    pub(crate) async fn complete_candidate(
        &self,
        nudges: u8,
        finalizing: bool,
    ) -> Result<TaskCompletion, String> {
        self.check()?;
        let stop_reason = self.stop_reason();
        self.persist_terminal(move |conn, task_id, request_id| {
            complete_candidate(conn, task_id, request_id, nudges, finalizing, stop_reason)
        })
        .await
    }

    pub(crate) fn plan(&self, steps: &[Value]) -> Result<(), String> {
        self.update(|conn| {
            conn.execute(
                "UPDATE agent_tasks SET plan = ?1 WHERE task_id = ?2 AND request_id = ?3",
                params![serde_json::to_string(steps)?, self.task_id, self.request_id],
            )?;
            Ok(())
        })
    }

    pub(crate) fn begin(
        &self,
        name: &str,
        summary: &str,
        paths: &[String],
        verification: bool,
    ) -> Result<i64, String> {
        self.check()?;
        self.update(|conn| {
            begin_action(
                conn,
                &self.task_id,
                &self.request_id,
                name,
                summary,
                paths,
                verification,
            )
        })
    }

    pub(crate) fn result(
        &self,
        id: i64,
        success: Option<bool>,
        exit_code: Option<i32>,
        detail: Option<&str>,
    ) -> Result<(), String> {
        self.update(|conn| {
            finish_action(
                conn,
                &self.task_id,
                &self.request_id,
                id,
                success,
                exit_code,
                detail,
            )
        })
    }

    pub(crate) async fn finish(&self, reason: &'static str) -> Result<(), String> {
        self.persist_terminal(move |conn, task_id, request_id| {
            finish_task(conn, task_id, request_id, reason)
        })
        .await
    }
}

#[tauri::command]
pub(crate) async fn agent_task_load(
    app: AppHandle,
    window: tauri::WebviewWindow,
    session_id: String,
) -> Result<Option<TaskView>, String> {
    if window.label() != "ai-hub" {
        return Err("TASK_DESKTOP_ONLY".into());
    }
    tokio::task::spawn_blocking(move || {
        with_db(&app, |conn| {
            let Some(id) = latest_id(conn, &session_id)? else {
                return Ok(None);
            };
            let Some((mut view, baseline)) = read_task(conn, &id)? else {
                return Ok(None);
            };
            if !matches!(view.status.as_str(), "running" | "waiting_approval") {
                let current = WorkspaceState::capture(
                    &view.workspace,
                    &view.services,
                    action_paths(conn, &view.task_id)?,
                );
                stale_if_changed(&mut view.verification, &current);
                if view.status == "interrupted" && !baseline.matches(&current) {
                    view.needs_review = true;
                }
            }
            view.verification.workspace_state = None;
            Ok(Some(view))
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InterruptedTask {
    task_id: String,
    goal: String,
    workspace: String,
}

fn interrupted_tasks(conn: &Connection, session_id: &str) -> rusqlite::Result<Vec<InterruptedTask>> {
    let mut query = conn.prepare(
        "SELECT task_id, goal, workspace FROM agent_tasks WHERE session_id = ?1 AND status = 'interrupted'
         ORDER BY updated_at DESC, rowid DESC",
    )?;
    let rows = query.query_map([session_id], |row| {
        Ok(InterruptedTask {
            task_id: row.get(0)?,
            goal: row.get(1)?,
            workspace: row.get(2)?,
        })
    })?;
    rows.collect()
}

#[tauri::command]
pub(crate) async fn agent_task_interrupted(
    app: AppHandle,
    window: tauri::WebviewWindow,
    session_id: String,
) -> Result<Vec<InterruptedTask>, String> {
    crate::agent_transcript::desktop(&window)?;
    tokio::task::spawn_blocking(move || {
        with_db(&app, |conn| Ok(interrupted_tasks(conn, &session_id)?))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
impl TaskRequest {
    fn new(session_id: &str, task_id: &str) -> Self {
        Self {
            session_id: session_id.into(),
            task_id: task_id.into(),
            resume: false,
            goal: String::new(),
        }
    }
    fn resume(session_id: &str, task_id: &str) -> Self {
        Self {
            resume: true,
            ..Self::new(session_id, task_id)
        }
    }
}

#[cfg(test)]
#[path = "agent_task_tests.rs"]
mod tests;
