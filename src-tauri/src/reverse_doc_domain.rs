//! Business-domain inference for multi-repo (microservice) workspaces.
//! One workspace = one product; repos are services, docs group by domain not repo name.

use std::collections::BTreeMap;

use crate::reverse_doc_git::{self, SourceSnapshot};
use crate::reverse_doc_model::{Batch, BatchMember};

const SEEDS_PER_REPO: usize = 28;
const SEEDS_PER_DOMAIN: usize = 90;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DomainId {
    pub key: String,
    pub label: String,
}

/// Infer a stable domain key/label from a microservice directory name.
pub(crate) fn domain_from_repo_path(path: &str) -> DomainId {
    let leaf = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .trim();
    domain_from_repo_name(leaf)
}

fn strip_known_prefix<'a>(name: &'a str) -> &'a str {
    for prefix in ["pmys.saas.", "pmys.", "saas."] {
        if let Some(rest) = name.strip_prefix(prefix) {
            return rest;
        }
    }
    name
}

fn strip_known_suffix<'a>(name: &'a str) -> &'a str {
    for suffix in [
        ".parent.pom",
        ".pom",
        ".service",
        ".sdk",
        ".ui",
        ".web",
        ".api",
        ".server",
        ".client",
    ] {
        if let Some(rest) = name.strip_suffix(suffix) {
            return rest;
        }
    }
    name
}

pub(crate) fn domain_from_repo_name(name: &str) -> DomainId {
    let lower = name.to_ascii_lowercase();
    let stripped = strip_known_prefix(&lower);
    let key = if stripped == "parent.pom"
        || stripped == "parent"
        || stripped.ends_with(".parent.pom")
        || strip_known_suffix(stripped) == "parent"
    {
        "platform".to_owned()
    } else {
        let core = strip_known_suffix(stripped);
        if core.is_empty() {
            "platform".to_owned()
        } else if core == "common" || core.starts_with("common.") {
            "common".to_owned()
        } else {
            // Keep the first meaningful segment: account.xxx → account
            core.split('.').next().unwrap_or(core).to_owned()
        }
    };
    DomainId {
        label: domain_label(&key),
        key,
    }
}

fn domain_label(key: &str) -> String {
    match key {
        "platform" => "平台公共".into(),
        "common" => "公共能力".into(),
        "account" => "账户".into(),
        "customer" => "客户".into(),
        "match" | "carriermatch" => "撮合".into(),
        "search" | "index" | "extractor" => "检索".into(),
        "innerapi" => "对内接口".into(),
        "synccenter" | "sync" => "同步中心".into(),
        "txmsg" => "消息".into(),
        "tencent" | "nlp" => "腾讯能力".into(),
        "report" => "报表".into(),
        "aio" | "backend" | "static" => "前端界面".into(),
        other => other.to_owned(),
    }
}

/// Relative path safe for a business-domain documentation folder.
pub(crate) fn domain_doc_dir(doc_dir: &str, label: &str) -> String {
    let safe: String = label
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c => c,
        })
        .collect();
    format!("{doc_dir}/{safe}")
}

fn seed_score(path: &str) -> i32 {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let lower = path.to_ascii_lowercase();
    let file = name.to_ascii_lowercase();
    let mut score = 0_i32;
    if file == "readme.md" || file == "readme" {
        score += 120;
    }
    if file == "pom.xml" || file == "package.json" || file == "cargo.toml" {
        score += 110;
    }
    if file.contains("application")
        && (file.ends_with(".yml") || file.ends_with(".yaml") || file.ends_with(".properties"))
    {
        score += 100;
    }
    if file.ends_with("application.java")
        || file.ends_with("bootstrap.java")
        || file.contains("springbootapplication")
    {
        score += 130;
    }
    if file.ends_with("controller.java") || lower.contains("/controller/") {
        score += 90;
    }
    if file.ends_with("api.java") || lower.contains("/api/") {
        score += 70;
    }
    if file.ends_with("service.java") || file.ends_with("serviceimpl.java") {
        score += 60;
    }
    if file.ends_with("facade.java") || file.ends_with("client.java") {
        score += 55;
    }
    if lower.contains("/resources/") {
        score += 20;
    }
    if lower.contains("/test/") || lower.contains("/tests/") {
        score -= 80;
    }
    score
}

/// Pick representative seed paths from a full file list (already eligible).
pub(crate) fn select_seeds(files: &[String], limit: usize) -> Vec<String> {
    if limit == 0 || files.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<(i32, &String)> =
        files.iter().map(|path| (seed_score(path), path)).collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    let mut out = Vec::new();
    let mut seen_dirs = 0_usize;
    for (score, path) in ranked {
        if out.len() >= limit {
            break;
        }
        // Keep some diversity across top-level modules even when scores cluster.
        let top = path.split_once('/').map(|(a, _)| a).unwrap_or("");
        if score < 40 && seen_dirs > 8 && out.len() > limit / 2 {
            continue;
        }
        if !top.is_empty() {
            seen_dirs += 1;
        }
        out.push((*path).clone());
    }
    if out.is_empty() {
        files.iter().take(limit).cloned().collect()
    } else {
        out
    }
}

pub(crate) struct DomainBatchPlan {
    pub batches: Vec<Batch>,
    /// Eligible files not sent to the model (atlas host skips).
    pub host_skipped: usize,
    /// All eligible source files across members (for progress denominator).
    #[allow(dead_code)]
    pub total_eligible: usize,
}

struct DomainBucket {
    id: DomainId,
    members: Vec<(SourceSnapshot, Vec<String>, Vec<String>)>, // snapshot, all files, commits
}

/// Build one atlas batch per business domain from per-repo baselines.
pub(crate) fn plan_atlas_batches(
    repos: Vec<(SourceSnapshot, Vec<String>, Vec<String>)>,
    date: &str,
) -> DomainBatchPlan {
    let mut total_eligible = 0_usize;
    let mut by_domain: BTreeMap<String, DomainBucket> = BTreeMap::new();
    for (snapshot, files, commits) in repos {
        total_eligible += files.len();
        let id = domain_from_repo_path(&snapshot.path);
        let entry = by_domain
            .entry(id.key.clone())
            .or_insert_with(|| DomainBucket {
                id: id.clone(),
                members: Vec::new(),
            });
        entry.members.push((snapshot, files, commits));
    }

    let mut batches = Vec::new();
    let mut host_skipped = 0_usize;
    for (_, bucket) in by_domain {
        let repo_count = bucket.members.len().max(1);
        let per_repo = (SEEDS_PER_DOMAIN / repo_count).clamp(8, SEEDS_PER_REPO);
        let mut members = Vec::new();
        let mut all_commits = Vec::new();
        let mut host_skips = Vec::new();
        for (snapshot, files, commits) in &bucket.members {
            let seeds = select_seeds(files, per_repo);
            let seed_set: std::collections::HashSet<&str> =
                seeds.iter().map(String::as_str).collect();
            for path in files {
                if !seed_set.contains(path.as_str()) {
                    host_skipped += 1;
                    let leaf = source_leaf(&snapshot.path);
                    host_skips.push(format!("`{leaf}/{path}` → `跳过：概览基线未深读`"));
                }
            }
            all_commits.extend(commits.iter().cloned());
            members.push(BatchMember {
                source: snapshot.clone(),
                files: seeds,
                base: None,
            });
        }
        // Cap domain-wide seeds if still oversized.
        let mut kept = 0_usize;
        for member in &mut members {
            let leaf = source_leaf(&member.source.path).to_owned();
            if kept >= SEEDS_PER_DOMAIN {
                host_skipped += member.files.len();
                for path in member.files.drain(..) {
                    host_skips.push(format!("`{leaf}/{path}` → `跳过：概览基线未深读`"));
                }
                continue;
            }
            if kept + member.files.len() > SEEDS_PER_DOMAIN {
                let keep = SEEDS_PER_DOMAIN - kept;
                let dropped: Vec<_> = member.files.drain(keep..).collect();
                host_skipped += dropped.len();
                for path in dropped {
                    host_skips.push(format!("`{leaf}/{path}` → `跳过：概览基线未深读`"));
                }
            }
            kept += member.files.len();
        }
        members.retain(|member| !member.files.is_empty());
        if members.is_empty() {
            continue;
        }
        let primary = members[0].source.clone();
        let flat_files: Vec<String> = members
            .iter()
            .flat_map(|member| {
                let leaf = source_leaf(&member.source.path);
                member
                    .files
                    .iter()
                    .map(move |path| format!("{leaf}/{path}"))
                    .collect::<Vec<_>>()
            })
            .collect();
        batches.push(Batch {
            source: primary,
            files: flat_files,
            commits: {
                let mut commits = all_commits;
                commits.sort();
                commits.dedup();
                commits
            },
            base: None,
            date: date.into(),
            domain_key: Some(bucket.id.key.clone()),
            domain_label: Some(bucket.id.label.clone()),
            members,
            host_skips,
        });
    }
    DomainBatchPlan {
        batches,
        host_skipped,
        total_eligible,
    }
}

/// One source repo's change evidence for incremental / backfill domain packing.
pub(crate) type ChangeRepo = (SourceSnapshot, Vec<String>, Vec<String>, Option<String>);

/// Merge incremental / backfill changes by business domain (no seed sampling).
/// Oversized domains are sliced by file count / byte budget; each slice keeps the same domain_* .
pub(crate) fn plan_change_batches(
    repos: Vec<ChangeRepo>,
    date: &str,
    byte_budget: usize,
    file_cap: usize,
) -> Result<Vec<Batch>, String> {
    if byte_budget == 0 || file_cap == 0 {
        return Err("文档批次文件和字节上限必须大于零".into());
    }
    let mut sized: Vec<(
        SourceSnapshot,
        Vec<(String, Option<usize>)>,
        Vec<String>,
        Option<String>,
    )> = Vec::with_capacity(repos.len());
    for (snapshot, files, commits, base) in repos {
        if files.is_empty() {
            continue;
        }
        let sizes = reverse_doc_git::source_sizes(&snapshot.path, &snapshot.sha)?;
        let previous = base
            .as_deref()
            .filter(|_| files.iter().any(|file| !sizes.contains_key(file)))
            .map(|sha| reverse_doc_git::source_sizes(&snapshot.path, sha))
            .transpose()?;
        let sized_files = files
            .into_iter()
            .map(|file| {
                let size = sizes
                    .get(&file)
                    .copied()
                    .or_else(|| previous.as_ref()?.get(&file).copied());
                (file, size)
            })
            .collect();
        sized.push((snapshot, sized_files, commits, base));
    }
    Ok(plan_change_batches_sized(
        sized,
        date,
        byte_budget,
        file_cap,
    ))
}

/// Pure packing for change batches (sizes already resolved). Used by tests without Git.
pub(crate) fn plan_change_batches_sized(
    repos: Vec<(
        SourceSnapshot,
        Vec<(String, Option<usize>)>,
        Vec<String>,
        Option<String>,
    )>,
    date: &str,
    byte_budget: usize,
    file_cap: usize,
) -> Vec<Batch> {
    struct ChangeBucket {
        id: DomainId,
        members: Vec<(
            SourceSnapshot,
            Vec<(String, Option<usize>)>,
            Vec<String>,
            Option<String>,
        )>,
    }
    let mut by_domain: BTreeMap<String, ChangeBucket> = BTreeMap::new();
    for (snapshot, files, commits, base) in repos {
        if files.is_empty() {
            continue;
        }
        let id = domain_from_repo_path(&snapshot.path);
        let entry = by_domain
            .entry(id.key.clone())
            .or_insert_with(|| ChangeBucket {
                id: id.clone(),
                members: Vec::new(),
            });
        entry.members.push((snapshot, files, commits, base));
    }

    let mut batches = Vec::new();
    for (_, bucket) in by_domain {
        let mut entries: Vec<(usize, String, Option<usize>)> = Vec::new();
        for (idx, (_, files, _, _)) in bucket.members.iter().enumerate() {
            for (path, size) in files {
                entries.push((idx, path.clone(), *size));
            }
        }
        entries.sort_by(|a, b| {
            let leaf_a = source_leaf(&bucket.members[a.0].0.path);
            let leaf_b = source_leaf(&bucket.members[b.0].0.path);
            leaf_a.cmp(leaf_b).then_with(|| a.1.cmp(&b.1))
        });

        let mut domain_commits = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (_, _, commits, _) in &bucket.members {
            for commit in commits {
                if seen.insert(commit.clone()) {
                    domain_commits.push(commit.clone());
                }
            }
        }

        for slice in pack_change_entries(entries, byte_budget, file_cap) {
            let mut files_by_member: BTreeMap<usize, Vec<String>> = BTreeMap::new();
            for (idx, path) in slice {
                files_by_member.entry(idx).or_default().push(path);
            }
            let mut members = Vec::new();
            for (idx, files) in files_by_member {
                let (snapshot, _, _, base) = &bucket.members[idx];
                members.push(BatchMember {
                    source: snapshot.clone(),
                    files,
                    base: base.clone(),
                });
            }
            if members.is_empty() {
                continue;
            }
            let primary = members[0].source.clone();
            let batch_base = members.iter().find_map(|member| member.base.clone());
            let flat_files: Vec<String> = members
                .iter()
                .flat_map(|member| {
                    let leaf = source_leaf(&member.source.path);
                    member
                        .files
                        .iter()
                        .map(move |path| format!("{leaf}/{path}"))
                        .collect::<Vec<_>>()
                })
                .collect();
            batches.push(Batch {
                source: primary,
                files: flat_files,
                commits: domain_commits.clone(),
                base: batch_base,
                date: date.into(),
                domain_key: Some(bucket.id.key.clone()),
                domain_label: Some(bucket.id.label.clone()),
                members,
                host_skips: Vec::new(),
            });
        }
    }
    batches
}

fn pack_change_entries(
    entries: Vec<(usize, String, Option<usize>)>,
    byte_budget: usize,
    file_cap: usize,
) -> Vec<Vec<(usize, String)>> {
    let mut batches = Vec::new();
    let mut current: Vec<(usize, String)> = Vec::new();
    let mut bytes = 0_usize;
    for (idx, path, size) in entries {
        let size = size.unwrap_or(byte_budget.saturating_add(1));
        if size > byte_budget {
            if !current.is_empty() {
                batches.push(std::mem::take(&mut current));
                bytes = 0;
            }
            batches.push(vec![(idx, path)]);
            continue;
        }
        if current.len() >= file_cap || bytes.saturating_add(size) > byte_budget {
            if !current.is_empty() {
                batches.push(std::mem::take(&mut current));
                bytes = 0;
            }
        }
        current.push((idx, path));
        bytes += size;
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

pub(crate) fn source_leaf(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("source")
}

/// Split a ledger path `leaf/rel` back into repo leaf + repo-relative path when possible.
pub(crate) fn split_prefixed_path<'a>(
    prefixed: &'a str,
    leaves: &'a [String],
) -> Option<(&'a str, &'a str)> {
    for leaf in leaves {
        let prefix = format!("{leaf}/");
        if let Some(rest) = prefixed.strip_prefix(prefix.as_str()) {
            return Some((leaf.as_str(), rest));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_sdk_and_service_share_domain() {
        let a = domain_from_repo_name("pmys.saas.account.sdk");
        let b = domain_from_repo_name("pmys.saas.account.service");
        assert_eq!(a.key, "account");
        assert_eq!(b.key, "account");
        assert_eq!(a.label, "账户");
    }

    #[test]
    fn parent_pom_maps_to_platform() {
        let d = domain_from_repo_name("pmys.saas.parent.pom");
        assert_eq!(d.key, "platform");
        assert_eq!(d.label, "平台公共");
    }

    #[test]
    fn select_seeds_prefers_entrypoints() {
        let files = vec![
            "src/main/java/com/demo/Foo.java".into(),
            "src/main/java/com/demo/DemoApplication.java".into(),
            "src/test/java/com/demo/FooTest.java".into(),
            "pom.xml".into(),
            "README.md".into(),
        ];
        let seeds = select_seeds(&files, 3);
        assert!(seeds.iter().any(|p| p.ends_with("DemoApplication.java")));
        assert!(seeds.iter().any(|p| p == "pom.xml" || p == "README.md"));
        assert!(!seeds.iter().any(|p| p.contains("/test/")));
    }

    #[test]
    fn atlas_plan_merges_same_domain_repos() {
        let account_sdk = SourceSnapshot {
            path: r"D:\proj\pmys.saas.account.sdk".into(),
            branch: "release".into(),
            sha: "aaa".into(),
        };
        let account_svc = SourceSnapshot {
            path: r"D:\proj\pmys.saas.account.service".into(),
            branch: "release".into(),
            sha: "bbb".into(),
        };
        let plan = plan_atlas_batches(
            vec![
                (
                    account_sdk,
                    vec![
                        "src/main/java/com/a/Application.java".into(),
                        "src/main/java/com/a/api/A.java".into(),
                        "src/main/java/com/a/misc/X.java".into(),
                    ],
                    Vec::new(),
                ),
                (
                    account_svc,
                    vec![
                        "src/main/java/com/a/Application.java".into(),
                        "src/main/java/com/a/web/AController.java".into(),
                    ],
                    Vec::new(),
                ),
            ],
            "2026-12-04",
        );
        assert_eq!(plan.batches.len(), 1);
        let batch = &plan.batches[0];
        assert_eq!(batch.domain_key.as_deref(), Some("account"));
        assert_eq!(batch.members.len(), 2);
        assert!(plan.total_eligible >= 5);
        assert!(
            plan.host_skipped + batch.members.iter().map(|m| m.files.len()).sum::<usize>()
                == plan.total_eligible
        );
    }

    #[test]
    fn change_plan_merges_same_domain_repos() {
        let account_sdk = SourceSnapshot {
            path: r"D:\proj\pmys.saas.account.sdk".into(),
            branch: "release".into(),
            sha: "aaa".into(),
        };
        let account_svc = SourceSnapshot {
            path: r"D:\proj\pmys.saas.account.service".into(),
            branch: "release".into(),
            sha: "bbb".into(),
        };
        let batches = plan_change_batches_sized(
            vec![
                (
                    account_sdk,
                    vec![
                        ("src/A.java".into(), Some(1_000)),
                        ("src/B.java".into(), Some(1_000)),
                    ],
                    vec!["c1".into()],
                    Some("base-sdk".into()),
                ),
                (
                    account_svc,
                    vec![("src/C.java".into(), Some(1_000))],
                    vec!["c2".into()],
                    Some("base-svc".into()),
                ),
            ],
            "2026-12-04",
            160_000,
            48,
        );
        assert_eq!(batches.len(), 1);
        let batch = &batches[0];
        assert_eq!(batch.domain_key.as_deref(), Some("account"));
        assert_eq!(batch.domain_label.as_deref(), Some("账户"));
        assert_eq!(batch.members.len(), 2);
        assert_eq!(batch.seed_file_count(), 3);
        assert!(batch
            .files
            .iter()
            .any(|p| p.starts_with("pmys.saas.account.sdk/")));
        assert!(batch
            .files
            .iter()
            .any(|p| p.starts_with("pmys.saas.account.service/")));
        assert!(batch.host_skips.is_empty());
        assert_eq!(batch.commits, vec!["c1".to_owned(), "c2".to_owned()]);
        assert!(batch.is_atlas_domain());
    }

    #[test]
    fn change_plan_keeps_different_domains_apart() {
        let account = SourceSnapshot {
            path: r"D:\proj\pmys.saas.account.sdk".into(),
            branch: "release".into(),
            sha: "aaa".into(),
        };
        let customer = SourceSnapshot {
            path: r"D:\proj\pmys.saas.customer.service".into(),
            branch: "release".into(),
            sha: "bbb".into(),
        };
        let batches = plan_change_batches_sized(
            vec![
                (
                    account,
                    vec![("src/A.java".into(), Some(100))],
                    Vec::new(),
                    None,
                ),
                (
                    customer,
                    vec![("src/B.java".into(), Some(100))],
                    Vec::new(),
                    None,
                ),
            ],
            "2026-12-04",
            160_000,
            48,
        );
        assert_eq!(batches.len(), 2);
        let keys: Vec<_> = batches
            .iter()
            .filter_map(|batch| batch.domain_key.as_deref())
            .collect();
        assert_eq!(keys, vec!["account", "customer"]);
    }

    #[test]
    fn change_plan_slices_oversized_domain_keeps_domain_key() {
        let sdk = SourceSnapshot {
            path: r"D:\proj\pmys.saas.account.sdk".into(),
            branch: "release".into(),
            sha: "aaa".into(),
        };
        let svc = SourceSnapshot {
            path: r"D:\proj\pmys.saas.account.service".into(),
            branch: "release".into(),
            sha: "bbb".into(),
        };
        let files_a: Vec<_> = (0..3)
            .map(|i| (format!("src/a{i}.java"), Some(100_usize)))
            .collect();
        let files_b: Vec<_> = (0..3)
            .map(|i| (format!("src/b{i}.java"), Some(100_usize)))
            .collect();
        let batches = plan_change_batches_sized(
            vec![
                (sdk, files_a, Vec::new(), Some("base".into())),
                (svc, files_b, Vec::new(), Some("base".into())),
            ],
            "2026-12-04",
            160_000,
            4, // force two slices of 4 + 2
        );
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].seed_file_count(), 4);
        assert_eq!(batches[1].seed_file_count(), 2);
        for batch in &batches {
            assert_eq!(batch.domain_key.as_deref(), Some("account"));
            assert!(!batch.members.is_empty());
            assert!(batch.is_atlas_domain());
        }
    }
}
