//! Engine scene checkpoints, source evidence and UI progress.
use super::*;
use crate::db_commands::SqlRow;
use chrono::TimeZone;
use serde_json::json;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Coverage {
    path: String,
    sha: String,
    status: String,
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
                    .is_some_and(|s| !s.trim().eq_ignore_ascii_case("docgen-git"))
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
    json!({"summary":summary,"logs":run.logs,"coverage":coverage,"deliveries":run.deliveries})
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
    cfg: &ProjectConfig,
) -> Result<ModelSettings, String> {
    let (app, id) = (&guard.app, &guard.id);
    update_phase(app, id, run_id, "preflight", "核验执行模型与文档目录")?;
    let (settings, _) = preflight(app, cfg).await?;
    cancelled(guard)?;
    Ok(settings)
}

fn reporter(guard: &JobGuard, run_id: &str, phase: &'static str) -> model::TurnReport {
    let (app, id, run) = (guard.app.clone(), guard.id.clone(), run_id.to_owned());
    Arc::new(move |kind, value| {
        if kind == "selection" {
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

fn analysis_groups(brief: &SceneBrief) -> Vec<SceneBrief> {
    let mut sources: Vec<_> = brief
        .sources
        .iter()
        .filter(|s| required(brief, s))
        .cloned()
        .collect();
    if sources.len() < 2 {
        return Vec::new();
    }
    sources.sort_by_key(|source| std::cmp::Reverse(source.change_files.len()));
    let count = sources.len().min(3);
    let mut groups = vec![Vec::new(); count];
    for (index, source) in sources.into_iter().enumerate() {
        groups[index % count].push(source);
    }
    groups
        .into_iter()
        .map(|sources| SceneBrief {
            sources,
            ..brief.clone()
        })
        .collect()
}

async fn analyze(
    guard: &JobGuard,
    run_id: &str,
    settings: &ModelSettings,
    brief: &SceneBrief,
    run: &mut Run,
) -> Result<(), String> {
    use futures_util::stream::{FuturesUnordered, StreamExt};
    let (app, id) = (&guard.app, &guard.id);
    let groups = analysis_groups(brief);
    if groups.is_empty() {
        return Ok(());
    }
    let total = groups.iter().map(|g| g.sources.len()).sum();
    let mut done = 0;
    let mut jobs = FuturesUnordered::new();
    for group in &groups {
        let key = group
            .sources
            .iter()
            .map(|s| model::source_key(group, s))
            .collect::<Vec<_>>()
            .join("、");
        if run.analysis.contains_key(&key) {
            done += group.sources.len();
            continue;
        }
        jobs.push(async move {
            let result = model::analyze_sources(
                app,
                settings,
                group,
                guard.flag.clone(),
                reporter(guard, run_id, "analyze"),
            )
            .await;
            (key, group, result)
        });
    }
    if jobs.is_empty() {
        return Ok(());
    }
    update_phase(
        app,
        id,
        run_id,
        "analyze",
        &format!("正在并行分析来源仓（{} 个只读任务）", jobs.len()),
    )?;
    let mut model_error = None;
    while let Some((key, group, result)) = jobs.next().await {
        if guard.flag.load(Ordering::Acquire) {
            continue;
        }
        match result {
            Ok(notes) => {
                done += group.sources.len();
                let detail = format!("已分析 {key}");
                let notes = notes.chars().take(12000).collect::<String>();
                edit_run(app, id, run_id, |r| {
                    r.analysis.insert(key.clone(), notes.clone());
                    r.log(&detail);
                    Ok(())
                })?;
                run.analysis.insert(key, notes);
                progress(app, id, run_id, "analyze", &detail, done, total);
            }
            Err(e) => {
                if failure_kind("analyze", &e) == "model" {
                    model_error = Some(e);
                    continue;
                }
                let detail = format!("只读分析未完成，已交由主代理串行核实：{key}");
                edit_run(app, id, run_id, |r| {
                    r.log(&detail);
                    Ok(())
                })?;
                progress(app, id, run_id, "analyze", &detail, done, total);
            }
        }
    }
    cancelled(guard)?;
    model_error.map_or(Ok(()), Err)
}

// Verify at least one citation against an actual blob and line range per working source.
fn evidence(brief: &SceneBrief, summary: &str) -> Vec<Coverage> {
    let pattern =
        regex::Regex::new(r"(?:`[^`\r\n]+|[^`\s]+)@[a-fA-F0-9]{40,64}:L[0-9]+(?:-L[0-9]+)?")
            .unwrap();
    let references: Vec<_> = pattern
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
                let snapshot = SourceSnapshot {
                    path: source.path.clone(),
                    sha: sha.to_string(),
                    branch: source.branch.clone(),
                };
                if let Ok(Some(file)) = git::source_file(&snapshot, relative, 4 * 1024 * 1024) {
                    if *end <= file.text.lines().count() {
                        row.status = "verified".into();
                        row.evidence = raw.to_string();
                        break;
                    }
                }
            }
            row
        })
        .collect()
}

fn quality_passed(raw: &str) -> bool {
    !model::quality_blocks(raw)
        && raw.lines().any(|line| {
            line.trim_start_matches([' ', '-', '*'])
                .starts_with("未发现过时或矛盾")
        })
}

fn notes(run: &Run) -> String {
    let mut notes = String::new();
    for (key, body) in &run.analysis {
        notes.push_str(&format!("\n只读分析线索（{key}，自行复核）：\n{body}"));
    }
    if !run.pending_repair.is_empty() {
        notes.push_str(&format!("\n当前处于补读/修订阶段。复查现有文档，针对以下问题修订，保留正确内容。输出本轮完整合并摘要及所有仓的有效引用。\n问题：{}\n前次摘要：{}",run.pending_repair,run.result_summary));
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
    let mut summary = run.result_summary.clone();
    let changed = run.view.files.clone();
    let latest = run.latest_documents.clone();
    let coverage = tokio::task::spawn_blocking(move || {
        if let Some(snapshot) = latest {
            snapshot.append_citations(&changed, &mut summary);
        }
        evidence(&brief, &summary)
    })
    .await
    .map_err(|e| e.to_string())?;
    let missing = coverage
        .iter()
        .filter(|row| row.status == "pending")
        .map(|row| row.path.as_str())
        .collect::<Vec<_>>();
    let reason = if run.request.kind == Kind::Baseline
        && !run
            .latest_documents
            .as_ref()
            .is_some_and(|snapshot| snapshot.has_markdown())
    {
        "覆盖核验发现目标目录中没有有效的 Markdown 文档，请先写入基线。".into()
    } else if missing.is_empty() {
        String::new()
    } else {
        format!(
            "覆盖核验缺少可复查的固定提交引用，请补读：{}",
            missing.join("、")
        )
    };
    *run = edit_run(&guard.app, &guard.id, run_id, |r| {
        r.view.execution.verified_sources = coverage
            .iter()
            .filter(|row| row.status == "verified")
            .count();
        r.view.execution.required_sources = coverage
            .iter()
            .filter(|row| row.status != "unchanged")
            .count();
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
    if run.config.parallel_analysis && run.view.completed_batches == 0 {
        analyze(guard, run_id, settings, brief, run).await?;
    }
    let mut session = ModelSession::new(settings);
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
            *run = checkpoint_documents(app, id, run_id, Some((0, summary))).await?;
            if recovered {
                wait_while_running(guard, TRANSIENT_COOLDOWN_SECS).await?;
            }
        }
        cancelled(guard)?;
        verify(guard, run_id, brief, run).await?;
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
            // Each DSH process is configured with a fixed permission tier.
            // Release its workspace lease before opening the read-only reviewer.
            session.stop().await;
            let mut reviewer = ModelSession::new(settings);
            reviewer.report = Some(reporter(guard, run_id, "quality"));
            let quality = model::quality_scene(
                app,
                settings,
                &reviewer,
                brief,
                &run.result_summary,
                &serde_json::to_string(&run.coverage).map_err(|e| e.to_string())?,
                &run.view.files,
                guard.flag.clone(),
            )
            .await?;
            reviewer.stop().await;
            cancelled(guard)?;
            let blocked = model::quality_blocks(&quality);
            *run = edit_run(app, id, run_id, |r| {
                r.view.quality = quality.clone();
                if blocked {
                    r.pending_repair = quality.clone();
                }
                Ok(r.clone())
            })?;
            if !blocked {
                if settings.quality_check && !quality_passed(&quality) {
                    return Err("质检未返回明确结论，文档已保留，可继续质检".into());
                }
                return Ok(());
            }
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
    fn analysis_partitions_28_repositories_once_and_skips_inactive_sources() {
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
            let groups = analysis_groups(&scene);
            assert_eq!(groups.len(), if baseline { 3 } else { 2 });
            let paths: std::collections::BTreeSet<_> = groups
                .iter()
                .flat_map(|g| &g.sources)
                .map(|s| model::source_key(&scene, s))
                .collect();
            assert_eq!(paths.len(), if baseline { 28 } else { 2 });
            let rows = evidence(&scene, "## 覆盖\n所有来源仓都已覆盖");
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
        assert_eq!(evidence(&scene, &summary)[0].status, "verified");
        assert_eq!(
            evidence(&scene, &summary.replace(":L1", ":L99"))[0].status,
            "pending"
        );
        assert_eq!(
            evidence(&scene, &summary.replace(&sha, &"a".repeat(40)))[0].status,
            "pending"
        );
        std::fs::remove_dir_all(dir).unwrap();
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
