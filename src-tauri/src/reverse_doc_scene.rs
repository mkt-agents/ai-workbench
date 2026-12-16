//! Engine scene checkpoints, source evidence and UI progress.
use super::*;
use crate::db_commands::SqlRow;
use chrono::TimeZone;
use serde_json::json;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Coverage {
    pub(super) path: String,
    pub(super) sha: String,
    pub(super) status: String,
    evidence: String,
}

pub(super) fn engine_doc_dir(cfg: &ProjectConfig) -> Result<String, String> {
    let workspace = engine_workspace(cfg);
    let relative = Path::new(&cfg.repo_path)
        .strip_prefix(&workspace)
        .map_err(|_| "文档仓位于工作区之外")?
        .join(&cfg.doc_dir);
    let path = relative.to_string_lossy().replace('\\', "/");
    model::workspace_target(Path::new(&workspace), &path)?;
    Ok(path)
}

pub(super) fn progress(
    app: &AppHandle,
    id: &str,
    run_id: &str,
    phase: &str,
    detail: &str,
    done: usize,
    total: usize,
) {
    let _ = app.emit("reverse-doc-progress",json!({"projectId":id,"runId":run_id,"phase":phase,"detail":detail,"done":done,"total":total}));
}

pub(super) fn failure_kind(phase: &str, error: &str) -> &'static str {
    if [
        "模型选择失败",
        "模型已不存在",
        "配置天玑模型",
        "DSH 可用目录",
        "模型标识",
        "模型目录",
        "思考强度",
        "没有可用模型",
        "应用模型失败",
        "模型不可用",
        "模型没有可用的密钥",
        "unknown model option",
        "model unavailable",
    ]
    .iter()
    .any(|key| error.contains(key))
    {
        "model"
    } else if error.contains("覆盖核验") {
        "coverage"
    } else if phase == "quality" {
        "quality"
    } else {
        "execution"
    }
}

// Snapshot enabled IDs once. A newly installed service needs an explicit project selection.
pub(super) fn migrate_mcp_selection(conn: &Connection) -> Result<(), String> {
    let migrated: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM reverse_doc_meta WHERE key='project-mcp-v1')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if migrated {
        return Ok(());
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute("UPDATE reverse_doc_projects SET data=json_set(data,'$.config.mcpServerIds',json((SELECT json_group_array(id) FROM mcp_servers WHERE enabled=1 AND trim(name)<>'' AND trim(command)<>''))) WHERE json_type(data,'$.config.mcpServerIds') IS NULL AND COALESCE(json_extract(data,'$.config.mcpEnabled'),1)=1",[]).map_err(|e|e.to_string())?;
    tx.execute(
        "INSERT OR IGNORE INTO reverse_doc_meta VALUES('project-mcp-v1','1')",
        [],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

pub(super) fn selected_rows(rows: Vec<SqlRow>, ids: &[String]) -> Vec<SqlRow> {
    rows.into_iter()
        .filter(|r| {
            r.columns
                .get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| ids.iter().any(|s| s == id))
                && r.columns
                    .get("name")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| {
                        !matches!(
                            crate::mcp::sanitize_name(s).as_str(),
                            "docgen_git" | "docgen_research"
                        )
                    })
        })
        .collect()
}

pub(super) async fn tools(
    app: &AppHandle,
    ids: Vec<String>,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let rows =
        crate::db_commands::db_load(app.state(), crate::db_commands::DbTable::McpServers).await?;
    tokio::task::spawn_blocking(move || {
        let mut by_server = BTreeMap::new();
        for row in selected_rows(rows, &ids) {
            let id = get_model_text(&row.columns, "id");
            if let Some(spec) = mcp_specs_from_rows(vec![row]).pop() {
                if let Ok(tools) = crate::mcp::docgen_tool_names(&spec) {
                    by_server.insert(id, tools);
                }
            }
        }
        by_server
    })
    .await
    .map_err(|e| e.to_string())
}

pub(super) fn schedule_preview(time: String, cron: String) -> Result<Vec<String>, String> {
    let mut cursor = Local::now();
    let mut result = Vec::new();
    if !cron.is_empty() {
        validate_cron(&cron)?;
    }
    for _ in 0..3 {
        let next = if cron.is_empty() {
            let today = time_on(cursor.date_naive(), &time).ok_or("每日运行时间无效")?;
            if today > cursor.naive_local() {
                today
            } else {
                today + chrono::Duration::days(1)
            }
        } else {
            let start = cursor
                .with_second(0)
                .and_then(|v| v.with_nanosecond(0))
                .ok_or("无效时间")?
                + chrono::Duration::minutes(1);
            find_cron_slot(&cron, start, 1).ok_or("Cron 表达式没有可用时间")?
        };
        result.push(next.format("%Y-%m-%d %H:%M").to_string());
        cursor = Local
            .from_local_datetime(&next)
            .earliest()
            .ok_or("无效本地时间")?;
    }
    Ok(result)
}

pub(super) fn details(run: &Run) -> serde_json::Value {
    let summary = if run.result_summary.is_empty() {
        run.summaries.join("\n\n")
    } else {
        run.result_summary.clone()
    };
    let mut coverage = run.coverage.clone();
    if coverage.is_empty() {
        coverage = run
            .view
            .source_heads
            .iter()
            .map(|(path, sha)| Coverage {
                path: path.clone(),
                sha: sha.clone(),
                status: "pending".into(),
                evidence: String::new(),
            })
            .collect();
    }
    json!({"summary":summary,"logs":run.logs,"coverage":coverage,"deliveries":run.deliveries,
        "results":run.research.results,"findings":run.research.findings,"legacyAnalysis":run.analysis})
}

fn catalog_selection(
    catalog: &crate::wecom_dsh::DshModelCatalog,
    cfg: &ProjectConfig,
) -> Result<String, String> {
    let model = if cfg.dsh_model.trim().is_empty() {
        let mut options = catalog.groups.iter().flat_map(|g| &g.options);
        options
            .clone()
            .find(|opt| opt.value == catalog.current)
            .or_else(|| options.next())
            .ok_or("DSH 没有可用模型")?
            .value
            .clone()
    } else {
        crate::wecom_dsh::resolve_catalog_model(catalog, &cfg.dsh_model)?
    };
    if model == catalog.current
        && !cfg.dsh_effort.trim().is_empty()
        && catalog.effort.as_ref().is_some_and(|e| {
            !e.options.is_empty() && !e.options.iter().any(|v| v.value == cfg.dsh_effort)
        })
    {
        return Err(format!(
            "当前目录不支持思考强度 {}，请在项目设置中重新选择",
            cfg.dsh_effort
        ));
    }
    Ok(model)
}

pub(super) async fn preflight(
    app: &AppHandle,
    cfg: &ProjectConfig,
) -> Result<(ModelSettings, String), String> {
    engine_doc_dir(cfg)?;
    let config = cfg.clone();
    tokio::task::spawn_blocking(move || {
        git::checked_repo_root(&config.repo_path)?;
        if config.sources.is_empty() {
            return Err("请先配置来源仓库".to_owned());
        }
        for source in &config.sources {
            git::checked_repo_root(&source.path)?;
            if source.branch.trim().is_empty() {
                return Err(format!("请配置来源分支：{}", source.path));
            }
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())??;
    select_model(app, cfg).await
}

async fn select_model(
    app: &AppHandle,
    cfg: &ProjectConfig,
) -> Result<(ModelSettings, String), String> {
    let settings = model_settings(app, cfg).await?;
    if let Some(agent) = &settings.agent {
        let active = &agent.config;
        if active.model.trim().is_empty() || active.base_url.trim().is_empty() {
            return Err("请在模型广场配置天玑模型和接口地址".into());
        }
        let name = active.model.clone();
        return Ok((settings, name));
    }
    let workspace = engine_workspace(cfg);
    let catalog = reverse_doc_dsh_models(workspace.clone(), false)
        .await
        .map_err(|e| format!("读取模型目录失败：{e}"))?;
    let model = match catalog_selection(&catalog, cfg) {
        Ok(value) => value,
        Err(_) => {
            let fresh = reverse_doc_dsh_models(workspace, true)
                .await
                .map_err(|e| format!("刷新模型目录失败：{e}"))?;
            catalog_selection(&fresh, cfg).map_err(|e| format!("文档任务模型选择失败：{e}"))?
        }
    };
    Ok((settings, model))
}

pub(super) async fn check_model(
    guard: &JobGuard,
    run_id: &str,
    run: &Run,
) -> Result<ModelSettings, String> {
    let (app, id) = (&guard.app, &guard.id);
    update_phase(app, id, run_id, "preflight", "核验执行模型与文档目录")?;
    // pin_snapshots and ensure_direct_documents just validated these roots on this attempt.
    let roots_checked = run.prepared
        && !run.snapshots.is_empty()
        && run.snapshots.len() == run.config.sources.len()
        && run.snapshots.iter().zip(&run.config.sources).all(|(snap, src)| {
            snap.path == src.path && snap.branch == src.branch && !src.branch.trim().is_empty()
        });
    let (settings, _) = if roots_checked {
        select_model(app, &run.config).await?
    } else {
        preflight(app, &run.config).await?
    };
    cancelled(guard)?;
    Ok(settings)
}

fn reporter(guard: &JobGuard, run_id: &str, phase: &'static str) -> model::TurnReport {
    let (app, id, run) = (guard.app.clone(), guard.id.clone(), run_id.to_owned());
    Arc::new(move |kind, value| {
        if kind == "writer" {
            if let Ok(saved) = serde_json::from_str(value) {
                let _ = edit_run(&app, &id, &run, |r| {
                    r.writer_session = Some(saved);
                    Ok(())
                });
            }
        } else if kind == "session" {
            let _ = edit_run(&app, &id, &run, |r| {
                let reason = if phase == "repair" {
                    &r.pending_repair
                } else {
                    &r.view.detail
                };
                let reason = crate::wecom_sanitize::redact_diagnostic(reason)
                    .chars()
                    .take(280)
                    .collect();
                let execution = &mut r.view.execution;
                let action = if value == "new"
                    && phase != "quality"
                    && (phase == "repair"
                        || execution.session_turns.iter().any(|t| t.phase != "quality"))
                {
                    "checkpoint"
                } else {
                    value
                };
                execution.session_turns.push(SessionTurn {
                    phase: phase.into(),
                    action: action.into(),
                    at: Local::now().format("%H:%M:%S").to_string(),
                    reason,
                    ..Default::default()
                });
                execution.research_revision += 1;
                Ok(())
            });
        } else if kind == "plan" {
            let _ = edit_run(&app, &id, &run, |r| {
                r.view.execution.research_plan = crate::wecom_sanitize::redact_diagnostic(value);
                r.view.execution.research_revision += 1;
                Ok(())
            });
        } else if kind == "selection" {
            if matches!(phase, "generate" | "repair") {
                if let Ok((model, effort)) = serde_json::from_str::<(String, String)>(value) {
                    let _ = edit_run(&app, &id, &run, |r| {
                        r.view.execution.actual_model = model;
                        r.view.execution.actual_effort = effort;
                        Ok(())
                    });
                }
            }
        } else {
            progress(
                &app,
                &id,
                &run,
                phase,
                &crate::wecom_sanitize::redact_diagnostic(value)
                    .chars()
                    .take(120)
                    .collect::<String>(),
                0,
                0,
            );
        }
    })
}

fn required(brief: &SceneBrief, source: &SceneSource) -> bool {
    brief.kind.starts_with("baseline")
        || !source.change_files.is_empty()
        || !source.commits.is_empty()
        || source.base.as_ref().is_some_and(|sha| sha != &source.sha)
}

// Line counts are shared only within one assessment. Never cache a verdict for a line range.
type LineCounts = HashMap<(String, String, String), usize>;

fn evidence(brief: &SceneBrief, summary: &str, counts: &mut LineCounts) -> Vec<Coverage> {
    static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?:`[^`\r\n]+|[^`\s]+)@[a-fA-F0-9]{40,64}:L[0-9]+(?:-L[0-9]+)?")
            .unwrap()
    });
    let references: Vec<_> = PATTERN
        .find_iter(summary)
        .filter_map(|m| {
            let raw = m.as_str().trim_start_matches('`');
            model::citation(raw).map(|parts| (raw, parts))
        })
        .collect();
    brief
        .sources
        .iter()
        .map(|source| {
            let key = model::source_key(brief, source);
            let mut row = Coverage {
                path: source.path.clone(),
                sha: source.sha.clone(),
                status: "pending".into(),
                evidence: String::new(),
            };
            if !required(brief, source) {
                row.status = "unchanged".into();
                return row;
            }
            for (raw, (path, sha, _, end)) in &references {
                if *sha != source.sha
                    && source.base.as_deref() != Some(*sha)
                    && !source.commits.iter().any(|c| c == sha)
                {
                    continue;
                }
                let path = path.strip_prefix("./").unwrap_or(path);
                let relative = if key == "." {
                    path
                } else if let Some(rel) = path.strip_prefix(&format!("{key}/")) {
                    rel
                } else {
                    continue;
                };
                if relative.contains(':')
                    || relative
                        .split('/')
                        .any(|part| matches!(part, ".." | "." | ""))
                {
                    continue;
                }
                let file_key = (source.path.clone(), sha.to_string(), relative.to_owned());
                let lines = counts.entry(file_key).or_insert_with(|| {
                    let snapshot = SourceSnapshot {
                        path: source.path.clone(),
                        sha: sha.to_string(),
                        branch: source.branch.clone(),
                    };
                    git::source_file(&snapshot, relative, 4 * 1024 * 1024)
                        .ok().flatten().map_or(0, |file| file.text.lines().count())
                });
                if *end <= *lines {
                    row.status = "verified".into();
                    row.evidence = raw.to_string();
                    break;
                }
            }
            row
        })
        .collect()
}

/// Verify evidence for each linked service, including unchanged dependencies.
fn finding_proofs(
    brief: &SceneBrief,
    finding: &research::Finding,
    counts: &mut LineCounts,
) -> (HashMap<String, String>, Vec<String>) {
    let mut proofs = HashMap::new();
    let mut invalid = Vec::new();
    let scope = SceneBrief {
        kind: "baseline".into(),
        workspace: brief.workspace.clone(),
        sources: brief
            .sources
            .iter()
            .filter(|source| finding.services.contains(&model::source_key(brief, source)))
            .cloned()
            .collect(),
        ..Default::default()
    };
    for raw in &finding.evidence {
        let rows = evidence(&scope, &format!("`{raw}`"), counts);
        if let Some((src, _)) = scope
            .sources
            .iter()
            .zip(rows)
            .find(|(_, r)| r.status == "verified" && r.evidence == *raw)
        {
            proofs.insert(model::source_key(brief, src), raw.clone());
        } else {
            invalid.push(raw.clone());
        }
    }
    (proofs, invalid)
}

pub(super) fn finding_verified(brief: &SceneBrief, finding: &research::Finding) -> bool {
    let (proofs, invalid) = finding_proofs(brief, finding, &mut LineCounts::new());
    invalid.is_empty()
        && !finding.services.is_empty()
        && finding.services.iter().all(|s| proofs.contains_key(s))
}

struct Assessment {
    rows: Vec<Coverage>,
    issues: Vec<String>,
}

fn assess(brief: &SceneBrief, summary: &str, findings: &[research::Finding]) -> Assessment {
    let mut counts = LineCounts::new();
    let mut rows = evidence(brief, summary, &mut counts);
    let mut issues = Vec::new();
    let mut blocked = HashSet::new();
    for finding in findings {
        let topic = &finding.topic;
        let (proofs, invalid) = if finding.impact == "business" {
            finding_proofs(brief, finding, &mut counts)
        } else {
            Default::default()
        };
        for raw in invalid {
            issues.push(format!(
                "「{topic}」引用无效，请核对仓路径、固定版本和行号 {raw}"
            ));
        }
        for (src, row) in brief.sources.iter().zip(&mut rows) {
            let key = model::source_key(brief, src);
            if !finding.services.contains(&key) {
                continue;
            }
            match finding.impact.as_str() {
                "maintenance"
                    if !brief.kind.starts_with("baseline")
                        && !finding.conclusion.trim().is_empty()
                        && row.status == "pending" =>
                {
                    row.status = "maintenance".into();
                    row.evidence = finding.conclusion.clone();
                }
                "business" => {
                    if let Some(raw) = proofs.get(&key) {
                        if row.status != "unchanged" {
                            row.status = "verified".into();
                            row.evidence = raw.clone();
                        }
                    } else {
                        issues.push(format!("「{topic}」缺少 {key} 的有效源码依据"));
                        blocked.insert(key);
                    }
                }
                "pending" => {
                    issues.push(format!("「{topic}」{key} 待核实：{}", finding.conclusion));
                    blocked.insert(key);
                }
                _ => {}
            }
        }
    }
    let mut missing = Vec::new();
    for (src, row) in brief.sources.iter().zip(&mut rows) {
        let key = model::source_key(brief, src);
        if blocked.contains(&key) {
            // Preserve valid evidence even when another topic is unresolved.
            if row.status != "unchanged" {
                row.status = "pending".into();
            }
        } else if row.status == "pending" {
            missing.push(key);
        }
    }
    if !missing.is_empty() {
        let mut message = format!("请补充源码依据（{}）", missing.join("、"));
        if !brief.kind.starts_with("baseline") {
            message.push_str("。若多仓仅有同类维护性变化，可用一条 maintenance 记录列出 services 并说明无业务影响的依据");
        }
        issues.push(message);
    }
    Assessment { rows, issues }
}

fn check_run(brief: &SceneBrief, run: &Run, summary: &str, markdown: bool) -> Assessment {
    let mut result = assess(brief, summary, &run.research.findings);
    if run.request.kind == Kind::Baseline && !markdown {
        result
            .issues
            .push("请在目标目录写入有效的 Markdown 基线文档".into());
    }
    if !run.research.unread.is_empty() {
        result.issues.push(format!(
            "用 research_results 按 id 整合子任务结果，失败项自行核实：{}",
            run.research.unread.join("、")
        ));
    }
    result
}

pub(super) fn research_check(brief: &SceneBrief, run: &Run) -> Result<serde_json::Value, String> {
    let mut summary = run.result_summary.clone();
    let (markdown, files) = run
        .before_documents
        .as_ref()
        .ok_or("缺少初始文档快照")?
        .live_citations(&mut summary)?;
    let result = check_run(brief, run, &summary, markdown);
    let sources: Vec<_> = brief
        .sources
        .iter()
        .zip(&result.rows)
        .filter(|(_, row)| row.status != "unchanged")
        .map(|(src, row)| json!({"service":model::source_key(brief,src),"status":row.status}))
        .collect();
    Ok(
        json!({"ready":result.issues.is_empty(), "issues":result.issues, "sources":sources, "changedFiles":files,
        "notes":run.research.findings.iter().filter(|f| f.impact == "note").map(|f| &f.topic).collect::<Vec<_>>() }),
    )
}

fn finish_turn(run: &mut Run, quality: bool) {
    let execution = &mut run.view.execution;
    if let Some(turn) = execution.session_turns.last_mut() {
        if !turn.finished && (turn.phase == "quality") == quality {
            turn.evidence_count = execution.verified_sources;
            turn.files = run.view.files.len();
            turn.finished = true;
            execution.research_revision += 1;
        }
    }
}

fn notes(run: &Run) -> String {
    let mut notes = String::new();
    if run.pending_repair.is_empty()
        && (!run.analysis.is_empty()
            || !run.research.results.is_empty()
            || !run.research.findings.is_empty())
    {
        notes.push_str("已有研究记录可用 research_results 按需查询，旧笔记见 legacy。\n");
    }
    if !run.pending_repair.is_empty() {
        notes.push_str(&format!(
            "定向修订以下问题，保留正确内容。完成后简述本次任务的整体成果。\n{}",
            run.pending_repair
        ));
    }
    notes
}

async fn verify(
    guard: &JobGuard,
    run_id: &str,
    brief: &SceneBrief,
    run: &mut Run,
) -> Result<(), String> {
    let brief = brief.clone();
    let saved = run.clone();
    let Assessment {
        rows: coverage,
        issues,
    } = tokio::task::spawn_blocking(move || {
        let mut summary = saved.result_summary.clone();
        if let Some(snapshot) = &saved.latest_documents {
            snapshot.append_citations(&saved.view.files, &mut summary);
        }
        check_run(
            &brief,
            &saved,
            &summary,
            saved
                .latest_documents
                .as_ref()
                .is_some_and(Snapshot::has_markdown),
        )
    })
    .await
    .map_err(|e| e.to_string())?;
    let reason = if issues.is_empty() {
        String::new()
    } else {
        format!(
            "覆盖核验发现以下问题，请按原 topic 更新 research_findings，保留已核实内容。\n{}",
            issues.join("\n")
        )
    };
    *run = edit_run(&guard.app, &guard.id, run_id, |r| {
        r.view.execution.verified_sources = coverage
            .iter()
            .filter(|row| matches!(row.status.as_str(), "verified" | "maintenance"))
            .count();
        r.view.execution.required_sources = coverage
            .iter()
            .filter(|row| row.status != "unchanged")
            .count();
        finish_turn(r, false);
        r.coverage = coverage;
        r.pending_repair = reason;
        Ok(r.clone())
    })?;
    Ok(())
}

pub(super) async fn execute(
    guard: &JobGuard,
    run_id: &str,
    settings: &ModelSettings,
    brief: &SceneBrief,
    run: &mut Run,
) -> Result<(), String> {
    let (app, id) = (&guard.app, &guard.id);
    let broker = research::Broker::start(guard, run_id, settings, brief, run).await?;
    let custom;
    let brief = if settings.system_prompt.contains("{files}")
        || settings.system_prompt.contains("{file_count}")
    {
        custom = broker.materialize().await?;
        &custom
    } else {
        brief
    };
    let mut session = ModelSession::new(settings);
    session.research = Some(broker.spec(true));
    session.writer = Some(model::Writer::new(
        run_id,
        brief,
        run.writer_session.clone(),
        run.view.completed_batches > 0 || !run.view.execution.session_turns.is_empty(),
    ));
    let mut attempts = 0;
    let mut write = run.view.completed_batches == 0 || !run.pending_repair.is_empty();
    if run.result_summary.is_empty() && !run.summaries.is_empty() {
        run.result_summary = run.summaries.join("\n\n");
        edit_run(app, id, run_id, |r| {
            r.result_summary = run.result_summary.clone();
            Ok(())
        })?;
    }
    loop {
        cancelled(guard)?;
        let before = if write && !run.pending_repair.is_empty() {
            Some((
                run.pending_repair.clone(),
                run.latest_documents.clone(),
                run.coverage.clone(),
            ))
        } else {
            None
        };
        if write {
            let repair = !run.pending_repair.is_empty();
            let phase = if repair { "repair" } else { "generate" };
            update_phase(
                app,
                id,
                run_id,
                phase,
                if repair {
                    "正在补读证据并修订文档"
                } else {
                    "引擎正在探索工作区并更新文档"
                },
            )?;
            edit_run(app, id, run_id, |r| {
                r.view.execution.actual_engine = settings.engine.clone();
                if let Some(agent) = &settings.agent {
                    r.view.execution.actual_model = agent.config.model.clone();
                    r.view.execution.actual_effort = agent.thinking.clone();
                }
                if repair {
                    r.view.execution.repair_count += 1;
                }
                Ok(())
            })?;
            session.report = Some(reporter(guard, run_id, phase));
            let result = generate_scene_with_retry(
                app,
                guard,
                id,
                run_id,
                settings,
                &session,
                brief,
                &notes(run),
            )
            .await;
            let (summary, recovered) = match result {
                Ok(value) => value,
                Err(e) => {
                    capture_documents(app, id, run_id).await?;
                    return Err(format!("引擎文档任务失败\n{}", friendly_turn_error(&e)));
                }
            };
            // Until the delegated work has settled, a restart must return to the writer.
            broker.drain().await?;
            *run = checkpoint_documents(app, id, run_id, Some((0, summary))).await?;
            if recovered {
                wait_while_running(guard, TRANSIENT_COOLDOWN_SECS).await?;
            }
        }
        cancelled(guard)?;
        let resolved = broker.materialize().await?;
        verify(guard, run_id, &resolved, run).await?;
        if run.pending_repair.is_empty() {
            update_phase(
                app,
                id,
                run_id,
                "quality",
                if settings.quality_check {
                    "正在独立核对文档与固定提交"
                } else {
                    "正在整理文档变更"
                },
            )?;
            // The reviewer owns a read-only process. The writer stays idle with its lease.
            let mut reviewer = ModelSession::new(settings);
            reviewer.reader = true;
            reviewer.research = Some(broker.spec(false));
            reviewer.report = Some(reporter(guard, run_id, "quality"));
            let quality = model::quality_scene(
                app,
                settings,
                &reviewer,
                brief,
                &run.result_summary,
                &run.coverage,
                &run.view.files,
                &run.research.last_blockers,
                guard.flag.clone(),
            )
            .await?;
            reviewer.stop().await;
            cancelled(guard)?;
            let blocked = model::quality_blocks(&quality);
            *run = edit_run(app, id, run_id, |r| {
                finish_turn(r, true);
                r.view.quality = quality.clone();
                if blocked {
                    r.pending_repair = quality.clone();
                } else if model::quality_passed(&quality) || !settings.quality_check {
                    r.research.last_blockers.clear();
                }
                Ok(r.clone())
            })?;
            if !blocked {
                if settings.quality_check && !model::quality_passed(&quality) {
                    return Err("质检未返回明确结论，文档已保留，可继续质检".into());
                }
                session.stop().await;
                return Ok(());
            }
        }
        if before.is_some_and(|(reason, docs, coverage)| {
            reason == run.pending_repair && docs == run.latest_documents && coverage == run.coverage
        }) {
            return Err(format!(
                "本次修订未解决相同问题，已保留文档。\n{}",
                run.pending_repair
            ));
        }
        if !run.config.auto_repair || attempts >= 2 {
            return Err(format!("文档已保留，待继续修订。\n{}", run.pending_repair));
        }
        attempts += 1;
        write = true;
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture_config;
    use super::*;
    use model::quality_passed;

    #[test]
    fn historical_task_decodes_without_scene_fields() {
        let request = Request {
            kind: Kind::Baseline,
            baseline_mode: BaselineMode::Atlas,
            start_date: None,
            end_date: None,
        };
        let mut data = serde_json::to_value(new_run(fixture_config("legacy"), request)).unwrap();
        for key in [
            "actualModel",
            "actualEngine",
            "actualEffort",
            "errorKind",
            "repairCount",
            "verifiedSources",
            "requiredSources",
            "summary",
        ] {
            data["view"].as_object_mut().unwrap().remove(key);
        }
        for key in ["mcpServerIds", "parallelAnalysis", "autoRepair"] {
            data["config"].as_object_mut().unwrap().remove(key);
        }
        for key in [
            "logs",
            "analysis",
            "research",
            "coverage",
            "deliveries",
            "result_summary",
            "pending_repair",
        ] {
            data.as_object_mut().unwrap().remove(key);
        }
        let decoded: Run = serde_json::from_value(data).unwrap();
        assert!(decoded.config.parallel_analysis && decoded.config.auto_repair);
        assert!(decoded.view.execution.actual_model.is_empty());
        assert!(decoded.coverage.is_empty());
    }

    #[test]
    fn nested_document_repository_stays_inside_workspace() {
        let mut cfg = fixture_config("prod");
        cfg.workspace_path = "prod".into();
        cfg.repo_path = "prod/parent.pom".into();
        cfg.doc_dir = "docs/architecture".into();
        assert_eq!(
            engine_doc_dir(&cfg).unwrap(),
            "parent.pom/docs/architecture"
        );
        cfg.repo_path = "prod-other/parent.pom".into();
        assert!(engine_doc_dir(&cfg).is_err());
    }

    #[test]
    fn initial_coverage_in_28_repositories_skips_inactive_sources() {
        let mut scene = SceneBrief {
            workspace: "prod".into(),
            sources: (0..28)
                .map(|n| SceneSource {
                    path: format!("prod/{n}/api"),
                    sha: format!("{n:040x}"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        for kind in ["baseline-atlas", "baseline", "incremental", "backfill"] {
            scene.kind = kind.into();
            let baseline = kind.starts_with("baseline");
            if !baseline {
                scene.sources[0].commits = vec!["a".repeat(40)];
                scene.sources[1].change_files = vec!["src/lib.rs".into()];
            }
            assert_eq!(
                scene.sources.iter().filter(|s| required(&scene, s)).count(),
                if baseline { 28 } else { 2 }
            );
            let rows = evidence(&scene, "## 覆盖\n所有来源仓都已覆盖", &mut LineCounts::new());
            assert_eq!(rows[0].status, "pending");
            assert_eq!(
                rows[27].status,
                if baseline { "pending" } else { "unchanged" }
            );
        }
    }

    #[test]
    fn coverage_accepts_refactors_only_with_real_file_and_lines() {
        let dir = std::env::temp_dir().join(format!("rd evidence {}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .current_dir(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap().trim().to_string()
        };
        git(&["init"]);
        std::fs::write(dir.join("order model.rs"), "fn order() {}\n").unwrap();
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=Doc",
            "-c",
            "user.email=doc@example.test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "refactor",
        ]);
        let sha = git(&["rev-parse", "HEAD"]);
        let scene = SceneBrief {
            kind: "incremental".into(),
            workspace: dir.to_string_lossy().into_owned(),
            sources: vec![SceneSource {
                path: dir.to_string_lossy().into_owned(),
                sha: sha.clone(),
                change_files: vec!["order model.rs".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        let summary = format!("纯重构，无业务变化。`order model.rs@{sha}:L1`");
        let mut item = research::Finding {
            services: vec![".".into()],
            impact: "maintenance".into(),
            conclusion: "仅重命名内部局部变量".into(),
            ..Default::default()
        };
        assert_eq!(
            assess(&scene, "", &[item.clone()]).rows[0].status,
            "maintenance"
        );
        item.impact = "pending".into();
        assert_eq!(
            assess(&scene, &summary, &[item.clone()]).rows[0].status,
            "pending"
        );
        item.impact = "business".into();
        item.evidence = vec![format!("order model.rs@{sha}:L1")];
        assert_eq!(
            assess(&scene, "自然语言摘要", &[item.clone()]).rows[0].status,
            "verified"
        );
        assert!(finding_verified(&scene, &item));
        let mut pair = scene.clone();
        pair.sources.push(SceneSource {
            path: format!("{}/other", pair.workspace),
            ..pair.sources[0].clone()
        });
        let mut chain = item.clone();
        chain.services.push("other".into());
        let check = assess(&pair, "", &[chain.clone()]);
        assert_eq!(check.rows[0].status, "verified");
        assert_eq!(check.rows[1].status, "pending");
        assert!(!finding_verified(&pair, &chain));
        item.evidence = vec![format!("order model.rs@{sha}:L22")];
        assert_eq!(assess(&scene, &summary, &[item]).rows[0].status, "pending");
        let mut counts = LineCounts::new();
        assert_eq!(evidence(&scene, &summary, &mut counts)[0].status, "verified");
        assert_eq!(
            evidence(&scene, &summary.replace(":L1", ":L99"), &mut counts)[0].status,
            "pending"
        );
        assert_eq!(counts.len(), 1);
        assert_eq!(
            evidence(&scene, &summary.replace(&sha, &"a".repeat(40)), &mut counts)[0].status,
            "pending"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backfill_28_sources_only_requests_four_missing_assessments() {
        let brief = SceneBrief {
            kind: "backfill".into(),
            workspace: "prod".into(),
            sources: (0..28)
                .map(|n| SceneSource {
                    path: format!("prod/service-{n}"),
                    sha: format!("{n:040x}"),
                    commits: if n < 14 {
                        vec![format!("{n:040x}")]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let mut finding = research::Finding {
            impact: "maintenance".into(),
            conclusion: "仅更新注释".into(),
            services: (0..10).map(|n| format!("service-{n}")).collect(),
            ..Default::default()
        };
        let note = research::Finding {
            impact: "note".into(),
            ..finding.clone()
        };
        let check = assess(&brief, "", &[finding.clone(), note]);
        assert_eq!(check.issues.len(), 1);
        assert!(check.issues[0].contains("service-10、service-11、service-12、service-13）"));
        assert_eq!(check.rows.iter().filter(|row| row.status == "pending").count(), 4);
        assert_eq!(
            check
                .rows
                .iter()
                .filter(|row| row.status == "maintenance")
                .count(),
            10
        );
        finding
            .services
            .extend((10..14).map(|n| format!("service-{n}")));
        assert!(assess(&brief, "", &[finding]).issues.is_empty());
    }

    #[test]
    fn quality_markdown_blocker_routes_back_to_writer() {
        let report = "## 质检结论\n\n发现 **1 项阻断问题**。\n\n### [阻断] 模型回落规则已变化";
        assert!(model::quality_blocks(report));
        assert!(model::quality_blocks("1. **[阻断]** 描述过时"));
        assert!(model::quality_blocks("- **[block]** stale"));
        assert!(!quality_passed(&format!("未发现过时或矛盾\n{report}")));
        assert!(quality_passed("### **未发现过时或矛盾**。"));
        assert!(!model::quality_blocks("### [建议] 说明 [阻断] 的含义"));
        assert!(!quality_passed("```md\n未发现过时或矛盾\n```"));
        assert!(!quality_passed("未发现过时或矛盾的依据仍不足"));
    }

    #[test]
    fn quality_requires_clear_conclusion() {
        assert!(quality_passed("- 未发现过时或矛盾\n- [建议] 补充链接"));
        assert!(!quality_passed("[阻断] 过时\n未发现过时或矛盾"));
        assert!(!quality_passed("正在检查"));
        assert!(!quality_passed(""));
    }

    #[test]
    fn project_mcp_defaults_freeze_once() {
        let conn = Connection::open_in_memory().unwrap();
        db_schema(&conn).unwrap();
        conn.execute_batch(r#"CREATE TABLE mcp_servers(id TEXT, enabled INTEGER, name TEXT, command TEXT);
            INSERT INTO mcp_servers VALUES ('one',1,'reader','read'),('two',0,'disabled','no');
            INSERT INTO reverse_doc_projects VALUES ('old','{"config":{}}'),('off','{"config":{"mcpEnabled":false}}'),('none','{"config":{"mcpServerIds":[]}}');"#).unwrap();
        migrate_mcp_selection(&conn).unwrap();
        conn.execute("UPDATE mcp_servers SET enabled=1", [])
            .unwrap();
        migrate_mcp_selection(&conn).unwrap();
        let ids = |id: &str| {
            conn.query_row("SELECT json_extract(data,'$.config.mcpServerIds') FROM reverse_doc_projects WHERE id=?1", [id], |r|r.get::<_,Option<String>>(0)).unwrap()
        };
        assert_eq!(ids("old").unwrap(), r#"["one"]"#);
        assert_eq!(ids("none").unwrap(), "[]");
        assert!(ids("off").is_none());
    }

    #[test]
    fn invalid_bound_model_never_substitutes_current() {
        let mut cfg = fixture_config("prod");
        let catalog=serde_json::from_value(json!({"current":"available","groups":[{"group":"provider","name":"provider","options":[{"value":"available","name":"available"}]}]})).unwrap();
        cfg.dsh_model = r#"["sub2","gpt-6.1-sol"]"#.into();
        assert!(catalog_selection(&catalog, &cfg).is_err());
        cfg.dsh_model = "available".into();
        assert_eq!(catalog_selection(&catalog, &cfg).unwrap(), "available");
    }

    #[test]
    fn schedule_preview_returns_three_distinct_slots() {
        for cron in ["", "5 14 * * *"] {
            let slots = schedule_preview("18:00".into(), cron.into()).unwrap();
            assert_eq!(slots.len(), 3);
            assert!(slots.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }
}
