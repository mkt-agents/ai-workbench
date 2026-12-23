//! Run-local, pinned project context shared by the writer, reviewers and readers.
use super::*;
use serde_json::{json, Value};
use std::sync::OnceLock;

pub(super) fn tools() -> Vec<Value> {
    let tool = |name: &str, description: &str, mut props: Value, required: &[&str]| {
        if name != "project_overview" {
            props["offset"] =
                json!({"type":"integer","minimum":0,"description":"从 0 或上页 next 开始"});
            props["limit"] = json!({"type":"integer","minimum":1,"maximum":100});
        }
        json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":props,"required":required},"annotations":{"readOnlyHint":true}})
    };
    let service =
        json!({"type":"string","description":"list_services 中的 service（仓库相对工作区的路径）"});
    let file = json!({"service":service, "path":{"type":"string","description":"仓内文件路径"},"sha":{"type":"string","description":"可选，完整的本轮提交 SHA"}});
    vec![
        tool(
            "project_overview",
            "查询项目、任务、日期、文档目录和来源数量。",
            json!({}),
            &[],
        ),
        tool(
            "list_services",
            "列出来源服务、分支、本轮固定版本和增量起点。",
            json!({}),
            &[],
        ),
        tool(
            "list_changes",
            "查看服务变更概况。指定 service 分页列出本轮变更路径（基线列出源码路径）。",
            json!({"service":service}),
            &[],
        ),
        tool(
            "service_history",
            "按任务范围查询提交 SHA、提交日期和标题。基线查询固定版本的可达历史。",
            json!({"service":service}),
            &["service"],
        ),
        tool("service_diff", "分页查看文件差异。指定 sha 比较其第一父提交；省略时比较增量两端，回填请指定区间内提交。", file.clone(), &["service","path"]),
        tool("service_file", "读取带行号源码，默认固定版本，可指定本轮提交或增量起点。引用格式为工作区相对路径@完整SHA:L起始-L结束。", file, &["service","path"]),
    ]
}

#[derive(Default)]
struct SourceCache {
    commits: OnceLock<Result<Vec<String>, String>>,
    files: OnceLock<Result<git::Evidence, String>>,
    history: Mutex<HashMap<(usize, usize), Value>>,
}

pub(super) struct Queries {
    brief: SceneBrief,
    name: String,
    native_git: bool,
    custom_index: bool,
    doc_repo: String,
    pub(super) doc_dir: String,
    sources: Vec<SourceCache>,
    texts: Mutex<std::collections::VecDeque<(String, Arc<String>)>>,
}

impl Queries {
    pub(super) fn new(brief: &SceneBrief, cfg: &ProjectConfig) -> Self {
        Self {
            brief: brief.clone(),
            name: cfg.name.clone(),
            native_git: cfg.git_tools,
            custom_index: cfg.system_prompt.contains("{files}")
                || cfg.system_prompt.contains("{file_count}"),
            doc_repo: cfg.repo_path.clone(),
            doc_dir: cfg.doc_dir.clone(),
            sources: brief
                .sources
                .iter()
                .map(|_| SourceCache::default())
                .collect(),
            texts: Mutex::default(),
        }
    }

    fn snapshot(&self, index: usize) -> SourceSnapshot {
        let src = &self.brief.sources[index];
        SourceSnapshot {
            path: src.path.clone(),
            sha: src.sha.clone(),
            branch: src.branch.clone(),
        }
    }

    fn commits(&self, index: usize) -> Result<&[String], String> {
        let src = &self.brief.sources[index];
        if !src.commits.is_empty() {
            return Ok(&src.commits);
        }
        self.sources[index]
            .commits
            .get_or_init(|| {
                let snapshot = self.snapshot(index);
                match self.brief.kind.as_str() {
                    "backfill" => {
                        let (start, end) = self
                            .brief
                            .date
                            .split_once(" ~ ")
                            .ok_or("缺少回填日期范围")?;
                        let (start, end) = git::date_range(start, end)?;
                        git::backfill_commits(&snapshot, start, end)
                    }
                    "incremental"
                        if self.brief.regen_start.is_some() && self.brief.regen_end.is_some() =>
                    {
                        let start = self.brief.regen_start.as_deref().unwrap_or_default();
                        let end = self.brief.regen_end.as_deref().unwrap_or_default();
                        let (start, end) = git::date_range(start, end)?;
                        git::backfill_commits(&snapshot, start, end)
                    }
                    "incremental" if src.base.is_none() && self.brief.lookback_days.is_some() => {
                        let days = self.brief.lookback_days.unwrap_or(7);
                        git::lookback_commits(&snapshot, days, chrono::Local::now().date_naive())
                    }
                    "incremental" if src.base.as_ref().is_none_or(|base| base == &src.sha) => {
                        Ok(vec![])
                    }
                    _ => git::scene_commits(&snapshot, src.base.as_deref()),
                }
            })
            .as_deref()
            .map_err(Clone::clone)
    }

    pub(super) fn has_backfill_commits(&self, stop: &AtomicBool) -> Result<bool, String> {
        for index in 0..self.brief.sources.len() {
            if stop.load(Ordering::Acquire) {
                return Err("任务已取消".into());
            }
            if !self.commits(index)?.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn files(&self, index: usize) -> Result<&git::Evidence, String> {
        self.sources[index]
            .files
            .get_or_init(|| {
                let src = &self.brief.sources[index];
                let docs = (src.path == self.doc_repo).then_some(self.doc_dir.as_str());
                if self.brief.kind.starts_with("baseline") {
                    git::baseline(&self.snapshot(index), docs)
                } else {
                    git::changes(&src.path, self.commits(index)?.to_vec(), docs)
                }
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Coverage needs in-range SHAs even if the agent chose native Git tools.
    pub(super) fn materialize(&self) -> Result<SceneBrief, String> {
        let mut brief = self.brief.clone();
        if !brief.kind.starts_with("baseline") {
            for (index, src) in brief.sources.iter_mut().enumerate() {
                src.commits = self.commits(index)?.to_vec();
                if self.custom_index {
                    src.change_files = self.files(index)?.files.clone();
                    src.change_kind = model::classify_change_kind(&src.change_files);
                }
            }
        }
        Ok(brief)
    }

    fn list(&self, changes: bool, page: Page) -> Result<Value, String> {
        let total = self.brief.sources.len();
        let mut items = Vec::new();
        for index in page.range(total) {
            let src = &self.brief.sources[index];
            let key = model::source_key(&self.brief, src);
            items.push(if changes {
                if self.brief.kind.starts_with("baseline") {
                    json!({"service":key,"scope":"baseline"})
                } else {
                    let count = self.commits(index)?.len();
                    json!({"service":key,"changed":count>0,"commits":count})
                }
            } else {
                json!({"service":key, "name":crate::reverse_doc_domain::source_leaf(&src.path),"branch":src.branch,"sha":src.sha,"base":src.base})
            });
        }
        Ok(page.result(total, items))
    }

    pub(super) fn call(&self, name: &str, args: &Value) -> Result<Value, String> {
        let page = Page::new(args);
        let key = args["service"].as_str().unwrap_or_default();
        match name {
            "project_overview" => {
                return Ok(
                    json!({"project":self.name,"task":self.brief.kind,"date":self.brief.date,"docDir":self.brief.doc_dir,"services":self.brief.sources.len(),"nativeGit":self.native_git,"pinnedEvidence":true}),
                )
            }
            "list_services" => return self.list(false, page),
            "list_changes" if key.is_empty() => return self.list(true, page),
            _ => (),
        }
        let index = self
            .brief
            .sources
            .iter()
            .position(|s| model::source_key(&self.brief, s) == key)
            .ok_or("请选择 list_services 中的 service")?;
        let src = &self.brief.sources[index];
        match name {
            "list_changes" => {
                let files = self.files(index)?;
                let mut result = page.result(
                    files.files.len(),
                    &files.files[page.range(files.files.len())],
                );
                result["skipped"] = json!(files.skipped);
                result["commits"] = json!(files.commits.len());
                Ok(result)
            }
            "service_history" => {
                let ids = self.commits(index)?;
                let range = page.range(ids.len());
                let mut cache = self.sources[index]
                    .history
                    .lock()
                    .map_err(|_| "提交缓存不可用")?;
                let slot = (range.start, range.end);
                if let Some(hit) = cache.get(&slot) {
                    return Ok(hit.clone());
                }
                let result = page.result(ids.len(), git::history_page(&src.path, &ids[range])?);
                if cache.len() >= 16 {
                    cache.clear();
                }
                cache.insert(slot, result.clone());
                Ok(result)
            }
            "service_file" | "service_diff" => self.text(index, name, args, page),
            _ => Err("未知项目工具".into()),
        }
    }

    fn text(&self, index: usize, name: &str, args: &Value, page: Page) -> Result<Value, String> {
        let src = &self.brief.sources[index];
        let path = args["path"]
            .as_str()
            .filter(|path| model::relative_path(path))
            .ok_or("需要仓内相对文件路径")?;
        let revision = args["sha"].as_str();
        let sha = revision.unwrap_or(&src.sha);
        let diff = name == "service_diff";
        if diff && self.brief.kind == "backfill" && revision.is_none() {
            return Err("日期回填请指定 service_history 中的提交 SHA".into());
        }
        let readable = !diff && (sha == src.sha || src.base.as_deref() == Some(sha));
        if !readable
            && !(diff && revision.is_none())
            && !self.commits(index)?.iter().any(|id| id == sha)
        {
            return Err("版本超出本次任务范围".into());
        }
        let before = if revision.is_none() {
            src.base.as_deref()
        } else {
            None
        };
        let cache_key = format!("{index}:{name}:{sha}:{before:?}:{path}");
        let cached = self
            .texts
            .lock()
            .map_err(|_| "文件缓存不可用")?
            .iter()
            .find(|(key, _)| key == &cache_key)
            .map(|(_, text)| Arc::clone(text));
        let text = if let Some(text) = cached {
            text
        } else {
            let text = Arc::new(if diff {
                git::scene_diff(&src.path, before, sha, path)?
            } else {
                git::scene_text(&src.path, sha, path)?
            });
            let mut cache = self.texts.lock().map_err(|_| "文件缓存不可用")?;
            if cache.len() >= 4 {
                cache.pop_front();
            }
            cache.push_back((cache_key, Arc::clone(&text)));
            text
        };
        let lines = text
            .lines()
            .enumerate()
            .skip(page.offset)
            .take(page.limit)
            .map(|(n, line)| format!("{}: {}", n + 1, line.chars().take(2000).collect::<String>()))
            .collect::<Vec<_>>();
        let mut result = page.result(text.lines().count(), lines);
        let service = model::source_key(&self.brief, src);
        result["path"] = json!(if service == "." {
            path.to_owned()
        } else {
            format!("{service}/{path}")
        });
        result["sha"] = json!(sha);
        Ok(result)
    }
}

struct Page {
    offset: usize,
    limit: usize,
}
impl Page {
    fn new(args: &Value) -> Self {
        Self {
            offset: args["offset"].as_u64().unwrap_or(0) as usize,
            limit: args["limit"].as_u64().unwrap_or(30).clamp(1, 100) as usize,
        }
    }
    fn range(&self, total: usize) -> std::ops::Range<usize> {
        self.offset.min(total)..self.offset.saturating_add(self.limit).min(total)
    }
    fn result(&self, total: usize, items: impl Serialize) -> Value {
        let end = self.range(total).end;
        json!({"total":total,"next":(end<total).then_some(end),"items":items})
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture_config;
    use super::*;

    #[test]
    fn backfill_precheck_reuses_fixed_history_without_loading_files() {
        let dir = std::env::temp_dir().join(format!("rd history {}", rand::random::<u64>()));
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
        git(&["init"]);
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
        };
        commit(2020);
        let sha = git(&["rev-parse", "HEAD"]);
        commit(2021);
        let workspace = dir.to_string_lossy().into_owned();
        let cfg = fixture_config(&workspace);
        let mut brief = SceneBrief {
            kind: "backfill".into(),
            date: "2021-06-09 ~ 2021-06-11".into(),
            workspace: workspace.clone(),
            sources: vec![SceneSource {
                path: workspace,
                sha: sha.clone(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let stop = AtomicBool::new(false);
        let empty = Queries::new(&brief, &cfg);
        assert!(!empty.has_backfill_commits(&stop).unwrap());
        assert!(empty.sources[0].commits.get().is_some());
        assert!(empty.sources[0].files.get().is_none());

        brief.date = "2020-06-09 ~ 2020-06-11".into();
        let queries = Queries::new(&brief, &cfg);
        assert!(queries.has_backfill_commits(&stop).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(queries.materialize().unwrap().sources[0].commits, vec![sha]);
        assert!(queries.sources[0].files.get().is_none());
    }

    #[test]
    fn workspace_pages_are_lazy_and_same_named_services_use_relative_keys() {
        let mut cfg = fixture_config("prod");
        cfg.git_tools = true;
        let mut brief = SceneBrief {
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
            brief.kind = kind.into();
            let queries = Queries::new(&brief, &cfg);
            let page = queries.call("list_services", &json!({"limit":10})).unwrap();
            assert_eq!(page["items"][0]["service"], "0/api");
            assert_eq!(page["next"], 10);
            assert_eq!(page["total"], 28);
            let page = queries
                .call("list_services", &json!({"offset":27}))
                .unwrap();
            assert_eq!(page["items"][0]["service"], "27/api");
            assert!(page["next"].is_null());
            assert!(queries
                .call("service_history", &json!({"service":"api"}))
                .is_err());
            assert!(queries
                .call(
                    "service_file",
                    &json!({"service":"0/api","path":"../outside"})
                )
                .is_err());
            assert!(queries
                .sources
                .iter()
                .all(|s| s.commits.get().is_none() && s.files.get().is_none()));
        }
    }

    #[test]
    fn pinned_evidence_is_available_when_native_git_is_off() {
        let dir = std::env::temp_dir().join(format!("rd pinned {}", rand::random::<u64>()));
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
        let file = dir.join("orders.ts");
        git(&["init", "-b", "main"]);
        let commit = |value: u32| {
            std::fs::write(&file, format!("export const minimumItems = {value};\n")).unwrap();
            git(&["add", "orders.ts"]);
            git(&[
                "-c",
                "user.name=Doc",
                "-c",
                "user.email=doc@example.test",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "fixture",
            ]);
            git(&["rev-parse", "HEAD"])
        };
        let base = commit(1);
        let pinned = commit(2);
        let later = commit(3);
        std::fs::write(&file, "export const minimumItems = 4;\n").unwrap();
        let workspace = dir.to_string_lossy().into_owned();
        let mut config = fixture_config(&workspace);
        config.git_tools = false;
        let brief = SceneBrief {
            kind: "incremental".into(),
            sources: vec![SceneSource {
                path: workspace.clone(),
                branch: "main".into(),
                sha: pinned.clone(),
                base: Some(base.clone()),
                ..Default::default()
            }],
            workspace,
            ..Default::default()
        };
        let queries = Queries::new(&brief, &config);
        assert_eq!(tools().len(), 6);
        assert_eq!(
            queries.call("project_overview", &json!({})).unwrap()["nativeGit"],
            false
        );
        let read = |name: &str, sha: Option<&str>| {
            let mut args = json!({"service":".","path":"orders.ts"});
            if let Some(sha) = sha {
                args["sha"] = json!(sha);
            }
            queries.call(name, &args)
        };
        let result = read("service_file", None).unwrap();
        assert_eq!(result["sha"], pinned);
        assert_eq!(result["items"][0], "1: export const minimumItems = 2;");
        assert_eq!(
            read("service_file", Some(&base)).unwrap()["items"][0],
            "1: export const minimumItems = 1;"
        );
        assert!(read("service_file", Some(&later)).is_err());
        assert!(read("service_diff", Some(&later)).is_err());
        let diff = read("service_diff", None).unwrap().to_string();
        assert!(
            diff.contains("-export const minimumItems = 1;")
                && diff.contains("+export const minimumItems = 2;")
        );
        assert!(!diff.contains("minimumItems = 3;") && !diff.contains("minimumItems = 4;"));
        assert_eq!(
            queries
                .call("service_history", &json!({"service":"."}))
                .unwrap()["total"],
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn incremental_at_head_reuses_restored_backfill_dates() {
        let dir = std::env::temp_dir().join(format!("rd regen {}", rand::random::<u64>()));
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
        let older = commit(2020);
        let recent = commit(2021);
        let workspace = dir.to_string_lossy().into_owned();
        let cfg = fixture_config(&workspace);
        let brief = SceneBrief {
            kind: "incremental".into(),
            workspace: workspace.clone(),
            sources: vec![SceneSource {
                path: workspace,
                branch: "main".into(),
                sha: recent.clone(),
                base: Some(recent.clone()),
                ..Default::default()
            }],
            regen_start: Some("2021-06-09".into()),
            regen_end: Some("2021-06-11".into()),
            has_work: true,
            ..Default::default()
        };
        let queries = Queries::new(&brief, &cfg);
        let stop = AtomicBool::new(false);
        assert!(queries.has_backfill_commits(&stop).unwrap());
        assert_eq!(
            queries.materialize().unwrap().sources[0].commits,
            vec![recent]
        );
        assert_ne!(older, queries.brief.sources[0].sha);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
