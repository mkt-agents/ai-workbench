//! Workspace freshness fingerprint: did the files change since the workbench context
//! was collected? The AI hub caches that context for two minutes, so an edit made in
//! the editor (or a branch switch) must not be answered from the stale copy.
//!
//! Cheap on purpose. At a Git worktree root it uses porcelain status and the
//! mtimes of the dirty paths; anywhere else it uses a bounded
//! directory walk of `(path, mtime, size)`. Nothing reads file contents.

use std::path::{Path, PathBuf};

use serde::Serialize;

/// Files visited by the non-git walk before giving up (dependencies folders are skipped).
const MAX_SCAN_FILES: usize = 3_000;
/// Directories that never tell us anything about the project's own source.
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".next",
    ".cache",
    ".turbo",
    ".venv",
    "venv",
    "__pycache__",
    "node_modules",
    "target",
    "dist",
    "build",
];
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFingerprint {
    /// Hex digest; empty when the relevant workspace state cannot be read.
    pub fingerprint: String,
    /// Files that went into the digest (0 on the git path, where git decides).
    pub files: usize,
    /// The path is a Git worktree root, so the digest covers HEAD, index and status.
    pub git: bool,
}

#[tauri::command]
pub async fn workspace_fingerprint(path: String) -> Result<WorkspaceFingerprint, String> {
    tokio::task::spawn_blocking(move || Ok(fingerprint(&path)))
        .await
        .map_err(|e| format!("Task failed: {}", e))?
}

pub(crate) fn fingerprint(path: &str) -> WorkspaceFingerprint {
    let root = Path::new(path);
    let unreadable = || WorkspaceFingerprint {
        fingerprint: String::new(),
        files: 0,
        git: false,
    };
    if !root.is_dir() {
        return unreadable();
    }
    match crate::git_commands::is_git_work_tree_root(root) {
        Ok(true) => {
            return WorkspaceFingerprint {
                fingerprint: git_fingerprint(path).unwrap_or_default(),
                files: 0,
                git: true,
            }
        }
        Ok(false) => {}
        Err(_) => return unreadable(),
    }
    let Ok((digest, files)) = walk_fingerprint(root) else {
        return unreadable();
    };
    WorkspaceFingerprint {
        fingerprint: digest,
        files,
        git: false,
    }
}

fn fnv1a(bytes: &[u8], mut hash: u64) -> u64 {
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// `mtime:size` of one file — the whole point is to notice a save without reading it.
fn stamp(meta: &std::fs::Metadata) -> Vec<u8> {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{mtime}:{}", meta.len()).into_bytes()
}

fn git_fingerprint(path: &str) -> Option<String> {
    let output = crate::git_commands::git_output(
        path,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=all",
            "--no-renames",
            "-z",
        ],
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    // V2 includes HEAD (also for unborn branches) and index object IDs. With
    // -z, paths are unquoted. Renames are represented as deletions and additions.
    let status = std::str::from_utf8(&output.stdout).ok()?;
    let mut hash = fnv1a(output.stdout.as_slice(), FNV_OFFSET);
    for entry in status.split_terminator('\0') {
        let target = match entry.as_bytes().first() {
            Some(b'1') => entry.splitn(9, ' ').nth(8)?,
            Some(b'u') => entry.splitn(11, ' ').nth(10)?,
            Some(b'?') => entry.strip_prefix("? ")?,
            Some(b'#') => continue,
            _ => return None,
        };
        // The same unstaged status can refer to newer content. Don't follow
        // symlinks outside the selected repo when reading file metadata.
        match std::fs::symlink_metadata(Path::new(path).join(target)) {
            Ok(meta) => hash = fnv1a(&stamp(&meta), hash),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(format!("{hash:016x}"))
}

fn walk_fingerprint(root: &Path) -> std::io::Result<(String, usize)> {
    let mut hash = FNV_OFFSET;
    let mut files = 0usize;
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut children: Vec<_> = std::fs::read_dir(&dir)?.collect::<std::io::Result<_>>()?;
        children.sort_by_key(|e| e.file_name());
        for entry in children {
            if files >= MAX_SCAN_FILES {
                return Ok((format!("{hash:016x}"), files));
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(entry.path());
                }
                continue;
            }
            let meta = entry.metadata()?;
            let path = entry.path();
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string()
                .replace('\\', "/");
            hash = fnv1a(rel.as_bytes(), hash);
            hash = fnv1a(&stamp(&meta), hash);
            files += 1;
        }
    }
    Ok((format!("{hash:016x}"), files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aw-fp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_plain_folder_digest_changes_when_a_file_changes() {
        let root = temp_dir("plain");
        std::fs::write(root.join("a.txt"), "one").unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src").join("b.rs"), "fn b() {}").unwrap();

        let path = root.display().to_string();
        let first = fingerprint(&path);
        assert!(!first.git);
        assert_eq!(first.files, 2);
        assert_eq!(first.fingerprint.len(), 16);
        // Unchanged tree → identical digest.
        assert_eq!(fingerprint(&path).fingerprint, first.fingerprint);

        // Content change with a new size is always visible; touch alone may not be
        // (mtime granularity), so the assertion uses a real write.
        std::fs::write(root.join("src").join("b.rs"), "fn b() { /* edited */ }").unwrap();
        assert_ne!(fingerprint(&path).fingerprint, first.fingerprint);

        // Build folders are skipped: a rebuilt dependency tree is not a context change.
        let before_deps = fingerprint(&path).fingerprint;
        std::fs::create_dir_all(root.join("node_modules").join("pkg")).unwrap();
        std::fs::write(root.join("node_modules").join("pkg").join("index.js"), "x").unwrap();
        assert_eq!(fingerprint(&path).fingerprint, before_deps);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unreadable_paths_get_an_empty_digest() {
        let out = fingerprint("Z:\\definitely-not-here-aw-fp");
        assert_eq!(out.fingerprint, "");
        assert!(!out.git);
    }

    #[test]
    fn git_fingerprint_covers_nested_untracked_paths_and_only_selected_root() {
        let root = temp_dir("git-scope");
        let path = root.to_str().unwrap();
        let git = |args: &[&str]| crate::git_commands::git_stdout(path, args).unwrap();
        git(&["init", "--quiet"]);
        let child = root.join("selected folder");
        std::fs::create_dir(&child).unwrap();
        let file = child.join("新 文件.txt");
        std::fs::write(&file, "one").unwrap();
        let before = fingerprint(path);
        assert!(before.git);
        assert!(!before.fingerprint.is_empty());
        std::fs::write(&file, "a longer change").unwrap();
        assert_ne!(before.fingerprint, fingerprint(path).fingerprint);
        let child_path = child.to_str().unwrap();
        let child_before = fingerprint(child_path);
        assert!(!child_before.git);
        std::fs::write(root.join("outside.txt"), "outside selection").unwrap();
        assert_eq!(child_before, fingerprint(child_path));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unreadable_git_status_gets_an_empty_digest() {
        let root = temp_dir("git-broken-index");
        let path = root.to_str().unwrap();
        crate::git_commands::git_stdout(path, &["init", "--quiet"]).unwrap();
        std::fs::write(root.join(".git").join("index"), "invalid index").unwrap();
        let result = fingerprint(path);
        assert!(result.git);
        assert!(result.fingerprint.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fnv1a_is_stable() {
        assert_eq!(fnv1a(b"", FNV_OFFSET), FNV_OFFSET);
        assert_ne!(fnv1a(b"a", FNV_OFFSET), fnv1a(b"b", FNV_OFFSET));
    }
}
