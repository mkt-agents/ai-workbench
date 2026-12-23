use chrono::{DateTime, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
const MANAGED_WORKTREE: &str = "AI Workbench reverse documentation";
const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
const MAX_DIFF_BYTES: usize = 2 * MAX_TEXT_BYTES;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Source {
    pub path: String,
    pub branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceSnapshot {
    pub path: String,
    pub branch: String,
    pub sha: String,
}

#[derive(Debug)]
pub(crate) struct Evidence {
    pub files: Vec<String>,
    pub skipped: usize,
    pub commits: Vec<String>,
}

pub(crate) struct SourceFile {
    pub text: String,
    pub truncated: bool,
}

fn git(repo: impl AsRef<Path>) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(repo)
        .arg("--literal-pathspecs")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
}

fn output(mut command: Command) -> Result<Output, String> {
    command.output().map_err(|e| format!("执行 Git 失败：{e}"))
}

fn with_commits(repo: &str, args: &[&str], commits: &[String]) -> Result<Output, String> {
    let mut child = git(repo)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动 Git 提交查询：{e}"))?;
    let mut input = child.stdin.take().ok_or("Git 提交进程没有输入通道")?;
    let revisions = format!("{}\n", commits.join("\n"));
    let writer = std::thread::spawn(move || input.write_all(revisions.as_bytes()));
    let output = child
        .wait_with_output()
        .map_err(|e| format!("无法读取 Git 提交结果：{e}"));
    let write_result = writer.join().map_err(|_| "Git 提交输入线程异常")?;
    let output = output?;
    if output.status.success() {
        write_result.map_err(|e| format!("无法输入 Git 提交清单：{e}"))?;
    }
    Ok(output)
}

fn run(repo: &str, args: &[&str]) -> Result<Output, String> {
    let mut command = git(repo);
    command.args(args);
    output(command)
}

fn checked(out: Output, action: &str) -> Result<Vec<u8>, String> {
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let message = String::from_utf8_lossy(&out.stderr);
        let message: String = message.trim().chars().take(1000).collect();
        Err(format!("{action}：{message}"))
    }
}

fn line(bytes: Vec<u8>) -> Result<String, String> {
    let mut text = String::from_utf8(bytes).map_err(|_| "Git 输出包含无效 UTF-8".to_string())?;
    if text.ends_with('\n') {
        text.pop();
        if cfg!(windows) && text.ends_with('\r') {
            text.pop();
        }
    }
    Ok(text)
}

fn branch_ref(repo: &str, branch: &str) -> Result<String, String> {
    let reference = format!("refs/heads/{branch}");
    if branch.starts_with('-')
        || !run(repo, &["check-ref-format", &reference])?
            .status
            .success()
    {
        return Err("Git 分支名称无效".into());
    }
    Ok(reference)
}

fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn commit_exists(repo: &str, sha: &str) -> Result<(), String> {
    if oid(sha) && resolve_commit(repo, sha)? == sha {
        Ok(())
    } else {
        Err("需要有效的完整 Git 提交 SHA".into())
    }
}

fn resolve_commit(repo: &str, revision: &str) -> Result<String, String> {
    let revision = format!("{revision}^{{commit}}");
    let sha = line(checked(
        run(
            repo,
            &["rev-parse", "--verify", "--end-of-options", &revision],
        )?,
        "无法解析 Git 提交",
    )?)?;
    if oid(&sha) {
        Ok(sha)
    } else {
        Err("Git 返回了无效的提交 SHA".into())
    }
}

pub(crate) fn repo_root(path: &str) -> Result<String, String> {
    let root = line(checked(
        run(path, &["rev-parse", "--show-toplevel"])?,
        "无法定位 Git 仓库根目录",
    )?)?;
    let root = canonical_path(Path::new(&root))?;
    root.into_os_string()
        .into_string()
        .map_err(|_| "Git 仓库路径包含无效 UTF-8".into())
}

/// The saved root is already canonical. Resolving it again for comparison would
/// silently follow a replacement junction, just like Git follows a parent repo.
pub(crate) fn check_repo_root(expected: &str, actual: &str) -> Result<(), String> {
    let matches = if cfg!(windows) {
        Path::new(&expected.to_lowercase()) == Path::new(&actual.to_lowercase())
    } else {
        Path::new(expected) == Path::new(actual)
    };
    if !matches {
        return Err(format!(
            "Git 仓库根目录已变化，请重新选择仓库（原路径 {expected}，当前根目录 {actual}）"
        ));
    }
    Ok(())
}

pub(crate) fn checked_repo_root(path: &str) -> Result<String, String> {
    let root = repo_root(path)?;
    check_repo_root(path, &root)?;
    Ok(root)
}

fn canonical_path(path: &Path) -> Result<PathBuf, String> {
    let resolved = path
        .canonicalize()
        .map_err(|e| format!("无法访问 Git 工作目录：{e}"))?;
    #[cfg(windows)]
    {
        let text = resolved.to_str().ok_or("Git 工作目录包含无效 UTF-8")?;
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{rest}")));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(rest));
        }
    }
    Ok(resolved)
}

pub(crate) fn inspect(path: &str) -> Result<(String, String), String> {
    let root = repo_root(path)?;
    let out = run(&root, &["symbolic-ref", "--quiet", "HEAD"])?;
    if !out.status.success() {
        return Err("仓库处于分离 HEAD 状态，请选择一个命名分支".into());
    }
    let reference = line(out.stdout)?;
    let branch = reference
        .strip_prefix("refs/heads/")
        .ok_or("HEAD 没有指向本地分支")?;
    resolve_commit(&root, &reference)?;
    let branch = branch.to_owned();
    Ok((root, branch))
}

fn config_one(repo: &str, key: &str) -> Result<Option<String>, String> {
    let out = run(repo, &["config", "--null", "--get-all", key])?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    let bytes = checked(out, "无法读取 Git 分支配置")?;
    let value = bytes.strip_suffix(&[0]).ok_or("Git 分支配置格式无效")?;
    if value.is_empty() || value.contains(&0) {
        return Err("Git 分支上游配置不唯一或为空".into());
    }
    String::from_utf8(value.to_vec())
        .map(Some)
        .map_err(|_| "Git 分支配置包含无效 UTF-8".into())
}

fn source_label(path: &str) -> String {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_owned()
}

fn worktree_dirty(repo: &str) -> Result<bool, String> {
    let out = checked(
        run(
            repo,
            &[
                "--no-optional-locks",
                "status",
                "--porcelain",
                "-z",
                "--untracked-files=normal",
            ],
        )?,
        "无法检查工作区是否干净",
    )?;
    Ok(!out.is_empty())
}

/// Fetch `merge` into the corresponding remote-tracking ref and return its tip SHA.
fn fetch_tracking_tip(repo: &str, remote: &str, merge: &str) -> Result<String, String> {
    let branch = merge
        .strip_prefix("refs/heads/")
        .ok_or_else(|| "Git 上游没有指向命名分支".to_string())?;
    let tracking = format!("refs/remotes/{remote}/{branch}");
    let refspec = format!("{merge}:{tracking}");
    let out = run(
        repo,
        &[
            "fetch",
            "--atomic",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
            remote,
            &refspec,
        ],
    )?;
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        let message: String = message.trim().chars().take(1000).collect();
        return Err(if message.is_empty() {
            "无法获取配置的 Git 上游分支，请检查远端连接和权限".into()
        } else {
            format!("无法获取配置的 Git 上游分支：{message}")
        });
    }
    resolve_commit(repo, &tracking)
}

/// Fast-forward HEAD to `tip` when local is an ancestor; refuse diverge / local-ahead.
fn fast_forward_worktree(repo: &str, tip: &str) -> Result<(), String> {
    let head = resolve_commit(repo, "HEAD")?;
    if head == tip {
        return Ok(());
    }
    if !is_ancestor(repo, &head, tip)? {
        return Err("本地领先或已分叉，无法快进拉取（不会自动 rebase 或 reset）".into());
    }
    checked(
        run(repo, &["merge", "--ff-only", "--", tip])?,
        "无法快进合并上游到工作区",
    )?;
    Ok(())
}

pub(crate) fn resolve_source(source: &Source) -> Result<SourceSnapshot, String> {
    resolve_source_version(source, false)
}

pub(crate) fn resolve_pinned_source(source: &Source) -> Result<SourceSnapshot, String> {
    resolve_source_version(source, true)
}

fn resolve_source_version(source: &Source, pinned: bool) -> Result<SourceSnapshot, String> {
    let (root, head_branch) = inspect(&source.path)?;
    check_repo_root(&source.path, &root)?;
    let label = source_label(&root);
    let checked_out = head_branch == source.branch;
    if !checked_out && !pinned {
        return Err(format!(
            "{label}：当前分支是「{head_branch}」。旧任务需要读取工作树，请启用只读 Git 或切换到「{}」",
            source.branch
        ));
    }
    let dirty = checked_out && worktree_dirty(&root)?;
    if dirty && !pinned {
        return Err(format!(
            "{label}：旧任务需要读取工作树，请启用只读 Git 或先处理未提交改动"
        ));
    }
    let reference = branch_ref(&root, &source.branch)?;
    let local = resolve_commit(&root, &reference)?;
    let merge = config_one(&root, &format!("branch.{}.merge", source.branch))?;
    let sha = if let Some(merge) = merge {
        let branch = merge
            .strip_prefix("refs/heads/")
            .ok_or("Git 上游没有指向命名分支")?;
        branch_ref(&root, branch)?;
        let remote = config_one(&root, &format!("branch.{}.remote", source.branch))?;
        let tip = match remote.as_deref().unwrap_or("origin") {
            "." => resolve_commit(&root, &merge)?,
            remote => {
                fetch_tracking_tip(&root, remote, &merge).map_err(|e| format!("{label}：{e}"))?
            }
        };
        if checked_out && !dirty {
            fast_forward_worktree(&root, &tip).map_err(|e| format!("{label}：{e}"))?;
        } else if local != tip && !is_ancestor(&root, &local, &tip)? {
            return Err(format!("{label}：来源分支本地领先或已分叉，请核对上游"));
        }
        tip
    } else {
        local
    };
    Ok(SourceSnapshot {
        path: root,
        branch: source.branch.clone(),
        sha,
    })
}

fn ref_component(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn pin_ref(run_id: &str, index: usize) -> Result<String, String> {
    if !ref_component(run_id) {
        return Err("Git 快照的任务 ID 无效".into());
    }
    Ok(format!("refs/ai-workbench/reverse-doc/{run_id}/{index}"))
}

pub(crate) fn pin_source(
    snapshot: &SourceSnapshot,
    run_id: &str,
    index: usize,
) -> Result<(), String> {
    checked_repo_root(&snapshot.path)?;
    commit_exists(&snapshot.path, &snapshot.sha)?;
    let reference = pin_ref(run_id, index)?;
    let missing = "0".repeat(snapshot.sha.len());
    let out = run(
        &snapshot.path,
        &[
            "update-ref",
            "--no-deref",
            &reference,
            &snapshot.sha,
            &missing,
        ],
    )?;
    if out.status.success()
        || resolve_commit(&snapshot.path, &reference).is_ok_and(|sha| sha == snapshot.sha)
    {
        return Ok(());
    }
    checked(out, "无法固定 Git 源快照").map(|_| ())
}

pub(crate) fn unpin_source(
    snapshot: &SourceSnapshot,
    run_id: &str,
    index: usize,
) -> Result<(), String> {
    if !oid(&snapshot.sha) {
        return Err("Git 源快照 SHA 无效".into());
    }
    checked_repo_root(&snapshot.path)?;
    let reference = pin_ref(run_id, index)?;
    if ref_tip(&snapshot.path, &reference)?.is_none() {
        return Ok(());
    }
    checked(
        run(
            &snapshot.path,
            &["update-ref", "--no-deref", "-d", &reference, &snapshot.sha],
        )?,
        "无法释放 Git 源快照",
    )
    .map(|_| ())
}

pub(crate) fn maintain_source_cursor(
    snapshot: &SourceSnapshot,
    project_id: &str,
) -> Result<(), String> {
    if !ref_component(project_id) {
        return Err("Git 源游标的项目 ID 无效".into());
    }
    checked_repo_root(&snapshot.path)?;
    commit_exists(&snapshot.path, &snapshot.sha)?;
    let reference = format!("refs/ai-workbench/reverse-doc-cursors/{project_id}");
    checked(
        run(
            &snapshot.path,
            &["update-ref", "--no-deref", &reference, &snapshot.sha],
        )?,
        "无法保留 Git 源游标",
    )
    .map(|_| ())
}

fn safe_path(path: &str) -> bool {
    !path.contains('\0')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

fn eligible_path(path: &str, doc_dir: Option<&str>) -> bool {
    if !safe_path(path) {
        return false;
    }
    let lowered = path.to_lowercase();
    if doc_dir.is_some_and(|dir| {
        let directory = dir.replace('\\', "/");
        let directory = directory.trim_matches('/');
        if cfg!(windows) {
            let directory = directory.to_lowercase();
            lowered == directory
                || lowered
                    .strip_prefix(&directory)
                    .is_some_and(|rest| rest.starts_with('/'))
        } else {
            path == directory
                || path
                    .strip_prefix(directory)
                    .is_some_and(|rest| rest.starts_with('/'))
        }
    }) {
        return false;
    }
    let mut parts = lowered.split('/').peekable();
    while let Some(part) = parts.next() {
        if matches!(
            part,
            ".ssh"
                | ".aws"
                | ".kube"
                | ".gnupg"
                | ".docker"
                | ".ai-workbench"
                | "node_modules"
                | "vendor"
                | "third_party"
                | "third-party"
                | "target"
                | "dist"
                | "out"
                | "build"
                | "coverage"
                | "generated"
                | "__pycache__"
                | ".venv"
                | "venv"
                | ".next"
                | ".nuxt"
                | ".cache"
                | ".idea"
                | ".vs"
                | "bin"
                | "obj"
        ) && parts.peek().is_some()
        {
            return false;
        }
        if part == ".env" || part.starts_with(".env.") || part.starts_with(".env-") {
            return false;
        }
    }
    let file = lowered.rsplit('/').next().unwrap_or_default();
    if matches!(
        file,
        ".npmrc"
            | ".yarnrc"
            | ".yarnrc.yml"
            | ".pypirc"
            | ".netrc"
            | "_netrc"
            | ".git-credentials"
            | ".gitconfig"
            | ".gitmodules"
            | ".gitcookies"
            | ".htpasswd"
            | "id_rsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "credentials"
            | "credentials.json"
            | "secrets"
            | "secrets.json"
            | "secrets.yml"
            | "secrets.yaml"
            | "secrets.toml"
            | "local.settings.json"
            | "package-lock.json"
            | "yarn.lock"
            | "pnpm-lock.yaml"
            | "cargo.lock"
            | "composer.lock"
            | "poetry.lock"
            | "bun.lock"
            | "gemfile.lock"
    ) || file.contains(".min.")
        || file.contains(".generated.")
        || file.contains("secret.")
        || file.contains("credentials.")
        || file.starts_with("appsettings.") && !file.ends_with(".example.json")
    {
        return false;
    }
    file.rsplit_once('.').is_none_or(|(_, extension)| {
        !matches!(
            extension,
            "pem"
                | "key"
                | "pfx"
                | "p12"
                | "jks"
                | "keystore"
                | "kdbx"
                | "crt"
                | "cer"
                | "db"
                | "sqlite"
                | "sqlite3"
                | "suo"
                | "map"
                | "png"
                | "jpg"
                | "jpeg"
                | "ico"
                | "bmp"
                | "gif"
                | "webp"
                | "avif"
                | "pdf"
                | "doc"
                | "docx"
                | "xls"
                | "xlsx"
                | "ppt"
                | "pptx"
                | "zip"
                | "gz"
                | "7z"
                | "tar"
                | "rar"
                | "woff"
                | "woff2"
                | "ttf"
                | "otf"
                | "mp3"
                | "mp4"
                | "wav"
                | "mov"
                | "exe"
                | "dll"
                | "so"
                | "dylib"
                | "wasm"
                | "o"
                | "obj"
        )
    })
}

struct BlobReader {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl BlobReader {
    fn new(repo: &str) -> Result<Self, String> {
        let mut child = git(repo)
            .args(["cat-file", "--batch-command"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("无法读取 Git 对象：{e}"))?;
        let input = child.stdin.take().ok_or("Git 对象进程没有输入通道")?;
        let output = BufReader::new(child.stdout.take().ok_or("Git 对象进程没有输出通道")?);
        Ok(Self {
            child,
            input,
            output,
        })
    }

    fn command(&mut self, action: &str, sha: &str) -> Result<usize, String> {
        if !oid(sha) {
            return Err("Git 文件对象 SHA 无效".into());
        }
        writeln!(self.input, "{action} {sha}")
            .and_then(|_| self.input.flush())
            .map_err(|e| format!("无法请求 Git 文件对象：{e}"))?;
        let mut header = String::new();
        self.output
            .read_line(&mut header)
            .map_err(|e| format!("无法读取 Git 文件对象：{e}"))?;
        let mut fields = header.split_ascii_whitespace();
        if fields.next() != Some(sha) || fields.next() != Some("blob") {
            return Err("Git 文件对象缺失或类型无效".into());
        }
        fields
            .next()
            .and_then(|size| size.parse().ok())
            .ok_or_else(|| "Git 文件对象大小无效".into())
    }

    fn text(&mut self, sha: &str) -> Result<Option<String>, String> {
        let size = self.command("info", sha)?;
        if size > MAX_TEXT_BYTES {
            return Ok(None);
        }
        if self.command("contents", sha)? != size {
            return Err("Git 文件对象在读取时发生变化".into());
        }
        let mut bytes = vec![0; size];
        self.output
            .read_exact(&mut bytes)
            .map_err(|e| format!("无法读取 Git 文件对象：{e}"))?;
        let mut trailer = [0];
        self.output
            .read_exact(&mut trailer)
            .map_err(|e| format!("Git 文件对象输出不完整：{e}"))?;
        if trailer != [b'\n'] {
            return Err("Git 文件对象结尾无效".into());
        }
        Ok(if bytes.contains(&0) {
            None
        } else {
            String::from_utf8(bytes).ok()
        })
    }
}

impl Drop for BlobReader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn regular(mode: &str) -> bool {
    matches!(mode, "100644" | "100755")
}

pub(crate) fn validate_document_tree(
    repo: &str,
    before: &str,
    after: &str,
    doc_dir: &str,
) -> Result<(), String> {
    if !oid(before) || !oid(after) || !safe_path(doc_dir) {
        return Err("文档提交树或目录无效".into());
    }
    let before = format!("{before}^{{tree}}");
    let after = format!("{after}^{{tree}}");
    let data = checked(
        run(
            repo,
            &[
                "diff-tree",
                "--no-commit-id",
                "--no-renames",
                "--no-abbrev",
                "--raw",
                "-r",
                "-z",
                &before,
                &after,
                "--",
            ],
        )?,
        "无法核对 Git 文档提交树",
    )?;
    let prefix = format!("{doc_dir}/");
    let mut entries = nul_fields(&data);
    while let Some(header) = entries.next() {
        let header = std::str::from_utf8(header).map_err(|_| "Git 提交树改动格式无效")?;
        let after_mode = header
            .strip_prefix(':')
            .and_then(|header| header.split_ascii_whitespace().nth(1))
            .ok_or("Git 提交树文件模式缺失")?;
        let path = entries.next().ok_or("Git 提交树文件路径缺失")?;
        let path = std::str::from_utf8(path).map_err(|_| "Git 提交树文件路径不是 UTF-8")?;
        if !safe_path(path) || !path.starts_with(&prefix) {
            return Err(format!("AI 改动超出文档目录：{path}"));
        }
        if after_mode != "000000" && !regular(after_mode) {
            return Err(format!("文档提交产物不是普通文件：{path}"));
        }
    }
    Ok(())
}

fn nul_fields(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .strip_suffix(&[0])
        .unwrap_or(bytes)
        .split(|byte| *byte == 0)
        .take_while(move |_| !bytes.is_empty())
}

#[derive(Default)]
struct FileCandidates {
    paths: BTreeMap<String, BTreeSet<String>>,
    undecodable: BTreeSet<Vec<u8>>,
}

impl FileCandidates {
    fn register(&mut self, path: &[u8], revs: impl IntoIterator<Item = (bool, String)>) {
        if let Ok(path) = std::str::from_utf8(path) {
            let candidates = self.paths.entry(path.to_owned()).or_default();
            candidates.extend(
                revs.into_iter()
                    .filter_map(|(regular, sha)| regular.then_some(sha)),
            );
        } else {
            self.undecodable.insert(path.to_vec());
        }
    }

    fn finish(
        self,
        repo: &str,
        commits: Vec<String>,
        doc_dir: Option<&str>,
    ) -> Result<Evidence, String> {
        let mut skipped = self.undecodable.len();
        let mut files = Vec::new();
        let mut known_text = HashMap::new();
        let mut reader = None;
        for (path, candidates) in self.paths {
            let mut accepted = false;
            if eligible_path(&path, doc_dir) {
                for sha in candidates {
                    let is_text = match known_text.get(&sha) {
                        Some(&is_text) => is_text,
                        None => {
                            if reader.is_none() {
                                reader = Some(BlobReader::new(repo)?);
                            }
                            let is_text = reader.as_mut().unwrap().text(&sha)?.is_some();
                            known_text.insert(sha, is_text);
                            is_text
                        }
                    };
                    if is_text {
                        accepted = true;
                        break;
                    }
                }
            }
            if accepted {
                files.push(path);
            } else {
                skipped += 1;
            }
        }
        Ok(Evidence {
            files,
            skipped,
            commits,
        })
    }
}

fn tree_candidates(repo: &str, sha: &str, path: Option<&str>) -> Result<FileCandidates, String> {
    let mut args = vec!["ls-tree", "--full-tree", "-r", "-z", sha];
    if let Some(path) = path {
        args.extend(["--", path]);
    }
    let bytes = checked(run(repo, &args)?, "无法读取 Git 文件清单")?;
    let mut candidates = FileCandidates::default();
    for field in nul_fields(&bytes) {
        let tab = field
            .iter()
            .position(|&b| b == b'\t')
            .ok_or("Git 文件清单格式无效")?;
        let header = std::str::from_utf8(&field[..tab]).map_err(|_| "Git 文件清单格式无效")?;
        let mut parts = header.split_ascii_whitespace();
        let mode = parts.next().ok_or("Git 文件模式缺失")?;
        let kind = parts.next().ok_or("Git 文件类型缺失")?;
        let sha = parts.next().ok_or("Git 文件 SHA 缺失")?;
        candidates.register(
            &field[tab + 1..],
            [(kind == "blob" && regular(mode), sha.to_owned())],
        );
    }
    Ok(candidates)
}

pub(crate) fn baseline(
    snapshot: &SourceSnapshot,
    doc_dir: Option<&str>,
) -> Result<Evidence, String> {
    commit_exists(&snapshot.path, &snapshot.sha)?;
    tree_candidates(&snapshot.path, &snapshot.sha, None)?.finish(
        &snapshot.path,
        Vec::new(),
        doc_dir,
    )
}

fn is_ancestor(repo: &str, before: &str, after: &str) -> Result<bool, String> {
    let out = run(repo, &["merge-base", "--is-ancestor", before, after])?;
    if out.status.code() == Some(1) {
        Ok(false)
    } else {
        checked(out, "无法检查 Git 提交关系").map(|_| true)
    }
}

fn changed_candidates(repo: &str, commits: &[String]) -> Result<FileCandidates, String> {
    let mut files = FileCandidates::default();
    if commits.is_empty() {
        return Ok(files);
    }
    let bytes = checked(
        with_commits(
            repo,
            &[
                "diff-tree",
                "--stdin",
                "--root",
                "-m",
                "-r",
                "--no-renames",
                "--raw",
                "--no-abbrev",
                "-z",
                "--no-commit-id",
            ],
            commits,
        )?,
        "无法读取 Git 提交改动",
    )?;
    let mut fields = nul_fields(&bytes);
    while let Some(raw) = fields.next() {
        let header = std::str::from_utf8(raw).map_err(|_| "Git 改动清单格式无效")?;
        let mut parts = header
            .strip_prefix(':')
            .ok_or("Git 改动清单格式无效")?
            .split_ascii_whitespace();
        let before_mode = parts.next().ok_or("Git 改动清单缺少原文件模式")?;
        let after_mode = parts.next().ok_or("Git 改动清单缺少新文件模式")?;
        let before_sha = parts.next().ok_or("Git 改动清单缺少原文件 SHA")?;
        let after_sha = parts.next().ok_or("Git 改动清单缺少新文件 SHA")?;
        let path = fields.next().ok_or("Git 改动清单缺少文件路径")?;
        files.register(
            path,
            [
                (regular(before_mode), before_sha.to_owned()),
                (regular(after_mode), after_sha.to_owned()),
            ],
        );
    }
    Ok(files)
}

/// Read just the requested page. Keep titles paired with their own commit even on merges.
pub(crate) fn history_page(
    repo: &str,
    commits: &[String],
) -> Result<Vec<serde_json::Value>, String> {
    if commits.is_empty() {
        return Ok(Vec::new());
    }
    if !commits.iter().all(|id| oid(id)) {
        return Err("Git 提交 SHA 无效".into());
    }
    let args = [
        "log",
        "--no-walk=unsorted",
        "--stdin",
        "--no-show-signature",
        "--no-notes",
        "--format=%H %cI %s",
    ];
    let data = checked(with_commits(repo, &args, commits)?, "无法读取提交说明")?;
    String::from_utf8_lossy(&data)
        .lines()
        .map(|row| {
            let mut parts = row.splitn(3, ' ');
            let sha = parts.next().filter(|id| oid(id)).ok_or("提交 SHA 无效")?;
            let date = parts.next().ok_or("缺少提交时间")?;
            let subject = parts
                .next()
                .unwrap_or_default()
                .chars()
                .take(300)
                .collect::<String>();
            Ok(serde_json::json!({"sha":sha, "date":date, "subject":subject}))
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn incremental(
    snapshot: &SourceSnapshot,
    before: &str,
    doc_dir: Option<&str>,
) -> Result<Evidence, String> {
    validate_incremental(snapshot, before)?;
    let commits = scene_commits(snapshot, Some(before))?;
    changes(&snapshot.path, commits, doc_dir)
}

pub(crate) fn validate_incremental(snapshot: &SourceSnapshot, before: &str) -> Result<(), String> {
    const REWRITTEN: &str = "源分支历史已改写，上次提交不在当前分支历史中";
    if !oid(before) {
        return Err("需要有效的完整 Git 提交 SHA".into());
    }
    if snapshot.sha == before {
        return Ok(());
    }
    commit_exists(&snapshot.path, &snapshot.sha)?;
    if commit_exists(&snapshot.path, before).is_err()
        || !is_ancestor(&snapshot.path, before, &snapshot.sha)?
    {
        return Err(REWRITTEN.into());
    }
    Ok(())
}

pub(crate) fn scene_commits(
    snapshot: &SourceSnapshot,
    before: Option<&str>,
) -> Result<Vec<String>, String> {
    if !oid(&snapshot.sha) || before.is_some_and(|sha| !oid(sha)) {
        return Err("Git 提交 SHA 无效".into());
    }
    let range = match before {
        Some(base) => format!("{base}..{}", snapshot.sha),
        None => snapshot.sha.clone(),
    };
    let text = line(checked(
        run(&snapshot.path, &["rev-list", "--topo-order", &range])?,
        "无法遍历 Git 提交",
    )?)?;
    Ok(text.lines().map(str::to_owned).collect())
}

pub(crate) fn changes(
    repo: &str,
    commits: Vec<String>,
    doc_dir: Option<&str>,
) -> Result<Evidence, String> {
    changed_candidates(repo, &commits)?.finish(repo, commits, doc_dir)
}

pub(crate) fn date_range(start: &str, end: &str) -> Result<(NaiveDate, NaiveDate), String> {
    let parse = |date: &str| -> Result<NaiveDate, String> {
        let parsed = NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .map_err(|_| "日期需使用有效的 YYYY-MM-DD 格式")?;
        if date.len() != 10 || parsed.format("%Y-%m-%d").to_string() != date {
            return Err("日期需使用有效的 YYYY-MM-DD 格式".into());
        }
        Ok(parsed)
    };
    let dates = (parse(start)?, parse(end)?);
    if dates.0 > dates.1 {
        return Err("开始日期不能晚于结束日期".into());
    }
    Ok(dates)
}

#[cfg(test)]
pub(crate) fn backfill(
    snapshot: &SourceSnapshot,
    start: NaiveDate,
    end: NaiveDate,
    doc_dir: Option<&str>,
) -> Result<Evidence, String> {
    changes(
        &snapshot.path,
        backfill_commits(snapshot, start, end)?,
        doc_dir,
    )
}

pub(crate) fn lookback_commits(
    snapshot: &SourceSnapshot,
    days: u32,
    today: NaiveDate,
) -> Result<Vec<String>, String> {
    if days == 0 {
        return Err("回溯天数必须大于 0".into());
    }
    let start = today
        .checked_sub_days(chrono::Days::new(u64::from(days - 1)))
        .ok_or("回溯日期超出范围")?;
    backfill_commits(snapshot, start, today)
}

pub(crate) fn backfill_commits(
    snapshot: &SourceSnapshot,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Vec<String>, String> {
    if start > end {
        return Err("开始日期不能晚于结束日期".into());
    }
    commit_exists(&snapshot.path, &snapshot.sha)?;
    // Traverse the full reachable history because a descendant's committer date can precede its ancestors'.
    let text = line(checked(
        run(
            &snapshot.path,
            &["log", "--topo-order", "--format=%H %ct", &snapshot.sha],
        )?,
        "无法读取 Git 提交日期",
    )?)?;
    let mut commits = Vec::new();
    for row in text.lines() {
        let (sha, seconds) = row.split_once(' ').ok_or("Git 提交日期格式无效")?;
        let timestamp = seconds
            .parse()
            .ok()
            .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
            .ok_or("Git 提交日期超出范围")?;
        let date = timestamp.with_timezone(&Local).date_naive();
        if (start..=end).contains(&date) {
            commits.push(sha.to_owned());
        }
    }
    Ok(commits)
}

fn tree_blob(repo: &str, sha: &str, path: &str) -> Result<Option<String>, String> {
    let mut tree = tree_candidates(repo, sha, Some(path))?;
    Ok(tree
        .paths
        .remove(path)
        .and_then(|blobs| blobs.into_iter().next()))
}

struct SizedBlob {
    oid: String,
    bytes: usize,
}

fn sized_tree(
    repo: &str,
    commit: &str,
    paths: Option<&BTreeSet<&str>>,
) -> Result<HashMap<String, SizedBlob>, String> {
    if !oid(commit) {
        return Err("需要有效的完整 Git 提交 SHA".into());
    }
    let pinned = format!("{commit}^{{commit}}");
    let mut args = vec!["ls-tree", "--full-tree", "-r", "-l", "-z", &pinned, "--"];
    if let Some(paths) = paths {
        // Avoid Windows' command-line limit for unusually long input paths.
        if paths.iter().map(|path| path.len() + 4).sum::<usize>() < 16_000 {
            args.extend(paths.iter().copied());
        }
    }
    let data = checked(run(repo, &args)?, "无法读取固定提交的 Git 文件清单")?;
    let mut blobs = HashMap::new();
    for field in nul_fields(&data) {
        let tab = field
            .iter()
            .position(|&byte| byte == b'\t')
            .ok_or("Git 文件清单格式无效")?;
        let Ok(path) = std::str::from_utf8(&field[tab + 1..]) else {
            continue;
        };
        if paths.is_some_and(|paths| !paths.contains(path)) {
            continue;
        }
        let header = std::str::from_utf8(&field[..tab]).map_err(|_| "Git 文件清单格式无效")?;
        let mut fields = header.split_ascii_whitespace();
        let mode = fields.next().ok_or("Git 文件清单缺少文件模式")?;
        let kind = fields.next().ok_or("Git 文件清单缺少对象类型")?;
        if !regular(mode) || kind != "blob" {
            continue;
        }
        let id = fields
            .next()
            .filter(|id| oid(id))
            .ok_or("Git 文件清单缺少有效的对象 SHA")?;
        let bytes = fields
            .next()
            .and_then(|value| value.parse().ok())
            .ok_or("Git 文件清单缺少有效的对象大小")?;
        blobs.insert(
            path.to_owned(),
            SizedBlob {
                oid: id.to_owned(),
                bytes,
            },
        );
    }
    Ok(blobs)
}

pub(crate) fn source_sizes(repo: &str, commit: &str) -> Result<HashMap<String, usize>, String> {
    Ok(sized_tree(repo, commit, None)?
        .into_iter()
        .map(|(path, blob)| (path, blob.bytes))
        .collect())
}

fn truncate_utf8(text: &mut String, limit: usize) -> bool {
    if text.len() <= limit {
        return false;
    }
    let mut boundary = limit;
    while !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text.truncate(boundary);
    true
}

pub(crate) fn source_files(
    snapshot: &SourceSnapshot,
    paths: &[String],
    limits: &[usize],
) -> Result<Vec<Option<SourceFile>>, String> {
    if paths.len() != limits.len() {
        return Err("源码文件清单与读取上限的数量不一致".into());
    }
    let eligible: BTreeSet<&str> = paths
        .iter()
        .map(String::as_str)
        .filter(|path| eligible_path(path, None))
        .collect();
    if eligible.is_empty() {
        return Ok(paths.iter().map(|_| None).collect());
    }
    let blobs = sized_tree(&snapshot.path, &snapshot.sha, Some(&eligible))?;
    if blobs.is_empty() {
        return Ok(paths.iter().map(|_| None).collect());
    }
    let mut reader = BlobReader::new(&snapshot.path)?;
    paths
        .iter()
        .zip(limits)
        .map(|(path, &limit)| {
            let Some(blob) = blobs.get(path).filter(|blob| blob.bytes <= MAX_TEXT_BYTES) else {
                return Ok(None);
            };
            Ok(reader.text(&blob.oid)?.map(|mut text| {
                let truncated = truncate_utf8(&mut text, limit);
                SourceFile { text, truncated }
            }))
        })
        .collect()
}

pub(crate) fn source_file(
    snapshot: &SourceSnapshot,
    path: &str,
    limit: usize,
) -> Result<Option<SourceFile>, String> {
    Ok(source_files(snapshot, &[path.to_owned()], &[limit])?
        .pop()
        .flatten())
}

fn ref_tip(repo: &str, reference: &str) -> Result<Option<String>, String> {
    let out = run(repo, &["show-ref", "--verify", "--hash", reference])?;
    if out.status.success() {
        let sha = line(out.stdout)?;
        commit_exists(repo, &sha)?;
        Ok(Some(sha))
    } else if out.status.code() == Some(128) || out.status.code() == Some(1) {
        // show-ref --verify returns 128 both for a missing ref and certain errors.
        let out = run(repo, &["for-each-ref", "--format=%(refname)", reference])?;
        let refs = line(checked(out, "无法检查 Git 引用")?)?;
        if refs.lines().any(|name| name == reference) {
            return Err("无法解析当前 Git 引用".into());
        }
        Ok(None)
    } else {
        checked(out, "无法读取 Git 引用").map(|_| None)
    }
}

pub(crate) fn target_tip(repo: &str, branch: &str) -> Result<Option<String>, String> {
    let reference = branch_ref(repo, branch)?;
    ref_tip(repo, &reference)
}

fn worktrees(repo: &str) -> Result<Vec<Vec<String>>, String> {
    let bytes = checked(
        run(repo, &["worktree", "list", "--porcelain", "-z"])?,
        "无法检查 Git 工作树",
    )?;
    let mut records = Vec::new();
    let mut current = Vec::new();
    for field in nul_fields(&bytes) {
        if field.is_empty() {
            if !current.is_empty() {
                records.push(std::mem::take(&mut current));
            }
        } else {
            current.push(
                std::str::from_utf8(field)
                    .map_err(|_| "Git 工作树路径包含无效 UTF-8")?
                    .to_owned(),
            );
        }
    }
    if !current.is_empty() {
        records.push(current);
    }
    Ok(records)
}

pub(crate) fn ensure_target_available(repo: &str, branch: &str) -> Result<(), String> {
    let target = format!("branch {}", branch_ref(repo, branch)?);
    let target_folded = target.to_lowercase();
    if worktrees(repo)?.iter().flatten().any(|field| {
        if cfg!(windows) {
            field.starts_with("branch ") && field.to_lowercase() == target_folded
        } else {
            field == &target
        }
    }) {
        return Err(format!(
            "Git 目标分支 {branch} 已在工作树中检出，请先切换该工作树的分支"
        ));
    }
    if target_tip(repo, branch)?.is_some() {
        let reference = branch_ref(repo, branch)?;
        let symbolic = run(repo, &["symbolic-ref", "--quiet", &reference])?;
        if symbolic.status.success() {
            return Err("Git 目标分支是符号引用，无法安全发布".into());
        }
        if symbolic.status.code() != Some(1) {
            return Err("无法检查 Git 目标分支的引用类型".into());
        }
    }
    Ok(())
}

pub(crate) fn add_worktree(repo: &str, path: &Path, sha: &str) -> Result<(), String> {
    commit_exists(repo, sha)?;
    if !path.is_absolute() || path.exists() {
        return Err("Git 文档工作树需要尚未存在的绝对路径".into());
    }
    let mut command = git(repo);
    command
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "worktree",
            "add",
            "--detach",
            "--lock",
            "--reason",
            MANAGED_WORKTREE,
            "--",
        ])
        .arg(path)
        .arg(sha);
    checked(output(command)?, "无法创建 Git 文档工作树").map(|_| ())
}

fn registered_worktree(repo: &str, path: &Path) -> Result<bool, String> {
    if !path.is_absolute() {
        return Err("Git 文档工作树需要绝对路径".into());
    }
    let reason = format!("locked {MANAGED_WORKTREE}");
    let worktrees = worktrees(repo)?;
    let record = worktrees.into_iter().find(|record| {
        record.first().and_then(|field| field.strip_prefix("worktree ")).is_some_and(|listed| {
            let listed = Path::new(listed);
            listed == path || matches!((canonical_path(listed), canonical_path(path)), (Ok(listed), Ok(path)) if listed == path)
        })
    });
    Ok(record.is_some_and(|record| {
        record.iter().any(|field| field == "detached") && record.contains(&reason)
    }))
}

fn git_path(repo: &str, option: &str) -> Result<PathBuf, String> {
    let path = line(checked(
        run(repo, &["rev-parse", "--path-format=absolute", option])?,
        "无法验证 Git 工作树路径",
    )?)?;
    canonical_path(Path::new(&path))
}

pub(crate) fn managed_worktree(repo: &str, path: &Path) -> Result<bool, String> {
    if !registered_worktree(repo, path)? {
        return Ok(false);
    }
    let registration = path.join(".git");
    if !std::fs::symlink_metadata(&registration).is_ok_and(|meta| meta.file_type().is_file()) {
        return Ok(false);
    }
    let workspace = path.to_str().ok_or("Git 文档工作树路径无效")?;
    let expected_root = canonical_path(path)?;
    let Ok(root) = repo_root(workspace) else {
        return Ok(false);
    };
    if Path::new(&root) != expected_root {
        return Ok(false);
    }
    let common = git_path(repo, "--git-common-dir")?;
    let actual_common = git_path(workspace, "--git-common-dir")?;
    let admin = git_path(workspace, "--git-dir")?;
    if common != actual_common || admin.parent() != Some(common.join("worktrees").as_path()) {
        return Ok(false);
    }
    let backlink =
        std::fs::read(admin.join("gitdir")).map_err(|e| format!("无法验证 Git 工作树登记：{e}"))?;
    let backlink = line(backlink)?;
    if canonical_path(Path::new(&backlink))? != canonical_path(&registration)? {
        return Ok(false);
    }
    let head = run(workspace, &["symbolic-ref", "--quiet", "HEAD"])?;
    Ok(head.status.code() == Some(1))
}

pub(crate) fn remove_worktree(repo: &str, path: &Path) -> Result<(), String> {
    if !path.exists() && !registered_worktree(repo, path)? {
        return Ok(());
    }
    if path.exists() && !managed_worktree(repo, path)? {
        return Err("只能清理 AI Workbench 创建且仍处于分离状态的 Git 文档工作树".into());
    }
    let mut command = git(repo);
    command
        .args(["worktree", "remove", "--force", "--force", "--"])
        .arg(path);
    checked(output(command)?, "无法清理 Git 文档工作树").map(|_| ())
}

pub(crate) fn publish_ref(
    repo: &str,
    branch: &str,
    expected: Option<&str>,
    sha: &str,
) -> Result<(), String> {
    let reference = branch_ref(repo, branch)?;
    commit_exists(repo, sha)?;
    if let Some(before) = expected {
        commit_exists(repo, before)?;
        if !is_ancestor(repo, before, sha)? {
            return Err("文档目标分支无法快进发布".into());
        }
    }
    ensure_target_available(repo, branch)?;
    let missing = "0".repeat(sha.len());
    let expected = expected.unwrap_or(&missing);
    checked(
        run(
            repo,
            &["update-ref", "--no-deref", &reference, sha, expected],
        )?,
        "文档目标分支已变化，发布未完成",
    )
    .map(|_| ())
}

pub(crate) fn push_ref(repo: &str, branch: &str, sha: &str) -> Result<(), String> {
    let reference = branch_ref(repo, branch)?;
    commit_exists(repo, sha)?;
    if target_tip(repo, branch)?.as_deref() != Some(sha) {
        return Err("本地文档目标分支已变化，请重新核对后再推送".into());
    }
    let refspec = format!("{sha}:{reference}");
    let out = run(
        repo,
        &[
            "push",
            "--no-follow-tags",
            "--recurse-submodules=no",
            "--",
            "origin",
            &refspec,
        ],
    )?;
    if out.status.success() {
        Ok(())
    } else {
        Err("Git 远端 origin 未接受文档提交，请检查连通性、凭据和远端分支状态".into())
    }
}

fn normalize_doc_dir_arg(doc_dir: &str) -> Result<String, String> {
    let trimmed = doc_dir.trim().trim_matches(|c| c == '/' || c == '\\');
    if trimmed.is_empty() || !safe_path(trimmed) {
        return Err("文档目录无效，无法提交".into());
    }
    Ok(trimmed.replace('\\', "/"))
}

pub(super) fn dirty_document_paths(repo: &str, doc_dir: &str) -> Result<BTreeSet<String>, String> {
    let dir = normalize_doc_dir_arg(doc_dir)?;
    let pathspec = format!(":(icase,top,literal){dir}");
    let status = checked(
        run(
            repo,
            &[
                "--no-literal-pathspecs",
                "--no-optional-locks",
                "status",
                "--porcelain",
                "-z",
                "--no-renames",
                "--untracked-files=all",
                "--",
                &pathspec,
            ],
        )?,
        "无法检查文档目录的本地改动",
    )?;
    nul_fields(&status)
        .map(|record| {
            let path = record
                .get(3..)
                .filter(|path| !path.is_empty())
                .ok_or("无法识别 Git 文档状态")?;
            std::str::from_utf8(path)
                .map(|path| path.trim_end_matches('/').to_owned())
                .map_err(|_| "Git 文档路径不是有效的 UTF-8".into())
        })
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct DeliveryBase {
    pub branch: String,
    head: String,
}

pub(super) fn delivery_base(repo: &str) -> Result<DeliveryBase, String> {
    let root = checked_repo_root(repo)?;
    let (_, branch) = inspect(&root)?;
    let reference = branch_ref(&root, &branch)?;
    Ok(DeliveryBase {
        head: resolve_commit(&root, &reference)?,
        branch,
    })
}

fn input(mut command: Command, bytes: &[u8], action: &str) -> Result<Vec<u8>, String> {
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{action}：{error}"))?;
    let mut child = child;
    let mut stdin = child.stdin.take().ok_or("Git 进程没有输入通道")?;
    let written = stdin.write_all(bytes);
    drop(stdin);
    let data = checked(
        child
            .wait_with_output()
            .map_err(|error| format!("{action}：{error}"))?,
        action,
    )?;
    written.map_err(|error| format!("{action}：{error}"))?;
    Ok(data)
}

struct TemporaryPath(PathBuf);

impl Drop for TemporaryPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Debug)]
pub(super) struct LocalDelivery {
    pub sha: String,
    pub index_warning: Option<String>,
}

fn delivery_ref(run_id: &str) -> Result<String, String> {
    if !ref_component(run_id) {
        return Err("Git 文档交付的任务 ID 无效".into());
    }
    Ok(format!("refs/ai-workbench/reverse-doc-delivery/{run_id}"))
}

pub(super) fn recover_delivery(
    repo: &str,
    run_id: &str,
    base: &DeliveryBase,
) -> Result<Option<String>, String> {
    let root = checked_repo_root(repo)?;
    let reference = delivery_ref(run_id)?;
    let sha = ref_tip(&root, &reference)?;
    if let Some(sha) = &sha {
        if resolve_commit(&root, &format!("{sha}^1"))? != base.head {
            return Err("Git 交付记录与本轮基线不一致，请核对本地文档提交".into());
        }
    }
    Ok(sha)
}

pub(super) fn clear_delivery(repo: &str, run_id: &str, sha: &str) -> Result<(), String> {
    let root = checked_repo_root(repo)?;
    let reference = delivery_ref(run_id)?;
    if ref_tip(&root, &reference)?.is_some() {
        checked(
            run(
                &root,
                &[
                    "-c",
                    "core.hooksPath=/dev/null",
                    "update-ref",
                    "--no-deref",
                    "-d",
                    &reference,
                    sha,
                ],
            )?,
            "无法移除已保存的 Git 交付记录",
        )?;
    }
    Ok(())
}

pub(super) fn commit_reviewed_docs(
    repo: &str,
    doc_dir: &str,
    base: &DeliveryBase,
    paths: &BTreeMap<String, Option<Vec<u8>>>,
    message: &str,
    run_id: &str,
    verify: impl Fn() -> Result<(), String>,
) -> Result<Option<LocalDelivery>, String> {
    let root = checked_repo_root(repo)?;
    let dir = normalize_doc_dir_arg(doc_dir)?;
    crate::git_merge::ensure_repo_clear(&root, "提交文档").map_err(|e| e.to_string())?;
    if paths.is_empty() {
        return Ok(None);
    }
    let index_file = line(checked(
        run(
            &root,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        )?,
        "无法定位 Git 暂存区",
    )?)?;
    let index_path = PathBuf::from(&index_file);
    let lock = PathBuf::from(format!("{index_file}.lock"));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock)
        .map_err(|error| format!("Git 暂存区正在使用，已暂停交付：{error}"))?;
    let _lock = TemporaryPath(lock);
    if delivery_base(&root)? != *base {
        return Err("文档仓分支或提交在本轮生成期间发生变化，已暂停交付".into());
    }
    let staged = run(
        &root,
        &[
            "diff",
            "--cached",
            "--quiet",
            "--no-ext-diff",
            &base.head,
            "--",
            &dir,
        ],
    )?;
    if staged.status.code() == Some(1) {
        return Err("文档目录出现外部暂存改动，已暂停交付".into());
    }
    checked(staged, "无法检查文档暂存区")?;
    let temporary = |label: &str| {
        TemporaryPath(index_path.with_extension(format!(
            "ai-workbench-{label}-{:032x}",
            rand::random::<u128>()
        )))
    };
    let tree_index = temporary("tree");
    let next_index = temporary("index");
    let index_git = |path: &Path| {
        let mut command = git(&root);
        command.env("GIT_INDEX_FILE", path);
        command
    };
    let mut read_tree = index_git(&tree_index.0);
    read_tree.args(["read-tree", &base.head]);
    checked(output(read_tree)?, "无法准备文档提交树")?;
    match std::fs::copy(&index_path, &next_index.0) {
        Ok(_) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut read_tree = index_git(&next_index.0);
            read_tree.args(["read-tree", "--empty"]);
            checked(output(read_tree)?, "无法准备暂存区")?;
        }
        Err(error) => return Err(format!("无法备份 Git 暂存区：{error}")),
    }
    let mut entries = Vec::new();
    let empty_oid = "0".repeat(base.head.len());
    let prefix = format!("{dir}/");
    for (path, content) in paths {
        if !crate::reverse_doc_model::relative_path(path)
            || !path.starts_with(&prefix)
            || !(path.to_ascii_lowercase().ends_with(".md")
                || (*path == format!("{dir}/index.html") && content.is_some()))
        {
            return Err(format!("质检交付路径无效：{path}"));
        }
        let mode = line(checked(
            run(
                &root,
                &["ls-tree", "--format=%(objectmode)", &base.head, "--", path],
            )?,
            "无法读取文档文件模式",
        )?)?;
        if mode.is_empty() && content.is_none() {
            continue;
        }
        let (mode, blob) = if let Some(content) = content {
            let mut hash = git(&root);
            hash.args(["hash-object", "-w", "--no-filters", "--stdin"]);
            let blob = line(input(hash, content, "无法写入已质检的文档对象")?)?;
            if !oid(&blob) {
                return Err("Git 返回了无效的文档对象 SHA".into());
            }
            (if mode == "100755" { "100755" } else { "100644" }, blob)
        } else {
            ("0", empty_oid.clone())
        };
        write!(entries, "{mode} {blob}\t{path}\0").map_err(|error| error.to_string())?;
    }
    for index in [&tree_index.0, &next_index.0] {
        let mut update = index_git(index);
        update.args(["update-index", "-z", "--index-info"]);
        input(update, &entries, "无法准备已质检文档的暂存项")?;
    }
    let mut write_tree = index_git(&tree_index.0);
    write_tree.arg("write-tree");
    let tree = line(checked(output(write_tree)?, "无法写入文档提交树")?)?;
    validate_document_tree(&root, &base.head, &tree, &dir)?;
    let changes = checked(
        run(
            &root,
            &[
                "diff-tree",
                "--no-commit-id",
                "--no-renames",
                "--name-only",
                "-r",
                "-z",
                &base.head,
                &tree,
                "--",
            ],
        )?,
        "无法核对待交付的文档路径",
    )?;
    if nul_fields(&changes)
        .any(|path| !std::str::from_utf8(path).is_ok_and(|path| paths.contains_key(path)))
    {
        return Err("Git 文档提交包含质检范围外的路径，已暂停交付".into());
    }
    let parent_tree = format!("{}^{{tree}}", base.head);
    if line(checked(
        run(&root, &["rev-parse", &parent_tree])?,
        "无法读取文档提交基线",
    )?)? == tree
    {
        verify()?;
        return Ok(None);
    }
    let sha = line(checked(
        run(
            &root,
            &["commit-tree", &tree, "-p", &base.head, "-m", message],
        )?,
        "无法创建文档提交",
    )?)?;
    commit_exists(&root, &sha)?;
    verify()?;
    let reference = branch_ref(&root, &base.branch)?;
    if delivery_base(&root)? != *base {
        return Err("文档仓分支或提交已变化，已暂停交付".into());
    }
    let marker = delivery_ref(run_id)?;
    let transaction = format!(
        "start\nupdate {reference} {sha} {}\ncreate {marker} {sha}\nprepare\ncommit\n",
        base.head,
    );
    let mut update = git(&root);
    update.args([
        "-c",
        "core.hooksPath=/dev/null",
        "update-ref",
        "--no-deref",
        "-m",
        message,
        "--stdin",
    ]);
    input(
        update,
        transaction.as_bytes(),
        "文档仓提交已变化，无法更新分支",
    )?;
    let index_warning = std::fs::rename(&next_index.0, &index_path)
        .err()
        .map(|error| format!("无法刷新文档暂存区，请核对 Git 状态：{error}"));
    Ok(Some(LocalDelivery { sha, index_warning }))
}

pub(super) fn push_reviewed_commit(
    repo: &str,
    base: &DeliveryBase,
    sha: &str,
) -> Result<(), String> {
    let root = checked_repo_root(repo)?;
    let local = branch_ref(&root, &base.branch)?;
    if target_tip(&root, &base.branch)?.as_deref() != Some(sha)
        || resolve_commit(&root, &format!("{sha}^1"))? != base.head
    {
        return Err("本地文档分支已变化，请核对后手动推送".into());
    }
    let remote = config_one(&root, &format!("branch.{}.remote", base.branch))?
        .unwrap_or_else(|| "origin".into());
    let reference = config_one(&root, &format!("branch.{}.merge", base.branch))?.unwrap_or(local);
    let branch = reference
        .strip_prefix("refs/heads/")
        .ok_or("文档分支的上游没有指向命名分支")?;
    branch_ref(&root, branch)?;
    if remote == "." {
        return Err("文档分支的上游是本地分支，未配置可推送的远端".into());
    }
    let urls = run(
        &root,
        &["remote", "get-url", "--push", "--all", "--", &remote],
    )?;
    if !urls.status.success() {
        return Err("没有配置可推送的远端，请核对后手动推送".into());
    }
    let urls = line(urls.stdout)?;
    if urls.is_empty() || urls.lines().count() != 1 {
        return Err("推送地址不唯一，无法安全自动推送".into());
    }
    let advertised = run(
        &root,
        &[
            "ls-remote",
            "--exit-code",
            "--refs",
            "--",
            &urls,
            &reference,
        ],
    )?;
    if !advertised.status.success() {
        return Err("无法确认远端分支的当前提交，请核对后手动推送".into());
    }
    let advertised = line(advertised.stdout)?;
    if advertised == format!("{sha}\t{reference}") {
        return Ok(());
    }
    if advertised != format!("{}\t{reference}", base.head) {
        return Err("推送可能包含本轮以外的提交或远端历史已变化，请核对后手动推送".into());
    }
    let lease = format!("--force-with-lease={reference}:{}", base.head);
    let refspec = format!("{sha}:{reference}");
    let out = run(
        &root,
        &[
            "push",
            "--no-follow-tags",
            "--recurse-submodules=no",
            "--no-verify",
            &lease,
            "--",
            &urls,
            &refspec,
        ],
    )?;
    if !out.status.success() {
        return Err("远端分支已变化或拒绝本轮文档提交，请核对后手动推送".into());
    }
    Ok(())
}

fn literal_diff(
    repo: &str,
    before: Option<&str>,
    head: &str,
    path: &str,
    limit: usize,
) -> Result<String, String> {
    if !safe_path(path) {
        return Err("Git 差异文件路径无效".into());
    }
    let after_blob = tree_blob(repo, head, path)?;
    let before_blob = before
        .map(|base| tree_blob(repo, base, path))
        .transpose()?
        .flatten();
    if after_blob == before_blob {
        return Ok(String::new());
    }
    let mut reader = BlobReader::new(repo)?;
    for blob in [&after_blob, &before_blob].into_iter().flatten() {
        if reader.text(blob)?.is_none() {
            return Ok(String::new());
        }
    }
    // Explicitly skip entries whose other side is a symlink or gitlink at this exact path.
    for (revision, blob) in [(Some(head), &after_blob), (before, &before_blob)] {
        if let Some(revision) = revision {
            if blob.is_none()
                && tree_candidates(repo, revision, Some(path))?
                    .paths
                    .contains_key(path)
            {
                return Ok(String::new());
            }
        }
    }
    // Exclude descendants even when this exact path changes between a file and a directory.
    let include = format!(":(literal){path}");
    let exclude = format!(":(exclude,literal){path}/");
    let mut args = match before {
        Some(_) => vec!["--no-literal-pathspecs", "diff"],
        None => vec![
            "--no-literal-pathspecs",
            "diff-tree",
            "--root",
            "-r",
            "-p",
            "--no-commit-id",
        ],
    };
    args.extend([
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--no-color",
        "--no-relative",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]);
    if let Some(base) = before {
        args.push(base);
    }
    args.extend([head, "--", &include, &exclude]);
    let out = run(repo, &args)?;
    let bytes = checked(out, "无法读取 Git 文件差异")?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncate_utf8(&mut text, limit) {
        text.push_str("\n[Git diff truncated]\n");
    }
    Ok(text)
}

pub(crate) fn file_diff(repo: &str, base: &str, head: &str, path: &str) -> Result<String, String> {
    commit_exists(repo, base)?;
    commit_exists(repo, head)?;
    literal_diff(repo, Some(base), head, path, MAX_DIFF_BYTES)
}

/// A commit selected from the pinned history is compared with its first parent.
/// An explicit incremental base compares both fixed tips instead.
pub(crate) fn scene_diff(
    repo: &str,
    before: Option<&str>,
    head: &str,
    path: &str,
) -> Result<String, String> {
    if !eligible_path(path, None) || !oid(head) || before.is_some_and(|sha| !oid(sha)) {
        return Err("差异路径或版本无效".into());
    }
    if let Some(base) = before {
        return literal_diff(repo, Some(base), head, path, MAX_DIFF_BYTES);
    }
    let row = line(checked(
        run(repo, &["rev-list", "--parents", "-1", head])?,
        "无法读取提交的父版本",
    )?)?;
    literal_diff(
        repo,
        row.split_ascii_whitespace().nth(1),
        head,
        path,
        MAX_DIFF_BYTES,
    )
}

/// A single-file tool query should not enumerate the entire source tree.
pub(crate) fn scene_text(repo: &str, sha: &str, path: &str) -> Result<String, String> {
    if !eligible_path(path, None) || !oid(sha) {
        return Err("文件路径或版本无效".into());
    }
    let blob = tree_blob(repo, sha, path)?.ok_or("指定版本没有此普通文件")?;
    BlobReader::new(repo)?
        .text(&blob)?
        .ok_or_else(|| "需要不超过 8 MiB 的 UTF-8 文本".into())
}

pub(crate) fn history_evidence(
    repo: &str,
    commits: &[String],
    files: &[String],
    limit: usize,
) -> Result<String, String> {
    if commits.is_empty() || files.is_empty() || limit == 0 {
        return Ok(String::new());
    }
    if commits.iter().any(|sha| !oid(sha)) {
        return Err("Git 历史证据需要完整提交 SHA".into());
    }
    let files: BTreeSet<&str> = files
        .iter()
        .map(String::as_str)
        .filter(|path| eligible_path(path, None))
        .collect();
    if files.is_empty() {
        return Ok(String::new());
    }
    let mut argv = vec![
        "log",
        "--no-walk=unsorted",
        "--stdin",
        "--root",
        "--full-history",
        "--diff-merges=first-parent",
        "--no-decorate",
        "--no-show-signature",
        "--no-notes",
        "--no-renames",
        "--name-only",
        "-z",
        "--format=tformat:%x00%H%x00%P%x00%cI %s",
        "--",
    ];
    argv.extend(files.iter().copied());
    let output = checked(with_commits(repo, &argv, commits)?, "无法读取 Git 历史证据")?;
    let mut fields = nul_fields(&output).peekable();
    let mut text = String::new();
    let limit = limit.min(MAX_DIFF_BYTES);
    let note = "\n（后续历史证据超出上限）\n";
    let budget = limit.saturating_sub(note.len());
    while let Some(marker) = fields.next() {
        if !marker.is_empty() {
            return Err("Git 历史证据格式无效".into());
        }
        let Some(sha) = fields.next() else {
            break;
        };
        let sha = std::str::from_utf8(sha).map_err(|_| "Git 历史证据 SHA 无效")?;
        let parents = fields.next().ok_or("Git 历史证据缺少父节点")?;
        let parents = std::str::from_utf8(parents).map_err(|_| "Git 历史证据父节点无效")?;
        let mut parents = parents.split_ascii_whitespace();
        let parent = parents.next();
        let merge = parents.next().is_some();
        let subject = fields.next().ok_or("Git 历史证据缺少提交信息")?;
        if !oid(sha) || parent.is_some_and(|id| !oid(id)) {
            return Err("Git 历史证据 SHA 无效".into());
        }
        let mut first_path = true;
        let mut added_header = false;
        while fields.peek().is_some_and(|field| !field.is_empty()) {
            let candidate = fields.next().unwrap();
            let candidate = if first_path {
                first_path = false;
                candidate.strip_prefix(b"\n").unwrap_or(candidate)
            } else {
                candidate
            };
            let Ok(path) = std::str::from_utf8(candidate) else {
                continue;
            };
            if !files.contains(path) {
                continue;
            }
            if !added_header {
                let mut subject = String::from_utf8_lossy(subject).into_owned();
                truncate_utf8(&mut subject, 512);
                let scope = if merge {
                    "（合并提交，仅与第一父提交比较）"
                } else {
                    ""
                };
                text.push_str(&format!("\n提交 {sha}{scope}\n{subject}\n"));
                added_header = true;
            }
            let available = budget.saturating_sub(text.len());
            if available == 0 {
                truncate_utf8(&mut text, budget);
                text.push_str(note);
                truncate_utf8(&mut text, limit);
                return Ok(text);
            }
            let patch = literal_diff(repo, parent, sha, path, available)?;
            if !patch.is_empty() {
                text.push_str(&format!("\n{path}\n{patch}"));
            }
            if text.len() > budget {
                truncate_utf8(&mut text, budget);
                text.push_str(note);
                truncate_utf8(&mut text, limit);
                return Ok(text);
            }
        }
    }
    Ok(text)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Repo(std::path::PathBuf);

    impl Repo {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "workbench-reverse-doc-git-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            let repo = Self(path);
            repo.git(&["init", "-b", "main"]);
            repo.git(&["config", "user.name", "Evidence Test"]);
            repo.git(&["config", "user.email", "evidence@example.test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }

        fn git(&self, args: &[&str]) -> String {
            self.git_inner(args, None)
        }

        fn git_inner(&self, args: &[&str], date: Option<&str>) -> String {
            let mut command = Command::new("git");
            command.args(args).current_dir(&self.0);
            if let Some(date) = date {
                command.env("GIT_COMMITTER_DATE", date);
                command.env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z");
            }
            let out = command.output().unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        }

        fn write(&self, path: &str, text: impl AsRef<[u8]>) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn commit(&self, label: &str, date: Option<&str>) -> String {
            self.git(&["add", "-A"]);
            self.git_inner(&["commit", "-m", label], date);
            self.git(&["rev-parse", "HEAD"])
        }

        fn source(&self) -> Source {
            Source {
                path: self.path().to_owned(),
                branch: "main".into(),
            }
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn baseline_reads_only_eligible_tracked_regular_text() {
        let repo = Repo::new();
        repo.write("src/普通 file.rs", "pub fn stable() {}\n");
        repo.write("src/bytes.rs", b"data\0bytes\n");
        repo.write("manual/updates/a.md", "Generated");
        repo.write(".env.local", "TOKEN=local");
        repo.write("vendor/project/lib.ts", "export const x = 1;");
        repo.commit("initial", None);
        let oid = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{oid},src/third-party"),
        ]);
        let blob = repo.git(&["rev-parse", "HEAD:src/普通 file.rs"]);
        repo.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{blob},linked.rs"),
        ]);
        repo.git(&["commit", "-m", "non-regular modes"]);
        // Index-only symlink/gitlink entries leave the worktree "dirty" on Windows;
        // this test targets baseline filtering, so pin HEAD without resolve_source.
        let snapshot = SourceSnapshot {
            path: repo.path().to_owned(),
            branch: "main".into(),
            sha: repo.git(&["rev-parse", "HEAD"]),
        };
        repo.write("src/普通 file.rs", "not committed");
        repo.write("src/untracked.rs", "ignored");
        let evidence = baseline(&snapshot, Some("manual")).unwrap();
        assert_eq!(evidence.files, ["src/普通 file.rs"]);
        assert_eq!(evidence.skipped, 6);
        let contents = source_file(&snapshot, "src/普通 file.rs", 7)
            .unwrap()
            .unwrap();
        assert_eq!(contents.text, "pub fn ");
        assert!(contents.truncated);
        assert!(source_file(&snapshot, ".env.local", 100).unwrap().is_none());
        assert!(source_file(&snapshot, "src/bytes.rs", 100)
            .unwrap()
            .is_none());
    }

    #[test]
    fn batched_file_reads_keep_literal_paths_order_and_individual_limits() {
        let repo = Repo::new();
        repo.write("src/[demo].rs", "甲乙丙\n");
        repo.write("src/d.rs", "unrelated pattern match\n");
        repo.write(".env.local", "PRIVATE_KEY=skip\n");
        repo.commit("fixed files", None);
        let snapshot = resolve_source(&repo.source()).unwrap();
        repo.write("src/[demo].rs", "live unrelated\n");
        let paths =
            ["missing.md", "src/[demo].rs", ".env.local", "src/[demo].rs"].map(str::to_owned);
        let files = source_files(&snapshot, &paths, &[100, 4, 100, 100]).unwrap();
        assert!(files[0].is_none());
        assert_eq!(files[1].as_ref().unwrap().text, "甲");
        assert!(files[1].as_ref().unwrap().truncated);
        assert!(files[2].is_none());
        assert_eq!(files[3].as_ref().unwrap().text, "甲乙丙\n");
        assert!(!files[3].as_ref().unwrap().truncated);
        assert!(source_files(&snapshot, &paths, &[]).is_err());
    }

    #[test]
    fn pinned_project_queries_ignore_checkout_and_keep_paged_commit_ids() {
        let repo = Repo::new();
        repo.write("source.rs", "first\nsecond\n");
        let start = repo.commit("initial", None);
        repo.write("source.rs", "first\nmodified\n");
        let middle = repo.commit("edit", None);
        repo.write("source.rs", "published\nmodified\n");
        let end = repo.commit("publish", None);
        repo.git(&["checkout", "--detach", &start]);
        assert_eq!(
            scene_text(repo.path(), &end, "source.rs").unwrap(),
            "published\nmodified\n"
        );
        assert!(scene_text(repo.path(), &end, "../source.rs").is_err());
        assert!(scene_text(repo.path(), "HEAD", "source.rs").is_err());
        let diff = scene_diff(repo.path(), None, &end, "source.rs").unwrap();
        assert!(diff.contains("+published") && !diff.contains("+modified"));
        let all = scene_diff(repo.path(), Some(&start), &end, "source.rs").unwrap();
        assert!(all.contains("+published") && all.contains("+modified"));
        let rows = history_page(repo.path(), &[middle.clone(), end.clone()]).unwrap();
        assert_eq!(rows[0]["sha"], middle);
        assert_eq!(rows[0]["subject"], "edit");
        assert_eq!(rows[1]["sha"], end);
    }

    #[test]
    fn incremental_includes_walked_commits_and_deleted_paths() {
        let repo = Repo::new();
        repo.write("src/stable.rs", "same");
        repo.write("src/deleted.rs", "old");
        let baseline = repo.commit("initial", None);
        repo.write("src/temporary.rs", "short-lived");
        let middle = repo.commit("middle", None);
        fs::remove_file(repo.0.join("src/temporary.rs")).unwrap();
        fs::remove_file(repo.0.join("src/deleted.rs")).unwrap();
        let head = repo.commit("last", None);
        let snapshot = resolve_source(&repo.source()).unwrap();
        let evidence = incremental(&snapshot, &baseline, None).unwrap();
        assert_eq!(evidence.files, ["src/deleted.rs", "src/temporary.rs"]);
        assert_eq!(evidence.commits, [head, middle.clone()]);
        assert!(incremental(&snapshot, "HEAD", None).is_err());
        assert!(incremental(&snapshot, &"f".repeat(40), None).is_err());
        repo.git(&["reset", "--hard", &baseline]);
        let new_history = resolve_source(&repo.source()).unwrap();
        assert!(incremental(&new_history, &middle, None).is_err());
    }

    #[test]
    fn backfill_counts_local_committer_day_and_merge_resolution() {
        let repo = Repo::new();
        repo.write("shared.rs", "base\n");
        let start = chrono::NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        let at = |day| {
            use chrono::TimeZone;
            Local
                .with_ymd_and_hms(2026, 11, day, 12, 0, 0)
                .single()
                .unwrap()
                .to_rfc3339()
        };
        let baseline = repo.commit("initial", Some(&at(26)));
        repo.git(&["switch", "-c", "side"]);
        repo.write("shared.rs", "side\n");
        repo.commit("side", Some(&at(28)));
        repo.git(&["switch", "main"]);
        repo.write("shared.rs", "main\n");
        let main = repo.commit("main", Some(&at(28)));
        let tree = repo.git(&["rev-parse", &format!("{main}^{{tree}}")]);
        let merge = repo.git_inner(
            &[
                "commit-tree",
                &tree,
                "-p",
                &main,
                "-p",
                "side",
                "-m",
                "merge",
            ],
            Some(&at(27)),
        );
        repo.git(&["reset", "--hard", &merge]);
        let snapshot = resolve_source(&repo.source()).unwrap();
        let evidence = backfill(&snapshot, start, start, None).unwrap();
        assert_eq!(evidence.commits, [merge]);
        assert_eq!(evidence.files, ["shared.rs"]);
        assert_eq!(
            incremental(&snapshot, &baseline, None)
                .unwrap()
                .commits
                .len(),
            3
        );
        assert!(date_range("2026-11-28", "2026-11-27").is_err());
        assert!(date_range("2026-02-30", "2026-03-01").is_err());
        assert_eq!(
            date_range("2026-11-27", "2026-11-27").unwrap(),
            (start, start)
        );
    }

    #[test]
    fn lookback_commits_keeps_recent_local_days_and_skips_older_history() {
        let repo = Repo::new();
        repo.write("src/lib.rs", "old\n");
        let at = |day| {
            use chrono::TimeZone;
            Local
                .with_ymd_and_hms(2026, 12, day, 12, 0, 0)
                .single()
                .unwrap()
                .to_rfc3339()
        };
        repo.commit("old", Some(&at(10)));
        repo.write("src/lib.rs", "recent\n");
        let recent = repo.commit("recent", Some(&at(16)));
        let snapshot = resolve_source(&repo.source()).unwrap();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        assert_eq!(lookback_commits(&snapshot, 7, today).unwrap(), [recent]);
        assert!(lookback_commits(&snapshot, 3, today).unwrap().is_empty());
    }

    fn tracked_clone(upstream: &Repo) -> (Repo, Source) {
        let repo = Repo::new();
        repo.git(&["remote", "add", "other", upstream.path()]);
        repo.git(&["fetch", "other"]);
        repo.git(&["switch", "-C", "tracked", "other/main"]);
        repo.git(&["branch", "--set-upstream-to=other/main", "tracked"]);
        let mut source = repo.source();
        source.branch = "tracked".into();
        (repo, source)
    }

    #[test]
    fn resolve_source_fast_forwards_clean_worktree_to_upstream() {
        let upstream = Repo::new();
        upstream.write("src/lib.rs", "old");
        let old = upstream.commit("old", None);
        let (repo, source) = tracked_clone(&upstream);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), old);
        upstream.write("src/lib.rs", "new");
        let new = upstream.commit("new", None);
        let snapshot = resolve_source(&source).unwrap();
        assert_eq!(snapshot.sha, new);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), new);
        assert_eq!(repo.git(&["rev-parse", "other/main"]), new);
        assert_eq!(
            fs::read_to_string(repo.0.join("src/lib.rs")).unwrap(),
            "new"
        );
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn resolve_source_rejects_a_former_nested_repo_before_fetching_parent() {
        let upstream = Repo::new();
        upstream.write("nested/lib.rs", "old");
        let old = upstream.commit("old", None);
        let (parent, mut source) = tracked_clone(&upstream);
        source.path = parent.0.join("nested").to_str().unwrap().to_owned();
        upstream.write("nested/lib.rs", "new");
        upstream.commit("new", None);

        let error = resolve_source(&source).unwrap_err();
        assert!(error.contains("根目录"), "{error}");
        assert_eq!(parent.git(&["rev-parse", "other/main"]), old);
        assert_eq!(parent.git(&["rev-parse", "HEAD"]), old);
    }

    #[test]
    fn resolve_source_rejects_dirty_worktree() {
        let upstream = Repo::new();
        upstream.write("src/lib.rs", "old");
        upstream.commit("old", None);
        let (repo, source) = tracked_clone(&upstream);
        repo.write("src/lib.rs", "dirty");
        let err = resolve_source(&source).unwrap_err();
        assert!(err.contains("未提交改动"), "{err}");
        assert!(worktree_dirty(repo.path()).unwrap());
    }

    #[test]
    fn resolve_source_rejects_diverged_history() {
        let upstream = Repo::new();
        upstream.write("src/lib.rs", "base");
        let base = upstream.commit("base", None);
        let (repo, source) = tracked_clone(&upstream);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), base);
        upstream.write("src/lib.rs", "upstream");
        upstream.commit("upstream", None);
        repo.write("src/lib.rs", "local");
        repo.commit("local", None);
        let err = resolve_source(&source).unwrap_err();
        assert!(err.contains("分叉") || err.contains("领先"), "{err}");
    }

    #[test]
    fn resolve_source_without_upstream_keeps_local_tip() {
        let repo = Repo::new();
        repo.write("src/lib.rs", "only");
        let tip = repo.commit("only", None);
        let snapshot = resolve_source(&repo.source()).unwrap();
        assert_eq!(snapshot.sha, tip);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), tip);
    }

    #[test]
    fn fixed_source_uses_configured_branch_and_preserves_local_edits() {
        let repo = Repo::new();
        repo.write("src/lib.rs", "published");
        let sha = repo.commit("main", None);
        repo.git(&["switch", "-c", "other"]);
        repo.write("src/lib.rs", "different");
        let tip = repo.commit("other", None);
        repo.write("src/lib.rs", "uncommitted");
        let snapshot = resolve_pinned_source(&repo.source()).unwrap();
        assert_eq!(snapshot.sha, sha);
        assert_eq!(
            source_file(&snapshot, "src/lib.rs", 1024)
                .unwrap()
                .unwrap()
                .text,
            "published"
        );
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), tip);
        assert_eq!(
            fs::read_to_string(repo.0.join("src/lib.rs")).unwrap(),
            "uncommitted"
        );
    }

    #[test]
    fn fixed_source_can_follow_upstream_without_touching_dirty_checkout() {
        let upstream = Repo::new();
        upstream.write("src/lib.rs", "old");
        let old = upstream.commit("old", None);
        let (repo, source) = tracked_clone(&upstream);
        repo.write("src/lib.rs", "staged");
        repo.git(&["add", "src/lib.rs"]);
        repo.write("src/lib.rs", "unstaged");
        repo.write("src/new.rs", "untracked");
        let original = repo.git(&["status", "--porcelain"]);
        upstream.write("src/lib.rs", "new");
        let new = upstream.commit("new", None);

        assert_eq!(resolve_pinned_source(&source).unwrap().sha, new);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), old);
        assert_eq!(repo.git(&["show", ":src/lib.rs"]), "staged");
        assert_eq!(
            fs::read_to_string(repo.0.join("src/lib.rs")).unwrap(),
            "unstaged"
        );
        assert_eq!(
            fs::read_to_string(repo.0.join("src/new.rs")).unwrap(),
            "untracked"
        );
        assert_eq!(repo.git(&["status", "--porcelain"]), original);
    }

    #[test]
    fn resolve_source_rejects_wrong_branch() {
        let repo = Repo::new();
        repo.write("src/lib.rs", "main");
        repo.commit("main", None);
        repo.git(&["switch", "-c", "other"]);
        let err = resolve_source(&repo.source()).unwrap_err();
        assert!(err.contains("当前分支"), "{err}");
        assert!(err.contains("main"), "{err}");
    }

    #[test]
    fn publication_checks_worktrees_and_compares_expected_ref() {
        let repo = Repo::new();
        repo.write("file.md", "old");
        let old = repo.commit("old", None);
        repo.write("file.md", "new");
        let new = repo.commit("new", None);
        let path = repo.0.join("checkout");
        repo.git(&[
            "worktree",
            "add",
            "-b",
            "docs",
            path.to_str().unwrap(),
            &old,
        ]);
        assert!(!managed_worktree(repo.path(), &path).unwrap());
        assert!(ensure_target_available(repo.path(), "main").is_err());
        assert!(publish_ref(repo.path(), "docs", Some(&old), &new).is_err());
        #[cfg(windows)]
        assert!(publish_ref(repo.path(), "DOCS", Some(&old), &new).is_err());
        assert!(remove_worktree(repo.path(), &path).is_err());
        repo.git(&["worktree", "remove", path.to_str().unwrap()]);
        assert!(publish_ref(repo.path(), "docs", Some(&new), &new).is_err());
        publish_ref(repo.path(), "docs", Some(&old), &new).unwrap();
        assert_eq!(target_tip(repo.path(), "docs").unwrap(), Some(new.clone()));
        assert!(publish_ref(repo.path(), "docs", Some(&new), &old).is_err());
        assert!(publish_ref(repo.path(), "docs", None, &new).is_err());
        add_worktree(repo.path(), &path, &old).unwrap();
        assert!(managed_worktree(repo.path(), &path).unwrap());
        #[cfg(windows)]
        {
            let forward = path.to_str().unwrap().replace('\\', "/");
            assert!(managed_worktree(repo.path(), Path::new(&forward)).unwrap());
        }
        assert_eq!(fs::read_to_string(path.join("file.md")).unwrap(), "old");
        let parked = repo.0.join("parked");
        fs::rename(&path, &parked).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(!managed_worktree(repo.path(), &path).unwrap());
        assert!(remove_worktree(repo.path(), &path).is_err());
        fs::remove_dir(&path).unwrap();
        fs::rename(&parked, &path).unwrap();
        fs::write(path.join("file.md"), "owned draft").unwrap();
        remove_worktree(repo.path(), &path).unwrap();
        assert!(!path.exists());
        assert!(!managed_worktree(repo.path(), &path).unwrap());
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), new);
    }

    #[test]
    fn pins_survive_source_branch_updates_and_are_idempotent() {
        let repo = Repo::new();
        repo.write("tracked.rs", "v1");
        let old = repo.commit("old", None);
        let first = resolve_source(&repo.source()).unwrap();
        pin_source(&first, "run_1", 0).unwrap();
        pin_source(&first, "run_1", 0).unwrap();
        repo.write("tracked.rs", "v2");
        let new = repo.commit("new", None);
        let second = resolve_source(&repo.source()).unwrap();
        let reference = "refs/ai-workbench/reverse-doc/run_1/0";
        assert_eq!(repo.git(&["rev-parse", reference]), old);
        let cursor = "refs/ai-workbench/reverse-doc-cursors/project_1";
        maintain_source_cursor(&first, "project_1").unwrap();
        assert_eq!(repo.git(&["rev-parse", cursor]), old);
        maintain_source_cursor(&second, "project_1").unwrap();
        assert_eq!(repo.git(&["rev-parse", cursor]), new);
        assert!(pin_source(&second, "run_1", 0).is_err());
        assert!(unpin_source(&second, "run_1", 0).is_err());
        unpin_source(&first, "run_1", 0).unwrap();
        unpin_source(&first, "run_1", 0).unwrap();
        assert_eq!(repo.git(&["for-each-ref", reference]), "");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), new);
    }

    #[test]
    fn generated_documents_alone_report_no_eligible_files() {
        let repo = Repo::new();
        repo.write("manual/README.md", "first");
        let old = repo.commit("first", None);
        repo.write("manual/updates/2026-11-27.md", "update");
        let new = repo.commit("update", None);
        let snapshot = resolve_source(&repo.source()).unwrap();
        let evidence = baseline(&snapshot, Some("manual")).unwrap();
        assert!(evidence.files.is_empty());
        assert_eq!(evidence.skipped, 2);
        let evidence = incremental(&snapshot, &old, Some("manual")).unwrap();
        assert!(evidence.files.is_empty());
        assert_eq!(evidence.skipped, 1);
        assert_eq!(evidence.commits, [new.clone()]);
    }

    #[test]
    fn document_tree_rejects_hidden_staged_change_and_new_links() {
        let repo = Repo::new();
        repo.write("code.rs", "initial\n");
        repo.write("docs/guide.md", "old\n");
        let old = repo.commit("old", None);

        repo.write("code.rs", "outside change\n");
        repo.git(&["add", "--", "code.rs"]);
        repo.write("code.rs", "initial\n");
        assert_eq!(repo.git(&["diff", "HEAD", "--name-only"]), "");
        let tree = repo.git(&["write-tree"]);
        assert!(validate_document_tree(repo.path(), &old, &tree, "docs")
            .unwrap_err()
            .contains("code.rs"));

        repo.git(&["reset", "--", "code.rs"]);
        repo.write("docs/guide.md", "new\n");
        repo.git(&["add", "--", "docs/guide.md"]);
        let tree = repo.git(&["write-tree"]);
        validate_document_tree(repo.path(), &old, &tree, "docs").unwrap();
        let blob = repo.git(&["rev-parse", "HEAD:code.rs"]);
        repo.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{blob},docs/link.md"),
        ]);
        let tree = repo.git(&["write-tree"]);
        assert!(validate_document_tree(repo.path(), &old, &tree, "docs")
            .unwrap_err()
            .contains("不是普通文件"));
    }

    #[test]
    fn scoped_diff_and_exact_push() {
        let repo = Repo::new();
        repo.write("[demo].md", "target-old\n");
        repo.write("d.md", "other-old\n");
        let old = repo.commit("old", None);
        repo.write("[demo].md", "target-new\n");
        repo.write("d.md", "other-new\n");
        let new = repo.commit("new", None);
        let patch = file_diff(repo.path(), &old, &new, "[demo].md").unwrap();
        assert!(patch.contains("+target-new"));
        assert!(!patch.contains("other-new"));
        assert!(file_diff(repo.path(), &old, &new, ".").is_err());

        let history = history_evidence(
            repo.path(),
            &[new.clone(), old.clone()],
            &["[demo].md".into()],
            4096,
        )
        .unwrap();
        assert!(history.contains(&new));
        assert!(history.contains(&old));
        assert!(history.contains("+target-old"));
        assert!(history.contains("+target-new"));
        assert!(!history.contains("other-old"));
        assert!(!history.contains("other-new"));
        let limited =
            history_evidence(repo.path(), &[new.clone()], &["[demo].md".into()], 100).unwrap();
        assert!(limited.contains("超出上限"));
        assert!(limited.len() <= 100);

        fs::remove_file(repo.0.join("[demo].md")).unwrap();
        repo.write("[demo].md/unrelated.txt", "unrelated directory content");
        let directory = repo.commit("file to directory", None);
        let patch = file_diff(repo.path(), &new, &directory, "[demo].md").unwrap();
        assert!(patch.contains("-target-new"));
        assert!(!patch.contains("unrelated directory content"));

        let remote = Repo::new();
        repo.git(&["remote", "add", "origin", remote.path()]);
        publish_ref(repo.path(), "docs", None, &old).unwrap();
        assert!(push_ref(repo.path(), "docs", &new).is_err());
        push_ref(repo.path(), "docs", &old).unwrap();
        assert_eq!(
            target_tip(remote.path(), "docs").unwrap(),
            Some(old.clone())
        );
        publish_ref(repo.path(), "docs", Some(&old), &new).unwrap();
        push_ref(repo.path(), "docs", &new).unwrap();
        assert_eq!(target_tip(remote.path(), "docs").unwrap(), Some(new));
    }

    #[test]
    fn stale_document_repo_cannot_commit_changes_in_its_parent() {
        let parent = Repo::new();
        parent.write("nested/README.md", "service");
        parent.write("doc/index.md", "original");
        let old = parent.commit("original", None);
        parent.write("doc/index.md", "local edits");
        let nested = parent.0.join("nested");
        let base = delivery_base(parent.path()).unwrap();
        let paths = BTreeMap::from([("doc/index.md".into(), Some(b"local edits".to_vec()))]);
        let result = commit_reviewed_docs(
            nested.to_str().unwrap(),
            "doc",
            &base,
            &paths,
            "docs",
            "run-a",
            || Ok(()),
        );
        assert!(result.unwrap_err().contains("根目录"));
        assert_eq!(parent.git(&["rev-parse", "HEAD"]), old);
        assert_eq!(parent.git(&["diff", "--cached", "--name-only"]), "");
    }

    #[test]
    fn delivery_commits_reviewed_bytes_and_preserves_unrelated_changes() {
        let repo = Repo::new();
        repo.write("doc/readme.md", "base\n");
        repo.write("doc/old.md", "delete\n");
        repo.write("doc/index.html", "old portal");
        repo.write("src/app.rs", "fn main() {}\n");
        repo.commit("base", None);
        let base = delivery_base(repo.path()).unwrap();
        assert!(commit_reviewed_docs(
            repo.path(),
            "doc",
            &base,
            &BTreeMap::new(),
            "docs: noop",
            "run-a",
            || Ok(())
        )
        .unwrap()
        .is_none());

        repo.git(&["config", "core.autocrlf", "true"]);
        repo.write("doc/readme.md", "updated\r\n");
        repo.write("doc/updates/day.md", "host log\n");
        repo.write("doc/index.html", "reviewed portal");
        fs::remove_file(repo.0.join("doc/old.md")).unwrap();
        repo.write("src/app.rs", "fn main() { /* dirty */ }\n");
        repo.git(&["add", "--", "src/app.rs"]);
        let expected_staged = repo.git(&["diff", "--cached", "--binary"]);
        let paths = BTreeMap::from([
            ("doc/readme.md".into(), Some(b"updated\r\n".to_vec())),
            ("doc/index.html".into(), Some(b"reviewed portal".to_vec())),
            ("doc/old.md".into(), None),
            ("doc/updates/day.md".into(), Some(b"host log\n".to_vec())),
        ]);
        let commit = commit_reviewed_docs(
            repo.path(),
            "doc",
            &base,
            &paths,
            "docs: only docs",
            "run-a",
            || Ok(()),
        )
        .unwrap()
        .expect("doc commit");
        assert_eq!(commit.index_warning, None);
        let sha = commit.sha;
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), sha);
        assert_eq!(
            recover_delivery(repo.path(), "run-a", &base)
                .unwrap()
                .as_deref(),
            Some(sha.as_str())
        );
        clear_delivery(repo.path(), "run-a", &sha).unwrap();
        assert_eq!(recover_delivery(repo.path(), "run-a", &base).unwrap(), None);
        let show = repo.git(&["show", "--name-only", "--pretty=format:", &sha]);
        assert_eq!(
            show.lines().collect::<Vec<_>>(),
            [
                "doc/index.html",
                "doc/old.md",
                "doc/readme.md",
                "doc/updates/day.md"
            ]
        );
        assert_eq!(
            repo.git(&["show", "HEAD:doc/index.html"]),
            "reviewed portal"
        );
        let stored = checked(
            run(repo.path(), &["show", "HEAD:doc/readme.md"]).unwrap(),
            "read",
        )
        .unwrap();
        assert_eq!(stored, b"updated\r\n");
        assert_eq!(repo.git(&["diff", "--cached", "--binary"]), expected_staged);
    }

    #[test]
    fn delivery_pauses_on_new_staging_or_late_external_edit() {
        let repo = Repo::new();
        repo.write("docs/a.md", "base\n");
        let head = repo.commit("base", None);
        let base = delivery_base(repo.path()).unwrap();
        let paths = BTreeMap::from([("docs/a.md".into(), Some(b"reviewed\n".to_vec()))]);
        repo.write("docs/user.md", "staged by developer\n");
        repo.git(&["add", "--", "docs/user.md"]);
        let result =
            commit_reviewed_docs(repo.path(), "docs", &base, &paths, "docs", "run-a", || {
                Ok(())
            });
        assert!(result.unwrap_err().contains("外部暂存"));
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(
            repo.git(&["diff", "--cached", "--name-only"]),
            "docs/user.md"
        );

        repo.git(&["reset", "--", "docs/user.md"]);
        repo.write("docs/a.md", "external edit\n");
        let result =
            commit_reviewed_docs(repo.path(), "docs", &base, &paths, "docs", "run-a", || {
                Err("bytes changed".into())
            });
        assert_eq!(result.unwrap_err(), "bytes changed");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
        assert_eq!(
            fs::read(repo.0.join("docs/a.md")).unwrap(),
            b"external edit\n"
        );
    }

    #[test]
    fn delivery_push_requires_exact_remote_parent() {
        let repo = Repo::new();
        repo.write("doc/a.md", "one\n");
        let first = repo.commit("first", None);
        let remote = Repo::new();
        repo.git(&["push", remote.path(), "HEAD:refs/heads/docs"]);
        let base = delivery_base(repo.path()).unwrap();
        repo.write("doc/a.md", "approved\n");
        let paths = BTreeMap::from([("doc/a.md".into(), Some(b"approved\n".to_vec()))]);
        let commit = commit_reviewed_docs(
            repo.path(),
            "doc",
            &base,
            &paths,
            "docs",
            "run-a",
            || Ok(()),
        )
        .unwrap()
        .unwrap();
        assert!(push_reviewed_commit(repo.path(), &base, &commit.sha)
            .unwrap_err()
            .contains("没有配置"));
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), commit.sha);

        repo.git(&["remote", "add", "other", remote.path()]);
        repo.git(&["config", "branch.main.remote", "other"]);
        repo.git(&["config", "branch.main.merge", "refs/heads/docs"]);
        push_reviewed_commit(repo.path(), &base, &commit.sha).unwrap();
        assert_eq!(remote.git(&["rev-parse", "refs/heads/docs"]), commit.sha);
        push_reviewed_commit(repo.path(), &base, &commit.sha).unwrap();

        repo.git(&[
            "push",
            "--force",
            remote.path(),
            &format!("{first}:refs/heads/docs"),
        ]);
        repo.write("doc/a.md", "newly approved\n");
        let base = delivery_base(repo.path()).unwrap();
        let paths = BTreeMap::from([("doc/a.md".into(), Some(b"newly approved\n".to_vec()))]);
        let commit = commit_reviewed_docs(
            repo.path(),
            "doc",
            &base,
            &paths,
            "docs",
            "run-b",
            || Ok(()),
        )
        .unwrap()
        .unwrap();
        assert!(push_reviewed_commit(repo.path(), &base, &commit.sha)
            .unwrap_err()
            .contains("本轮以外的提交"));
        assert_eq!(remote.git(&["rev-parse", "refs/heads/docs"]), first);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), commit.sha);
    }
}
