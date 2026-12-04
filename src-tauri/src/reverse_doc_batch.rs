//! Plans documentation batches using the fixed Git snapshot, before reading blobs.

use crate::reverse_doc_git::{self, Evidence, SourceSnapshot};
use crate::reverse_doc_model::Batch;

fn module(path: &str) -> &str {
    path.split_once('/').map_or("", |(part, _)| part)
}

fn area(path: &str) -> u8 {
    let normalized = path.to_ascii_lowercase();
    if normalized.contains("/test/") || normalized.contains("/tests/") {
        2
    } else if normalized.contains("/resources/")
        || normalized.contains("/config/")
        || matches!(module(&normalized), "config" | "docs" | "doc")
    {
        1
    } else {
        0
    }
}

fn arrange(
    files: Vec<(String, Option<usize>)>,
    byte_budget: usize,
    file_cap: usize,
) -> Vec<Vec<String>> {
    let mut files: Vec<_> = files
        .into_iter()
        .map(|(path, bytes)| (area(&path), path, bytes))
        .collect();
    files.sort_unstable_by(|(area_a, a, _), (area_b, b, _)| {
        module(a)
            .cmp(module(b))
            .then_with(|| area_a.cmp(area_b))
            .then_with(|| a.cmp(b))
    });
    files.dedup_by(|(_, a, _), (_, b, _)| a == b);

    let mut batches = Vec::new();
    for entries in files.chunk_by(|(_, a, _), (_, b, _)| module(a) == module(b)) {
        let mut files = Vec::new();
        let mut bytes = 0_usize;
        for (_, path, size) in entries {
            // Historical-only paths with no size at either endpoint remain visible
            // in their own batch, where the history patch can supply evidence.
            let size = size.unwrap_or(byte_budget.saturating_add(1));
            if size > byte_budget {
                if !files.is_empty() {
                    batches.push(std::mem::take(&mut files));
                    bytes = 0;
                }
                batches.push(vec![path.clone()]);
                continue;
            }
            if files.len() >= file_cap || bytes.saturating_add(size) > byte_budget {
                batches.push(std::mem::take(&mut files));
                bytes = 0;
            }
            files.push(path.clone());
            bytes += size;
        }
        if !files.is_empty() {
            batches.push(files);
        }
    }
    batches
}

pub(crate) fn plan(
    snapshot: &SourceSnapshot,
    evidence: Evidence,
    base: Option<String>,
    date: &str,
    byte_budget: usize,
    file_cap: usize,
) -> Result<Vec<Batch>, String> {
    if byte_budget == 0 || file_cap == 0 {
        return Err("文档批次文件和字节上限必须大于零".into());
    }
    if evidence.files.is_empty() {
        return Ok(Vec::new());
    }
    let sizes = reverse_doc_git::source_sizes(&snapshot.path, &snapshot.sha)?;
    let previous = base
        .as_deref()
        .filter(|_| evidence.files.iter().any(|file| !sizes.contains_key(file)))
        .map(|sha| reverse_doc_git::source_sizes(&snapshot.path, sha))
        .transpose()?;
    let sized_files = evidence
        .files
        .into_iter()
        .map(|file| {
            let size = sizes
                .get(&file)
                .copied()
                .or_else(|| previous.as_ref()?.get(&file).copied());
            (file, size)
        })
        .collect();
    Ok(arrange(sized_files, byte_budget, file_cap)
        .into_iter()
        .map(|files| Batch {
            source: snapshot.clone(),
            files,
            commits: evidence.commits.clone(),
            base: base.clone(),
            date: date.into(),
            domain_key: None,
            domain_label: None,
            members: Vec::new(),
            host_skips: Vec::new(),
        })
        .collect())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn nearby_packages_share_a_batch_within_each_module() {
        let paths = [
            "commerce/src/main/java/com/example/orders/Order.java",
            "commerce/src/main/java/com/example/orders/OrderMapper.java",
            "commerce/src/main/java/com/example/payments/Charge.java",
            "commerce/src/main/java/com/example/payments/Refund.java",
            "commerce/src/main/resources/application.yml",
            "commerce/src/main/resources/logging.xml",
            "commerce/src/test/java/com/example/orders/OrderTest.java",
            "search/src/main/java/com/example/search/Query.java",
        ];
        let sized = paths.map(|path| (path.into(), Some(12))).to_vec();
        let result = arrange(sized, 120, 4);
        assert_eq!(
            result,
            [
                paths[..4].to_vec(),
                paths[4..7].to_vec(),
                paths[7..].to_vec(),
            ]
        );
    }

    #[test]
    fn byte_cap_applies_to_ordinary_groups_and_handles_large_or_unknown_files() {
        let sizes = [
            ("src/a.rs", Some(32)),
            ("src/b.rs", Some(39)),
            ("src/c.rs", Some(100)),
            ("src/d.rs", Some(42)),
            ("src/e.rs", Some(25)),
            ("src/in-history-only.rs", None),
        ];
        let result = arrange(
            sizes.map(|(path, size)| (path.into(), size)).to_vec(),
            64,
            4,
        );
        assert_eq!(
            result,
            [
                vec!["src/a.rs"],
                vec!["src/b.rs"],
                vec!["src/c.rs"],
                vec!["src/d.rs"],
                vec!["src/e.rs"],
                vec!["src/in-history-only.rs"],
            ]
        );
        let combined = arrange(
            vec![("src/a.rs".into(), Some(15)), ("src/b.rs".into(), Some(49))],
            64,
            4,
        );
        assert_eq!(combined, [vec!["src/a.rs", "src/b.rs"]]);
    }

    struct Repo(PathBuf);

    impl Repo {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "workbench-doc-batch-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            fs::create_dir(&path).unwrap();
            let repo = Self(path);
            repo.git(&["init", "-b", "main"]);
            repo.git(&["config", "user.name", "Planner Test"]);
            repo.git(&["config", "user.email", "planner@example.test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn git(&self, args: &[&str]) -> String {
            let result = Command::new("git")
                .args(args)
                .current_dir(&self.0)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            String::from_utf8(result.stdout).unwrap().trim().to_owned()
        }

        fn write(&self, name: &str, contents: &[u8]) {
            let file = self.0.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, contents).unwrap();
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn planner_covers_fixed_tree_and_deleted_paths_once() {
        let repo = Repo::new();
        repo.write("src/p1/a.rs", b"12345678");
        repo.write("src/p2/b.rs", b"12345678");
        repo.write("src/p2/deleted.rs", b"12345678");
        let base = repo.commit("before");
        fs::remove_file(repo.0.join("src/p2/deleted.rs")).unwrap();
        repo.write("src/p3/c.rs", b"12345678901234567");
        let head = repo.commit("after");
        repo.write("src/p1/a.rs", b"uncommitted bytes much larger than history");
        repo.write("src/untracked.rs", b"not part of evidence");
        let snapshot = SourceSnapshot {
            path: repo.0.to_str().unwrap().into(),
            branch: "main".into(),
            sha: head.clone(),
        };
        let files = [
            "src/p3/c.rs",
            "src/p2/deleted.rs",
            "src/p2/b.rs",
            "src/p1/a.rs",
            "src/p2/b.rs",
        ];
        let evidence = Evidence {
            files: files.map(str::to_owned).to_vec(),
            skipped: 0,
            commits: vec![head],
        };
        let batches = plan(
            &snapshot,
            evidence,
            Some(base.clone()),
            "2026-12-04",
            16,
            48,
        )
        .unwrap();
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[0].files, ["src/p1/a.rs", "src/p2/b.rs"]);
        assert_eq!(batches[1].files, ["src/p2/deleted.rs"]);
        assert_eq!(batches[2].files, ["src/p3/c.rs"]);
        assert!(batches.iter().all(|batch| batch.source.sha == snapshot.sha
            && batch.base.as_deref() == Some(&base)
            && batch.date == "2026-12-04"));
        let all: BTreeSet<&str> = batches
            .iter()
            .flat_map(|batch| batch.files.iter().map(String::as_str))
            .collect();
        assert_eq!(
            all,
            BTreeSet::from([
                "src/p1/a.rs",
                "src/p2/b.rs",
                "src/p2/deleted.rs",
                "src/p3/c.rs"
            ])
        );
    }
}
