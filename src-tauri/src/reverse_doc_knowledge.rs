//! On-demand projection of completed runs. Old text is never added to a prompt automatically.
use super::*;

struct Candidate<'a> {
    id: String,
    run: &'a Run,
    finding: &'a Finding,
    versions: Vec<Value>,
    same_version: bool,
}

fn same_target(old: &ProjectConfig, current: &ProjectConfig) -> bool {
    old.id == current.id
        && engine_workspace(old) == engine_workspace(current)
        && old.repo_path == current.repo_path
        && old.doc_dir == current.doc_dir
}

fn valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn candidate<'a>(
    old: &'a Run,
    finding: &'a Finding,
    current: &Run,
    authorized: &HashMap<String, &SceneSource>,
) -> Option<Candidate<'a>> {
    if finding.topic.trim().is_empty()
        || finding.conclusion.trim().is_empty()
        || finding.services.is_empty()
        || !matches!(finding.impact.as_str(), "business" | "maintenance")
    {
        return None;
    }
    let mut services = finding.services.iter().collect::<Vec<_>>();
    services.sort();
    services.dedup();
    let mut same_version = scene_kind(&old.request) == scene_kind(&current.request)
        && match (&old.view.policy_id, &current.view.policy_id) {
            (Some(old), Some(current)) => old == current,
            (None, None) => old.scene_prompt.is_none() && current.scene_prompt.is_none(),
            _ => false,
        }
        && (old.request.kind != Kind::Backfill
            || old
                .request
                .dates()
                .is_ok_and(|dates| current.request.dates() == Ok(dates)));
    let mut versions = Vec::new();
    for service in &services {
        let src = authorized.get(*service)?;
        let prior = old.config.sources.iter().find(|s| s.path == src.path)?;
        let sha = old.view.source_heads.get(&src.path)?;
        let coverage = old
            .coverage
            .iter()
            .find(|row| row.path == src.path && row.sha == *sha)?;
        if prior.branch.is_empty()
            || !valid_sha(sha)
            || !(coverage.status == "verified"
                || (coverage.status == "maintenance" && finding.impact == "maintenance"))
        {
            return None;
        }
        let base = old.research.bases.get(&src.path);
        same_version &= src.branch == prior.branch
            && src.sha == *sha
            && (old.request.kind != Kind::Incremental
                || (base.is_some_and(|sha| valid_sha(sha)) && base == src.base.as_ref()));
        versions.push(json!({"service":service,"branch":prior.branch,"sha":sha,"base":base}));
    }
    let key = json!([finding.topic.trim(), services]);
    Some(Candidate {
        id: format!("{:x}", Sha256::digest(key.to_string().as_bytes())),
        run: old,
        finding,
        versions,
        same_version,
    })
}

fn candidates<'a>(project: &'a Project, current: &Run, brief: &SceneBrief) -> Vec<Candidate<'a>> {
    if !same_target(&project.config, &current.config)
        || engine_workspace(&current.config) != brief.workspace
    {
        return Vec::new();
    }
    let authorized = brief
        .sources
        .iter()
        .filter(|src| {
            [&project.config, &current.config].iter().all(|config| {
                config
                    .sources
                    .iter()
                    .any(|s| s.path == src.path && s.branch == src.branch)
            })
        })
        .map(|src| (model::source_key(brief, src), src))
        .collect::<HashMap<_, _>>();
    let mut entries = Vec::new();
    for old in &project.runs {
        if old.view.status != Status::Completed
            || old.view.id == current.view.id
            || !same_target(&old.config, &current.config)
        {
            continue;
        }
        entries.extend(
            old.research
                .findings
                .iter()
                .filter_map(|f| candidate(old, f, current, &authorized)),
        );
    }
    // Runs are stored newest first. A matching version wins over a newer lead.
    entries.sort_by_key(|entry| !entry.same_version);
    let mut seen = HashSet::new();
    entries.retain(|entry| seen.insert(entry.id.clone()));
    entries
}

fn knowledge_page(
    entries: &[Candidate<'_>],
    offset: usize,
    mut verify: impl FnMut(&Finding) -> Result<bool, String>,
) -> Result<(Value, Vec<String>), String> {
    let start = offset.min(entries.len());
    let end = (start + 10).min(entries.len());
    let mut hits = Vec::new();
    let mut items = Vec::new();
    for entry in &entries[start..end] {
        let f = entry.finding;
        let old = entry.run;
        let reusable = entry.same_version && (f.impact == "maintenance" || verify(f)?);
        let mut item = json!({
            "runId":old.view.id, "kind":old.request.kind, "startDate":old.request.start_date,
            "endDate":old.request.end_date,"versions":entry.versions, "reusable":reusable,
            "topic":f.topic,"services":f.services,"documents":f.documents,
        });
        if reusable {
            item["impact"] = json!(f.impact);
            item["conclusion"] = json!(f.conclusion);
            if f.impact == "business" {
                item["evidence"] = json!(f.evidence);
            }
            hits.push(entry.id.clone());
        } else {
            item["instruction"] = json!("仅作线索，须按本轮版本和范围重新核实");
        }
        items.push(item);
    }
    Ok((
        json!({"items":items,"next":(end<entries.len()).then_some(end)}),
        hits,
    ))
}

impl Host {
    pub(super) fn knowledge(
        &self,
        project: &Project,
        run: &Run,
        offset: usize,
    ) -> Result<Value, String> {
        let entries = candidates(project, run, &self.brief);
        // Only materialize history for business citations on the requested page.
        // Both history and per-service file checks happen outside the DB lock.
        let resolved = std::cell::OnceCell::new();
        let (page, hits) = knowledge_page(&entries, offset, |finding| {
            self.check()?;
            let brief = resolved
                .get_or_init(|| self.queries.materialize())
                .as_ref()
                .map_err(Clone::clone)?;
            Ok(scene::finding_verified(brief, finding))
        })?;
        self.check()?;
        if hits
            .iter()
            .any(|id| !run.research.knowledge_ids.contains(id))
        {
            self.edit(|r| {
                record_hits(r, hits);
                Ok(())
            })?;
        }
        Ok(page)
    }
}

fn record_hits(run: &mut Run, hits: Vec<String>) {
    run.research.knowledge_ids.extend(hits);
    run.view.execution.knowledge_hits = run.research.knowledge_ids.len();
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::fixture_config;
    use super::*;

    fn fixture() -> (Project, Run, SceneBrief) {
        let mut config = fixture_config("prod");
        let src = SceneSource {
            path: "prod/orders".into(),
            branch: "main".into(),
            sha: "a".repeat(40),
            base: Some("b".repeat(40)),
            ..Default::default()
        };
        config.sources.push(Source {
            path: src.path.clone(),
            branch: src.branch.clone(),
        });
        let brief = SceneBrief {
            kind: "incremental".into(),
            workspace: "prod".into(),
            sources: vec![src.clone()],
            ..Default::default()
        };
        let current = new_run(
            config.clone(),
            Request {
                kind: Kind::Incremental,
                baseline_mode: BaselineMode::Atlas,
                start_date: None,
                end_date: None,
            },
        );
        let mut old = new_run(config.clone(), current.request.clone());
        initialize(&mut old, &brief);
        old.view.status = Status::Completed;
        old.view
            .source_heads
            .insert(src.path.clone(), src.sha.clone());
        old.coverage.push(
            serde_json::from_value(
                json!({"path":src.path,"sha":src.sha,"status":"verified","evidence":"ok"}),
            )
            .unwrap(),
        );
        old.research.findings.push(Finding {
            topic: "订单".into(),
            impact: "business".into(),
            conclusion: "原结论".into(),
            services: vec!["orders".into()],
            evidence: vec![format!("orders/order.rs@{}:L1", src.sha)],
            ..Default::default()
        });
        release_evidence(&mut old);
        let mut project = Project::new(config);
        project.runs.push(old);
        (project, current, brief)
    }

    #[test]
    fn knowledge_requires_completed_verified_and_authorized_sources() {
        let (mut project, current, brief) = fixture();
        let original = project.runs.remove(0);
        let invalid = |edit: fn(&mut Run)| {
            let mut old = original.clone();
            edit(&mut old);
            old
        };
        project.runs = vec![
            invalid(|r| r.view.status = Status::Failed),
            invalid(|r| r.config.id = "other".into()),
            invalid(|r| r.config.workspace_path = "other".into()),
            invalid(|r| r.config.doc_dir = "other".into()),
            invalid(|r| r.config.repo_path = "other".into()),
            invalid(|r| r.coverage[0].status = "pending".into()),
            invalid(|r| r.coverage[0].sha = "c".repeat(40)),
            invalid(|r| r.research.findings[0].impact = "note".into()),
            invalid(|r| r.research.findings[0].impact = "pending".into()),
            invalid(|r| r.research.findings[0].services.push("billing".into())),
        ];
        assert!(candidates(&project, &current, &brief).is_empty());
        project.runs.push(original);
        assert_eq!(candidates(&project, &current, &brief).len(), 1);
        project.config.sources.clear();
        assert!(candidates(&project, &current, &brief).is_empty());
    }

    #[test]
    fn maintenance_reuses_the_rationale_without_unverified_citations() {
        let (mut project, current, brief) = fixture();
        let old = &mut project.runs[0];
        old.coverage[0].status = "maintenance".into();
        old.research.findings[0].impact = "maintenance".into();
        old.research.findings[0].documents.push("order.md".into());
        assert!(references(old).is_empty());
        let rows = candidates(&project, &current, &brief);
        let (page, hits) = knowledge_page(&rows, 0, |_| unreachable!()).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(page["items"][0]["conclusion"], "原结论");
        assert!(page["items"][0].get("evidence").is_none());
    }

    #[test]
    fn changed_versions_or_unverified_citations_only_return_leads() {
        let (mut project, mut current, mut brief) = fixture();
        let lead = |project: &Project, current: &Run, brief: &SceneBrief, same: bool| {
            let rows = candidates(project, current, brief);
            assert_eq!(rows[0].same_version, same);
            let (page, hits) = knowledge_page(&rows, 0, |_| {
                assert!(same);
                Ok(false)
            })
            .unwrap();
            assert!(hits.is_empty());
            let item = &page["items"][0];
            assert_eq!(item["reusable"], false);
            assert!(item.get("conclusion").is_none() && item.get("evidence").is_none());
        };
        lead(&project, &current, &brief, true);
        brief.sources[0].sha = "c".repeat(40);
        lead(&project, &current, &brief, false);
        brief.sources[0].sha = "a".repeat(40);
        project.runs[0].config.sources[0].branch = "dev".into();
        lead(&project, &current, &brief, false);
        project.runs[0].config.sources[0].branch = "main".into();
        brief.sources[0].base = Some("c".repeat(40));
        lead(&project, &current, &brief, false);
        project.runs[0].research.bases.clear();
        brief.sources[0].base = None;
        lead(&project, &current, &brief, false);
        current.request.kind = Kind::Backfill;
        current.request.start_date = Some("2026-10-01".into());
        current.request.end_date = Some("2026-10-10".into());
        project.runs[0].request = current.request.clone();
        lead(&project, &current, &brief, true);
        current.request.end_date = Some("2026-10-11".into());
        lead(&project, &current, &brief, false);
    }

    #[test]
    fn matching_source_does_not_reuse_a_different_scene_or_equal_legacy_policy() {
        let (mut project, mut current, brief) = fixture();
        let cfg = current.config.clone();
        current.capture_policy(&cfg, None);
        assert!(!candidates(&project, &current, &brief)[0].same_version);
        project.runs[0].capture_policy(&cfg, None);
        assert!(candidates(&project, &current, &brief)[0].same_version);
        let mut edited = cfg.clone();
        edited
            .scene_prompts
            .insert("incremental".into(), "项目新规则".into());
        current.capture_policy(&edited, None);
        assert!(!candidates(&project, &current, &brief)[0].same_version);
        current.request.kind = Kind::Baseline;
        project.runs[0].request.kind = Kind::Baseline;
        current.request.baseline_mode = BaselineMode::Exhaustive;
        current.view.policy_id = project.runs[0].view.policy_id.clone();
        assert!(!candidates(&project, &current, &brief)[0].same_version);
    }

    #[test]
    fn only_retrieved_reusable_items_count_once_across_pages_and_retries() {
        let (mut project, mut current, brief) = fixture();
        initialize(&mut current, &brief);
        let mut older_version = project.runs[0].clone();
        older_version.config.sources[0].branch = "dev".into();
        project.runs.insert(0, older_version);
        let template = project.runs[1].research.findings[0].clone();
        for n in 1..11 {
            project.runs[1].research.findings.push(Finding {
                topic: n.to_string(),
                ..template.clone()
            });
        }
        let rows = candidates(&project, &current, &brief);
        assert_eq!(rows.len(), 11);
        let mut checked = 0;
        let (page, hits) = knowledge_page(&rows, 0, |_| {
            checked += 1;
            Ok(true)
        })
        .unwrap();
        assert_eq!(checked, 10);
        assert_eq!(page["next"], 10);
        assert_eq!(page["items"][0]["conclusion"], "原结论");
        record_hits(&mut current, hits.clone());
        initialize(&mut current, &brief);
        record_hits(&mut current, hits);
        assert_eq!(current.view.execution.knowledge_hits, 10);
        let (page, hits) = knowledge_page(&rows, 10, |_| Ok(true)).unwrap();
        assert!(page["next"].is_null());
        record_hits(&mut current, hits);
        assert_eq!(current.view.execution.knowledge_hits, 11);
    }
}
