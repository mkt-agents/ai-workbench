//! Fetches can fast-forward a working tree. Only disjoint, standalone repositories may overlap.
use super::{workspace_contains, Source};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

fn workers(sources: &[Source]) -> usize {
    if sources.len() < 2 {
        return 1;
    }
    let mut roots: Vec<String> = Vec::new();
    for source in sources {
        let Ok(root) = Path::new(&source.path).canonicalize() else {
            return 1;
        };
        let git = root.join(".git");
        let Some(path) = root.to_str() else {
            return 1;
        };
        if !git
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_dir() && !super::documents::linked(&meta))
            || git.join("commondir").try_exists().unwrap_or(true)
            || roots
                .iter()
                .any(|other| workspace_contains(other, path) || workspace_contains(path, other))
        {
            return 1;
        }
        roots.push(path.into());
    }
    sources.len().min(3)
}

pub(super) fn sources<T: Send>(
    sources: &[Source],
    cancelled: &AtomicBool,
    progress: impl Fn(usize, &str) + Sync,
    resolve: impl Fn(&Source) -> Result<T, String> + Sync,
) -> Result<Vec<T>, String> {
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let results = Mutex::new(Vec::with_capacity(sources.len()));
    let work = || {
        while !cancelled.load(Ordering::Acquire) && !failed.load(Ordering::Acquire) {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(source) = sources.get(index) else {
                break;
            };
            let value = resolve(source).inspect_err(|_| failed.store(true, Ordering::Release))?;
            let mut done = results.lock().map_err(|_| "采集结果不可用")?;
            done.push((index, value));
            if !failed.load(Ordering::Acquire) && !cancelled.load(Ordering::Acquire) {
                progress(done.len(), &source.path);
            }
        }
        Ok::<_, String>(())
    };
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 1..workers(sources) {
            handles.push(scope.spawn(&work));
        }
        work()?;
        for handle in handles {
            handle.join().map_err(|_| "采集线程异常")??;
        }
        Ok::<_, String>(())
    })?;
    if cancelled.load(Ordering::Acquire) {
        return Err("已停止采集".into());
    }
    let mut done = results.into_inner().map_err(|_| "采集结果不可用")?;
    done.sort_unstable_by_key(|(index, _)| *index);
    Ok(done.into_iter().map(|(_, value)| value).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn parallel_collection_orders_28_results_and_serializes_shared_roots() {
        let root = std::env::temp_dir().join(format!("doc-collect-{}", rand::random::<u64>()));
        let source = |path: std::path::PathBuf| Source {
            path: path.to_str().unwrap().into(),
            branch: "main".into(),
        };
        let repos: Vec<_> = (0..28)
            .map(|i| {
                let path = root.join(i.to_string());
                fs::create_dir_all(path.join(".git")).unwrap();
                source(path)
            })
            .collect();
        assert_eq!(workers(&repos), 3);
        let flag = AtomicBool::new(false);
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let started = std::sync::Barrier::new(3);
        let reports = AtomicUsize::new(0);
        let values = sources(
            &repos,
            &flag,
            |done, _| {
                assert_eq!(done, reports.fetch_add(1, Ordering::Relaxed) + 1);
            },
            |repo| {
                peak.fetch_max(
                    active.fetch_add(1, Ordering::Relaxed) + 1,
                    Ordering::Relaxed,
                );
                if repos[..3].iter().any(|r| r.path == repo.path) {
                    started.wait();
                }
                active.fetch_sub(1, Ordering::Relaxed);
                Ok(repo.path.clone())
            },
        )
        .unwrap();
        assert_eq!(reports.load(Ordering::Relaxed), 28);
        assert_eq!(peak.load(Ordering::Relaxed), 3);
        assert!(values.iter().eq(repos.iter().map(|r| &r.path)));
        assert_eq!(
            sources(&repos, &flag, |_, _| {}, |_| Err::<(), _>("failed".into())),
            Err("failed".into())
        );
        assert!(sources(
            &repos,
            &flag,
            |_, _| {},
            |_| {
                flag.store(true, Ordering::Release);
                Ok(())
            }
        )
        .is_err());
        fs::create_dir(root.join(".git")).unwrap();
        assert_eq!(workers(&[source(root.clone()), repos[0].clone()]), 1);
        let linked = root.join("linked");
        fs::create_dir(&linked).unwrap();
        fs::write(linked.join(".git"), "gitdir: ../0/.git/worktrees/test").unwrap();
        assert_eq!(workers(&[source(linked), repos[0].clone()]), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
