//! Engine scene checkpoints, source evidence and UI progress.
use super::*;
use chrono::TimeZone;
use serde_json::json;
use std::collections::BTreeSet;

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
    } else if error.contains("覆盖核验发现以下问题") {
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
    let sources = run
        .config
        .sources
        .iter()
        .filter_map(|source| {
            let sha = run.view.source_heads.get(&source.path)?;
            let base = run.research.bases.get(&source.path).or_else(|| {
                run.scene_brief
                    .as_ref()?
                    .sources
                    .iter()
                    .find(|item| item.path == source.path)?
                    .base
                    .as_ref()
            });
            Some(json!({"path":source.path,"branch":source.branch,"sha":sha,"base":base}))
        })
        .collect::<Vec<_>>();
    let findings = run
        .research
        .findings
        .iter()
        .map(|item| {
            let mut value = json!(item);
            if run.scene_prompt.is_some()
                && item.impact == "business"
                && item.disposition == Some(research::Disposition::Updated)
                && valid_disposition_paths(run, item)
                && item
                    .documents
                    .iter()
                    .all(|path| run.view.files.contains(path))
            {
                value["verifiedDocuments"] = json!(item.documents);
            }
            value
        })
        .collect::<Vec<_>>();
    json!({"summary":summary,"logs":run.logs,"coverage":coverage,"deliveries":run.deliveries,
        "results":run.research.results,"findings":findings,"sources":sources,"legacyAnalysis":run.analysis})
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
        && run
            .snapshots
            .iter()
            .zip(&run.config.sources)
            .all(|(snap, src)| {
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
                        .ok()
                        .flatten()
                        .map_or(0, |file| file.text.lines().count())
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
        if finding.impact == "pending" {
            let services = finding.services.join("、");
            issues.push(format!(
                "「{topic}」{services} 待核实：{}",
                finding.conclusion
            ));
            blocked.extend(finding.services.iter().cloned());
            continue;
        }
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

fn valid_disposition_paths(run: &Run, item: &research::Finding) -> bool {
    let daily = run.daily_log_path();
    !item.documents.is_empty()
        && item.documents.iter().all(|path| {
            documents::within_docs(&run.config.doc_dir, path)
                && path.to_ascii_lowercase().ends_with(".md")
                && !daily
                    .as_ref()
                    .is_some_and(|log| path.eq_ignore_ascii_case(log))
        })
}

fn disposition_error(
    run: &Run,
    item: &research::Finding,
    docs: &documents::DocumentState,
) -> Option<String> {
    use research::Disposition::*;
    let reason = if !valid_disposition_paths(run, item) {
        "请提供文档仓相对的目标 Markdown 路径（不能使用自动日更日志）"
    } else {
        match item.disposition {
            Some(Updated)
                if item
                    .documents
                    .iter()
                    .all(|path| docs.changed.contains(path)) =>
            {
                return None
            }
            Some(Updated) => "已更新的文档必须有实际差异",
            Some(Covered)
                if !item.section.trim().is_empty()
                    && !item.reason.trim().is_empty()
                    && item
                        .documents
                        .iter()
                        .all(|path| docs.markdown.contains(path)) =>
            {
                return None
            }
            Some(Covered) => "请提供现存非空文档、具体章节和保留理由",
            None => "请说明已更新（updated）或现有文档已覆盖（covered）",
        }
    };
    Some(format!("「{}」：{reason}", item.topic))
}

fn location_error(
    item: &research::Finding,
    mut markdown: impl FnMut(&str) -> Result<String, String>,
) -> Option<String> {
    if item.locations.is_empty()
        || item
            .documents
            .iter()
            .any(|path| !item.locations.iter().any(|location| &location.path == path))
    {
        return Some(format!("「{}」缺少每份业务文档的具体行号位置", item.topic));
    }
    for location in &item.locations {
        if !item.documents.contains(&location.path)
            || !research::valid_review_range(location.start_line, location.end_line)
        {
            return Some(format!(
                "「{}」的文档定位无效：{}",
                item.topic,
                location.label()
            ));
        }
        let Ok(text) = markdown(&location.path) else {
            return Some(format!(
                "「{}」无法读取文档位置：{}",
                item.topic,
                location.label()
            ));
        };
        let lines = &mut text
            .lines()
            .skip(location.start_line - 1)
            .take(location.end_line - location.start_line + 1);
        let mut count = 0;
        let mut has_content = false;
        for line in lines {
            count += 1;
            has_content |= !line.trim().is_empty();
        }
        if count != location.end_line - location.start_line + 1 || !has_content {
            return Some(format!(
                "「{}」的文档行号超出范围或无内容：{}",
                item.topic,
                location.label()
            ));
        }
    }
    None
}

fn check_run(
    brief: &SceneBrief,
    run: &Run,
    summary: &str,
    docs: &documents::DocumentState,
    mut markdown: impl FnMut(&str) -> Result<String, String>,
) -> Assessment {
    let mut result = assess(brief, summary, &run.research.findings);
    if run.missing_portal_sync(&docs.changed) {
        let path = format!("{}/index.html", run.config.doc_dir);
        result.issues.push(format!("子文档已更新，需用 document_sync_portal 将本版日志同步到 {path}；仅更新研究记录不足以交付。"));
    }
    if let Some(error) = run
        .latest_documents
        .as_ref()
        .and_then(|snapshot| snapshot.check_portal_source().err())
    {
        result.issues.push(error);
    }
    if run.scene_prompt.is_some() {
        let mut handled = HashSet::new();
        for item in &run.research.findings {
            match item.impact.as_str() {
                "business" => match disposition_error(run, item, docs).or_else(|| {
                    run.structured_quality
                        .then(|| location_error(item, &mut markdown))
                        .flatten()
                }) {
                    Some(error) => {
                        result.issues.push(error);
                        for (source, row) in brief.sources.iter().zip(&mut result.rows) {
                            if required(brief, source)
                                && item.services.contains(&model::source_key(brief, source))
                            {
                                row.status = "pending".into();
                            }
                        }
                    }
                    None => handled.extend(item.services.iter().map(String::as_str)),
                },
                "maintenance" if !item.conclusion.trim().is_empty() => {
                    handled.extend(item.services.iter().map(String::as_str));
                }
                _ => (),
            }
        }
        if run.request.kind != Kind::Baseline || run.structured_quality {
            for (source, row) in brief.sources.iter().zip(&mut result.rows) {
                let service = model::source_key(brief, source);
                if required(brief, source) && !handled.contains(service.as_str()) {
                    row.status = "pending".into();
                    result
                        .issues
                        .push(format!("{service} 缺少业务文档处置或纯维护说明"));
                }
            }
        }
    }
    if run.request.kind == Kind::Baseline && docs.markdown.is_empty() {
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
    let before = run.before_documents.as_ref().ok_or("缺少初始文档快照")?;
    let docs = before.live_citations(&mut summary)?;
    let result = check_run(brief, run, &summary, &docs, |path| {
        before.live_markdown(path)
    });
    let sources: Vec<_> = brief
        .sources
        .iter()
        .zip(&result.rows)
        .filter(|(_, row)| row.status != "unchanged")
        .map(|(src, row)| json!({"service":model::source_key(brief,src),"status":row.status}))
        .collect();
    Ok(
        json!({"ready":result.issues.is_empty(), "issues":result.issues, "sources":sources, "changedFiles":docs.changed.len(),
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
    if let Some(brief) = &run.scene_brief {
        if brief.regen_start.is_some()
            || (brief.lookback_days.is_some() && !run.started_without_cursors)
        {
            notes.push_str("上次写出的文档已被恢复。请按本次列出的历史提交重新核对，并把缺失或回退的说明写回文档。群通知功能清单要列出这些提交对应的功能与规则变化；只有核实后确实没有业务变化时才写「无」。\n");
        } else if brief.lookback_days.is_some() {
            notes.push_str("本轮采集点为空，变更范围是各来源最近 7 个本地日、且当前固定提交可达的提交。群通知功能清单按该范围列出功能与规则变化。\n");
        }
    }
    if !run.protected_documents.is_empty() {
        notes.push_str("运行前已有未提交的文档必须保持原样。document_read 返回 writable=false 时，只可参考，不得修改；把需要补齐的业务内容写到不冲突的文档中。\n");
        if run.protects_document(&format!("{}/index.html", run.config.doc_dir)) {
            notes.push_str(
                "现有 index.html 有未提交改动，本轮跳过门户同步，不要另外写入或声称已同步。\n",
            );
        }
    }
    if run.pending_repair.is_empty()
        && (!run.analysis.is_empty()
            || !run.research.results.is_empty()
            || !run.research.findings.is_empty())
    {
        notes.push_str("已有研究记录可用 research_results 按需查询，旧笔记见 legacy。\n");
    }
    if !run.pending_repair.is_empty() {
        if run.portal_enabled() {
            notes.push_str("本轮可用 document_sync_portal：用 document_read 读取最新 Markdown 版本日志及指纹，选本版摘要行同步门户，不用 document_write 写 HTML。检查并纠正文档里过时的待同步说明；摘要变更后再次同步，按原 topic 更新结论，保留其余已核实内容。\n");
        }
        notes.push_str(&format!(
            "定向修订以下问题，保留正确内容。完成后简述本次任务的整体成果。\n{}",
            run.pending_repair
        ));
        if run
            .research
            .findings
            .iter()
            .any(|finding| finding.impact == "pending")
        {
            notes.push_str("\n查询 findings 中原待核实主题。若仅剩不影响本轮结论的运行验证，确认文档已明确标注后，按原 topic 改为 note，保留已有 business、固定源码证据和文档定位。若本轮结论确实缺证，补足依据或修订结论和对应文档，再用 research_check 核对。");
        }
    }
    notes
}

// Only checkpoint facts and author-supplied locators cross into the independent review.
fn review_handoff(run: &Run, quality_check: bool, verify_dispositions: bool) -> Option<String> {
    if !quality_check || !verify_dispositions {
        return None;
    }
    use research::Disposition::*;
    const MAX_BYTES: usize = 4000;
    const MAX_TOPICS: usize = 8;
    const PAGINATION: &str =
        "\n主题和定位仅为节选；用 research_results(section=findings) 分页读取完整记录和依据。";

    let scope = match (run.request.kind, run.request.baseline_mode) {
        (Kind::Baseline, BaselineMode::Atlas) => "概览基线：按各来源固定版本核对整体关系与关键流程。",
        (Kind::Baseline, BaselineMode::Exhaustive) => "完整基线：按各来源固定版本核对业务覆盖与细节。",
        (Kind::Incremental, _) => "增量更新：核对各来源从采集点到固定版本的变更。",
        (Kind::Backfill, _) => "日期回填：核对固定版本可达历史内日期区间的提交（按本地提交者日期，含首尾）；区分当时与现在。",
    };
    let daily = run.daily_log_path();
    let changed = run
        .view
        .files
        .iter()
        .filter(|path| {
            !daily
                .as_ref()
                .is_some_and(|log| path.eq_ignore_ascii_case(log))
        })
        .count();
    let date = run.request.date_label(&run.view.started_at);
    let mut handoff = format!("宿主检查点事实：{scope}\n任务日期：{date}\n实际变更文档共 {changed} 份（含删除，不计自动日更日志）。");
    if let Some(path) = run.view.files.iter().find(|path| {
        run.latest_documents
            .as_ref()
            .is_some_and(|snapshot| snapshot.is_synced_portal(path))
    }) {
        handoff.push_str(&format!("\n门户也在本轮检查点内，用 research_results(section=diff, path={path}) 核对版本和摘要。"));
    }
    if changed == 0 {
        handoff.push_str("无差异也须核对已有覆盖与纯维护的依据。");
    }
    handoff.push_str("\n作者待核线索（仅用于定位，不是证据或核验结论）：");

    let mut topics: Vec<_> = run
        .research
        .findings
        .iter()
        .filter_map(|finding| {
            let cross_repo = finding
                .services
                .first()
                .is_some_and(|first| finding.services.iter().any(|service| service != first));
            let (priority, disposition) = match (finding.impact.as_str(), finding.disposition) {
                ("business", Some(Updated)) => (if cross_repo { 0 } else { 2 }, "updated"),
                ("business", Some(Covered)) => (1, "covered"),
                ("maintenance", _) => (3, "maintenance"),
                _ => return None,
            };
            Some((priority, disposition, finding))
        })
        .collect();
    topics.sort_by_key(|(priority, _, _)| *priority);
    for (_, disposition, finding) in topics.into_iter().take(MAX_TOPICS) {
        // Use complete paths or leave them to pagination; a shortened path isn't a tool argument.
        let services: Vec<_> = finding
            .services
            .iter()
            .filter(|s| s.len() <= 120)
            .take(3)
            .collect();
        let documents: Vec<_> = finding
            .documents
            .iter()
            .filter(|p| p.len() <= 160)
            .take(2)
            .collect();
        let row = json!({
            "topic": locator_excerpt(&finding.topic), "disposition": disposition,
            "services": services, "documents": documents, "section": locator_excerpt(&finding.section),
            "locations": finding.locations.iter().filter(|loc| loc.path.len() <= 160).take(2).collect::<Vec<_>>(),
        }).to_string();
        if handoff.len() + 1 + row.len() + PAGINATION.len() > MAX_BYTES {
            break;
        }
        handoff.push('\n');
        handoff.push_str(&row);
    }
    handoff.push_str(PAGINATION);
    Some(handoff)
}

fn locator_excerpt(text: &str) -> &str {
    let mut end = text.len().min(120);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(super) async fn verify(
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
        let before = saved.before_documents.as_ref().ok_or("缺少初始文档快照")?;
        let after = saved.latest_documents.as_ref().ok_or("缺少本轮文档快照")?;
        let docs = before.snapshot_state(after);
        after.append_citations(&docs.changed, &mut summary);
        Ok::<_, String>(check_run(&brief, &saved, &summary, &docs, |path| {
            after.snapshot_markdown(path)
        }))
    })
    .await
    .map_err(|e| e.to_string())??;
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
        if r.structured_quality && !issues.is_empty() {
            r.view.quality = reason.clone();
            r.view.quality_review = Some(research::QualityReview {
                verdict: research::QualityVerdict::Blocked,
                issues,
                checked_evidence: 0,
                evidence: Vec::new(),
            });
        }
        r.pending_repair = reason;
        Ok(r.clone())
    })?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewerReport {
    verdict: research::QualityVerdict,
    checked_topics: Vec<String>,
    issues: Vec<ReviewerIssue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewerIssue {
    message: String,
    evidence: Vec<research::ReviewReference>,
}

fn observed_source(
    reads: &HashSet<research::ReviewReference>,
    service: &str,
    citations: &[String],
) -> bool {
    reads.iter().any(|reference| {
        let research::ReviewReference::Source {
            service: observed,
            citation,
        } = reference
        else {
            return false;
        };
        if observed != service {
            return false;
        }
        model::citation(citation).is_some_and(|(path, sha, start, end)| {
            let path = path.strip_prefix("./").unwrap_or(path);
            if service != "."
                && !path
                    .strip_prefix(service)
                    .is_some_and(|relative| relative.starts_with('/'))
            {
                return false;
            }
            citations.iter().filter_map(|raw| model::citation(raw)).any(
                |(expected_path, expected_sha, from, to)| {
                    path == expected_path.strip_prefix("./").unwrap_or(expected_path)
                        && sha == expected_sha
                        && start >= from
                        && end <= to
                },
            )
        })
    })
}

fn structured_review(
    run: &Run,
    output: Result<&str, &str>,
    observation: &research::ReviewObservation,
) -> research::QualityReview {
    use research::{QualityReview, QualityVerdict::*, ReviewReference::*};
    let evidence: BTreeSet<_> = observation
        .reads
        .iter()
        .map(|reference| match reference {
            Source { service, citation } => format!("{service}: {citation}"),
            Document(location) => location.label(),
        })
        .chain(observation.diffs.iter().map(|path| format!("diff: {path}")))
        .chain(
            observation
                .source_diffs
                .iter()
                .map(|(service, path, sha)| format!("source diff: {service}: {path}@{sha}")),
        )
        .collect();
    let mut result = QualityReview {
        verdict: Unverified,
        issues: Vec::new(),
        checked_evidence: evidence.len(),
        evidence: evidence.into_iter().collect(),
    };
    let unverified = |mut result: QualityReview, issue: &str| {
        result.issues.push(issue.into());
        result
    };
    let output = match output {
        Ok(output) => output,
        Err(reason) => return unverified(result, reason),
    };
    let text = output.trim();
    let text = text
        .strip_prefix("```json\n")
        .and_then(|report| report.strip_suffix("```"))
        .unwrap_or(text);
    let Ok(report) = serde_json::from_str::<ReviewerReport>(text) else {
        return unverified(result, "质检未返回有效的结构化结论，可继续质检");
    };
    match report.verdict {
        Blocked
            if !report.issues.is_empty()
                && report.issues.iter().all(|issue| {
                    !issue.message.trim().is_empty()
                        && issue.evidence.iter().any(|r| matches!(r, Source { .. }))
                        && issue
                            .evidence
                            .iter()
                            .all(|reference| observation.reads.contains(reference))
                }) =>
        {
            result.verdict = Blocked;
            result.issues = report
                .issues
                .into_iter()
                .map(|issue| {
                    let refs = issue
                        .evidence
                        .iter()
                        .map(research::ReviewReference::label)
                        .collect::<Vec<_>>()
                        .join("、");
                    let message: String = issue.message.trim().chars().take(500).collect();
                    format!("{message}（{refs}）")
                })
                .collect();
        }
        Approved if report.issues.is_empty() => {
            let topics = report
                .checked_topics
                .iter()
                .map(String::as_str)
                .collect::<HashSet<_>>();
            for finding in &run.research.findings {
                let confirmed = match finding.impact.as_str() {
                    "business" => {
                        !finding.locations.is_empty()
                            && !finding.services.is_empty()
                            && finding.locations.iter().all(|location| {
                                observation.reads.contains(&Document(location.clone()))
                            })
                            && finding.services.iter().all(|service| {
                                observed_source(&observation.reads, service, &finding.evidence)
                            })
                    }
                    "maintenance" => {
                        !finding.services.is_empty()
                            && finding.services.iter().all(|service| {
                                observation
                                    .source_diffs
                                    .iter()
                                    .any(|(observed, ..)| observed == service)
                            })
                    }
                    _ => continue,
                };
                if !confirmed || !topics.contains(finding.topic.as_str()) {
                    result.issues.push(format!(
                        "「{}」缺少质检读到的固定证据或核验结果",
                        finding.topic
                    ));
                }
            }
            let log = run.daily_log_path();
            for path in &run.view.files {
                if (path.to_ascii_lowercase().ends_with(".md")
                    || run
                        .latest_documents
                        .as_ref()
                        .is_some_and(|snapshot| snapshot.is_synced_portal(path)))
                    && !log
                        .as_ref()
                        .is_some_and(|log| path.eq_ignore_ascii_case(log))
                    && !observation.diffs.contains(path)
                {
                    result.issues.push(format!("未检查文档差异：{path}"));
                }
            }
            if result.checked_evidence == 0 {
                result.issues.push("没有读取可核验的固定证据".into());
            }
            if result.issues.is_empty() {
                result.verdict = Approved;
            }
        }
        _ => result
            .issues
            .push("质检依据不足，请读取文档快照和固定版本源码后继续核验".into()),
    }
    result
}

pub(super) async fn execute(
    guard: &JobGuard,
    run_id: &str,
    settings: &ModelSettings,
    brief: &SceneBrief,
    run: &mut Run,
    queries: Arc<queries::Queries>,
) -> Result<(), String> {
    let (app, id) = (&guard.app, &guard.id);
    let broker = research::Broker::start(guard, run_id, settings, brief, run, queries).await?;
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
    if let Some(writer) = &mut session.writer {
        writer.brokered = run.tracked_writes;
    }
    let mut attempts = 0;
    let verify_only = run.scene_prompt.is_some() && run.writer_step() == NextAction::Verify;
    let mut write = run.writer_step() != NextAction::Verify;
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
            broker.allow_write(run.tracked_writes)?;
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
            broker.allow_write(false)?;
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
            if !settings.quality_check {
                *run = edit_run(app, id, run_id, |saved| {
                    saved.skip_review();
                    Ok(saved.clone())
                })?;
                session.stop().await;
                return Ok(());
            }
            update_phase(app, id, run_id, "quality", "正在独立核对文档与固定提交")?;
            // The reviewer owns a read-only process. The writer stays idle with its lease.
            let mut review_settings = settings.clone();
            if run.structured_quality {
                review_settings.mcp_enabled = false;
                review_settings.git_tools = false;
            }
            let mut reviewer = ModelSession::new(&review_settings);
            reviewer.reader = true;
            reviewer.research = Some(if run.structured_quality {
                broker.begin_review(run)?
            } else {
                broker.spec(false)
            });
            reviewer.report = Some(reporter(guard, run_id, "quality"));
            let handoff = review_handoff(run, settings.quality_check, settings.verify_dispositions);
            let quality = model::quality_scene(
                app,
                &review_settings,
                &reviewer,
                brief,
                &run.result_summary,
                &run.coverage,
                &run.view.files,
                &run.research.last_blockers,
                handoff.as_deref(),
                run.structured_quality,
                guard.flag.clone(),
            )
            .await;
            reviewer.stop().await;
            cancelled(guard)?;
            if run.structured_quality {
                use research::QualityVerdict::*;
                let observation = broker.end_review()?;
                let diagnostic;
                let output = match &quality {
                    Ok(output) => Ok(output.as_str()),
                    Err(error) => {
                        diagnostic = friendly_turn_error(error);
                        Err(diagnostic.as_str())
                    }
                };
                let review = structured_review(run, output, &observation);
                let verdict = review.verdict;
                *run = edit_run(app, id, run_id, |saved| {
                    finish_turn(saved, true);
                    let report = match verdict {
                        Approved => "已通过质检".into(),
                        Blocked => review
                            .issues
                            .iter()
                            .map(|issue| format!("[阻断] {issue}"))
                            .collect::<Vec<_>>()
                            .join("\n"),
                        Unverified | Skipped => review.issues.join("\n"),
                    };
                    if verdict == Blocked {
                        saved.pending_repair.clone_from(&report);
                        saved.research.last_blockers.clone_from(&report);
                    } else {
                        saved.pending_repair.clear();
                        if verdict == Approved {
                            saved.research.last_blockers.clear();
                        }
                    }
                    saved.view.quality = report;
                    saved.view.quality_review = Some(review);
                    Ok(saved.clone())
                })?;
                if verdict == Unverified {
                    return Err(format!(
                        "本轮质检未核验，文档已保留，可继续质检。\n{}",
                        run.view.quality
                    ));
                }
                if verdict == Approved {
                    session.stop().await;
                    return Ok(());
                }
            } else {
                let quality = quality?;
                let blocked = model::quality_blocks(&quality);
                *run = edit_run(app, id, run_id, |saved| {
                    finish_turn(saved, true);
                    saved.view.quality = quality.clone();
                    if blocked {
                        saved.pending_repair = quality.clone();
                    } else if model::quality_passed(&quality) {
                        saved.research.last_blockers.clear();
                    }
                    Ok(saved.clone())
                })?;
                if !blocked {
                    if !model::quality_passed(&quality) {
                        return Err("质检未返回明确结论，文档已保留，可继续质检".into());
                    }
                    session.stop().await;
                    return Ok(());
                }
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
        if verify_only || !run.config.auto_repair || attempts >= 2 {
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
    fn structured_approval_requires_observed_document_sources_and_diff() {
        use research::{QualityVerdict::*, ReviewReference::*};
        let mut run = review_run(Kind::Incremental);
        let path = "doc/orders.md";
        let location = research::DocumentLocation {
            path: path.into(),
            start_line: 2,
            end_line: 4,
        };
        let sha = "f".repeat(40);
        let producer = format!("producer/order.rs@{sha}:L2-L4");
        let consumer = format!("consumer/order.rs@{sha}:L6");
        run.view.files = vec![path.into(), run.daily_log_path().unwrap()];
        run.research.findings.push(research::Finding {
            topic: "订单".into(),
            impact: "business".into(),
            services: vec!["producer".into(), "consumer".into()],
            evidence: vec![producer.clone(), consumer.clone()],
            locations: vec![location.clone()],
            ..Default::default()
        });
        let mut observed = research::ReviewObservation::default();
        let approval = r#"{"verdict":"approved","checkedTopics":["订单"],"issues":[]}"#;
        assert_eq!(
            structured_review(&run, Ok("未发现过时或矛盾"), &observed).verdict,
            Unverified
        );
        assert_eq!(
            structured_review(&run, Ok(approval), &observed).verdict,
            Unverified
        );
        observed.reads.insert(Document(location));
        observed.reads.insert(Source {
            service: "producer".into(),
            citation: format!("producer/order.rs@{sha}:L3"),
        });
        observed.reads.insert(Source {
            service: "consumer".into(),
            citation: producer,
        });
        observed.diffs.insert(path.into());
        assert_eq!(
            structured_review(&run, Ok(approval), &observed).verdict,
            Unverified
        );
        observed.reads.insert(Source {
            service: "consumer".into(),
            citation: consumer,
        });
        observed.diffs.clear();
        assert_eq!(
            structured_review(&run, Ok(approval), &observed).verdict,
            Unverified
        );
        observed.diffs.insert(path.into());
        let review = structured_review(&run, Ok(approval), &observed);
        assert_eq!(review.verdict, Approved);
        assert!(review
            .evidence
            .iter()
            .any(|proof| proof == "doc/orders.md:L2-L4"));
    }

    #[test]
    fn structured_blocker_needs_successful_pinned_read() {
        use research::{QualityVerdict::*, ReviewReference};
        let run = review_run(Kind::Incremental);
        let citation = format!("src/order.rs@{}:L2", "f".repeat(40));
        let source = json!({"kind":"source", "service":".", "citation":citation});
        let doc = json!({"kind":"document", "path":"doc/orders.md", "startLine":7, "endLine":8});
        let blocker = json!({"verdict":"blocked", "checkedTopics":[],
            "issues":[{"message":"订单章节与实现矛盾", "evidence":[source,doc]}]})
        .to_string();
        let mut observed = research::ReviewObservation::default();
        observed
            .reads
            .insert(serde_json::from_value::<ReviewReference>(source).unwrap());
        assert_eq!(
            structured_review(&run, Ok(&blocker), &observed).verdict,
            Unverified
        );
        observed
            .reads
            .insert(serde_json::from_value::<ReviewReference>(doc).unwrap());
        assert_eq!(
            structured_review(&run, Ok(&blocker), &observed).verdict,
            Blocked
        );
    }

    #[test]
    fn maintenance_approval_requires_source_diff_for_each_service() {
        use research::QualityVerdict::*;
        let mut run = review_run(Kind::Incremental);
        run.research.findings.push(research::Finding {
            impact: "maintenance".into(),
            topic: "构建维护".into(),
            services: vec!["a".into(), "b".into()],
            ..Default::default()
        });
        let mut observed = research::ReviewObservation::default();
        let output = r#"{"verdict":"approved","checkedTopics":["构建维护"],"issues":[]}"#;
        observed
            .source_diffs
            .insert(("a".into(), "a/Cargo.toml".into(), "a".repeat(40)));
        assert_eq!(
            structured_review(&run, Ok(output), &observed).verdict,
            Unverified
        );
        observed
            .source_diffs
            .insert(("b".into(), "b/Cargo.toml".into(), "b".repeat(40)));
        assert_eq!(
            structured_review(&run, Ok(output), &observed).verdict,
            Approved
        );
        assert_eq!(
            structured_review(&run, Err("质检关闭"), &observed).verdict,
            Unverified
        );
    }

    fn review_run(kind: Kind) -> Run {
        new_run(
            fixture_config("review-handoff"),
            Request {
                kind,
                baseline_mode: BaselineMode::Atlas,
                start_date: Some("2026-11-30".into()),
                end_date: Some("2026-12-02".into()),
            },
        )
    }

    #[test]
    fn restored_document_notes_require_business_checklist_items() {
        let mut run = review_run(Kind::Incremental);
        run.started_without_cursors = false;
        run.scene_brief = Some(SceneBrief {
            kind: "incremental".into(),
            regen_start: Some("2026-12-14".into()),
            regen_end: Some("2026-12-16".into()),
            ..Default::default()
        });
        let text = notes(&run);
        assert!(text.contains("功能与规则变化"), "{text}");
        assert!(text.contains("群通知功能清单"), "{text}");
        assert!(!text.contains("只因采集点"), "{text}");
    }

    #[test]
    fn required_portal_cannot_be_satisfied_by_claims_or_suppressed_by_reclassifying_a_finding() {
        let mut run = review_run(Kind::Backfill);
        run.structured_quality = true;
        run.tracked_writes = true;
        run.scene_prompt = Some("@sync-portal index.html".into());
        let mut docs = documents::DocumentState {
            changed: vec!["doc/guide.md".into()],
            markdown: HashSet::new(),
        };
        let missing = |run: &Run, docs: &documents::DocumentState| {
            check_run(&SceneBrief::default(), run, "门户已完成", docs, |_| {
                Ok(String::new())
            })
            .issues
            .iter()
            .any(|issue| issue.contains("document_sync_portal"))
        };
        assert!(missing(&run, &docs));
        run.research.findings.push(research::Finding {
            topic: "门户".into(),
            impact: "maintenance".into(),
            ..Default::default()
        });
        assert!(missing(&run, &docs));
        run.pending_repair = "继续修订".into();
        assert!(notes(&run).contains("document_sync_portal"));
        assert!(run.daily_log_path().is_none());
        run.request.kind = Kind::Incremental;
        docs.changed = vec![run.daily_log_path().unwrap()];
        assert!(!missing(&run, &docs));
        docs.changed = vec!["doc/guide.md".into()];
        run.scene_prompt = Some("不要更新 index.html".into());
        assert!(!missing(&run, &docs) && !run.portal_enabled());
    }

    #[test]
    fn review_handoff_prioritizes_cross_repo_and_covered_topics_even_with_no_business_diff() {
        use research::Disposition::*;
        let mut run = review_run(Kind::Incremental);
        let daily = run.daily_log_path().unwrap();
        run.view.files = vec![daily.to_ascii_uppercase()];
        run.research.findings = vec![
            research::Finding {
                topic: "构建维护".into(),
                impact: "maintenance".into(),
                conclusion: "作者维护结论".into(),
                ..Default::default()
            },
            research::Finding {
                topic: "订单已有覆盖".into(),
                impact: "business".into(),
                disposition: Some(Covered),
                documents: vec!["doc/orders.md".into()],
                section: "订单状态".into(),
                reason: "作者保留理由".into(),
                ..Default::default()
            },
        ];
        let empty = review_handoff(&run, true, true).unwrap();
        assert!(empty.contains("实际变更文档共 0 份") && empty.contains("无差异也须核对"));
        assert!(empty.contains("doc/orders.md") && empty.contains("订单状态"));
        assert!(!empty.contains("作者保留理由") && !empty.contains("作者维护结论"));
        assert!(review_handoff(&run, false, true).is_none());
        assert!(review_handoff(&run, true, false).is_none());

        // A new checkpoint changes the count and locators; deleted documents are still listed.
        run.view
            .files
            .extend(["doc/local.md".into(), "doc/deleted.md".into()]);
        run.research.findings.insert(
            0,
            research::Finding {
                topic: "单仓更新".into(),
                impact: "business".into(),
                disposition: Some(Updated),
                services: vec!["api".into(), "api".into()],
                documents: vec!["doc/local.md".into()],
                ..Default::default()
            },
        );
        run.research.findings.push(research::Finding {
            topic: "跨仓删除".into(),
            impact: "business".into(),
            disposition: Some(Updated),
            services: vec!["api".into(), "worker".into()],
            documents: vec!["doc/deleted.md".into()],
            evidence: vec!["作者原始引用".into()],
            ..Default::default()
        });
        let latest = review_handoff(&run, true, true).unwrap();
        assert!(latest.contains("实际变更文档共 2 份") && latest.contains("采集点到固定版本"));
        assert!(latest.contains("doc/deleted.md") && latest.contains("worker"));
        assert!(!latest.contains(&daily) && !latest.contains("作者原始引用"));
        for (first, second) in [
            ("跨仓删除", "订单已有覆盖"),
            ("订单已有覆盖", "单仓更新"),
            ("单仓更新", "构建维护"),
        ] {
            assert!(latest.find(first).unwrap() < latest.find(second).unwrap());
        }
    }

    #[test]
    fn review_handoff_bounds_backfill_topics_and_keeps_pagination() {
        let mut run = review_run(Kind::Backfill);
        let findings = (0..40)
            .map(|i| research::Finding {
                topic: format!("主题{i}"),
                impact: "maintenance".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        run.research.findings = findings.clone();
        let compact = review_handoff(&run, true, true).unwrap();
        assert!(compact.contains("2026-11-30 ~ 2026-12-02") && compact.contains("区分当时与现在"));
        assert_eq!(compact.matches("\"topic\":").count(), 8);
        for finding in &mut run.research.findings {
            finding.topic.push_str(&"🔍".repeat(200));
            finding.section = "界".repeat(200);
            finding.services = vec!["例".repeat(39); 3];
            finding.documents = vec!["节".repeat(50); 2];
        }
        let bounded = review_handoff(&run, true, true).unwrap();
        assert!(bounded.len() <= 4000 && bounded.contains("主题0"));
        assert!(bounded.matches("\"topic\":").count() < 8);
        assert!(bounded.contains("research_results(section=findings)"));
        for row in bounded.lines().filter(|line| line.starts_with('{')) {
            serde_json::from_str::<serde_json::Value>(row).unwrap();
        }
    }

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
            let rows = evidence(
                &scene,
                "## 覆盖\n所有来源仓都已覆盖",
                &mut LineCounts::new(),
            );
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
        assert_eq!(
            evidence(&scene, &summary, &mut counts)[0].status,
            "verified"
        );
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
    fn valid_cross_repo_citations_do_not_replace_document_dispositions() {
        let root = std::env::temp_dir().join(format!("rd dispositions {}", rand::random::<u64>()));
        let initialize = |name: &str| {
            let repo = root.join(name);
            std::fs::create_dir_all(&repo).unwrap();
            let path = repo.to_str().unwrap();
            git_stdout(path, &["init", "-b", "main"]).unwrap();
            std::fs::write(repo.join("order.rs"), "fn order() {}\n").unwrap();
            git_stdout(path, &["add", "order.rs"]).unwrap();
            git_stdout(
                path,
                &[
                    "-c",
                    "user.name=Doc",
                    "-c",
                    "user.email=doc@example.test",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "-m",
                    "fixture",
                ],
            )
            .unwrap();
            let sha = git_stdout(path, &["rev-parse", "HEAD"]).unwrap();
            SceneSource {
                path: path.into(),
                sha,
                change_files: vec!["order.rs".into()],
                ..Default::default()
            }
        };
        let producer = initialize("producer");
        let consumer = initialize("consumer");
        let citations = [
            format!("producer/order.rs@{}:L1", producer.sha),
            format!("consumer/order.rs@{}:L1", consumer.sha),
        ];
        let summary = citations
            .iter()
            .map(|raw| format!("- `{raw}`"))
            .collect::<Vec<_>>()
            .join("\n");
        let brief = SceneBrief {
            workspace: root.to_string_lossy().into(),
            kind: "incremental".into(),
            sources: vec![producer, consumer],
            ..Default::default()
        };
        let config = fixture_config("dispositions");
        let mut run = new_run(
            config.clone(),
            Request {
                kind: Kind::Incremental,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        let daily = run.daily_log_path().unwrap();
        let docs = documents::DocumentState {
            changed: vec!["doc/deleted.md".into(), daily.clone()],
            markdown: HashSet::from(["doc/current.md".into(), daily.clone()]),
        };
        let check = |run: &Run, summary: &str| {
            check_run(&brief, run, summary, &docs, |path| {
                if path == "doc/current.md" {
                    Ok("## 状态流转\n状态说明\n".into())
                } else {
                    Err("不存在".into())
                }
            })
        };
        assert!(check(&run, &summary).issues.is_empty());
        run.capture_policy(&config, None);
        assert_eq!(check(&run, &summary).issues.len(), 2);
        run.research.findings.push(research::Finding {
            topic: "订单状态".into(),
            impact: "business".into(),
            conclusion: "确认消费端映射".into(),
            services: vec!["producer".into(), "consumer".into()],
            evidence: citations.to_vec(),
            ..Default::default()
        });
        assert!(!check(&run, "").issues.is_empty());
        for path in [
            "doc/current.md",
            "doc/../outside.md",
            daily.as_str(),
            "doc/missing.md",
        ] {
            let item = &mut run.research.findings[0];
            item.disposition = Some(research::Disposition::Updated);
            item.documents = vec![path.into()];
            assert!(!check(&run, "").issues.is_empty(), "{path}");
        }
        run.research.findings[0].documents = vec!["doc/deleted.md".into()];
        assert!(check(&run, "").issues.is_empty());
        let item = &mut run.research.findings[0];
        item.disposition = Some(research::Disposition::Covered);
        item.documents = vec!["doc/current.md".into()];
        item.section = "状态流转".into();
        assert!(!check(&run, "").issues.is_empty());
        run.research.findings[0].reason = "现有规则覆盖该状态".into();
        assert!(check(&run, "").issues.is_empty());
        run.structured_quality = true;
        assert!(!check(&run, "").issues.is_empty());
        run.research.findings[0]
            .locations
            .push(research::DocumentLocation {
                path: "doc/current.md".into(),
                start_line: 2,
                end_line: 3,
            });
        assert!(!check(&run, "").issues.is_empty());
        run.research.findings[0].locations[0].end_line = 2;
        assert!(check(&run, "").issues.is_empty());
        let confirmed = check(&run, "").rows;
        let mut runtime = research::Finding {
            topic: "订单在实际环境中的运行表现".into(),
            impact: "pending".into(),
            conclusion: "源码已核实，不推断上线状态和实际效果".into(),
            services: vec!["producer".into(), "consumer".into()],
            ..Default::default()
        };
        run.research.findings.push(runtime.clone());
        assert_eq!(check(&run, "").issues.len(), 1);
        run.pending_repair = check(&run, "").issues.join("\n");
        assert!(notes(&run).contains("按原 topic 改为 note"));
        runtime.impact = "note".into();
        run.research.findings[1] = runtime;
        let check_after = check(&run, "");
        assert!(check_after.issues.is_empty());
        assert!(check_after.rows == confirmed);
        run.research.findings[0].evidence.pop();
        assert!(!check(&run, "").issues.is_empty());
        std::fs::remove_dir_all(root).unwrap();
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
        assert_eq!(
            check
                .rows
                .iter()
                .filter(|row| row.status == "pending")
                .count(),
            4
        );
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
    fn backfill_runtime_notes_do_not_replace_or_block_source_coverage() {
        let brief = SceneBrief {
            kind: "backfill".into(),
            workspace: "fixture".into(),
            sources: ["api", "ui", "docs"]
                .into_iter()
                .map(|name| SceneSource {
                    path: format!("fixture/{name}"),
                    commits: if name != "ui" {
                        vec!["pinned".into()]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let mut followup = research::Finding {
            topic: "解析任务运行边界".into(),
            impact: "pending".into(),
            services: vec!["api".into(), "ui".into()],
            conclusion: "固定源码行为已记录；上线和运行验证留待实测".into(),
            ..Default::default()
        };
        let before = assess(&brief, "", &[followup.clone()]);
        assert_eq!(
            before
                .issues
                .iter()
                .filter(|issue| issue.contains(&followup.topic))
                .count(),
            1
        );
        assert!(before.issues[0].contains("api、ui"));
        assert_eq!(before.rows[1].status, "unchanged");
        followup.impact = "note".into();
        let after = assess(&brief, "", &[followup]);
        assert_eq!(after.issues.len(), 1);
        assert!(after.issues[0].contains("api、docs"));
        assert_eq!(after.rows[0].status, "pending");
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
