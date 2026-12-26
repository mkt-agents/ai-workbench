//! 只读 git 查询工具（`git_read`）：让模型自己看完整 diff / 历史 / blame。
//!
//! 与 `run_command` 分家的理由：文档任务禁止通用命令（`type D:\other` 能绕过
//! 文件 scope），但「看完整变更」又是逆向文档写深的必需品。这里只暴露白名单
//! 子命令，参数逐 token 校验，直接用 `Command::new("git")` 执行（不走 shell），
//! 不写任何文件。
//!
//! 安全边界：
//! - 子命令白名单（只读）；
//! - 拒绝一切能写文件 / 调外部程序 / 换仓库的 flag（`--output`、`--ext-diff`、
//!   `--textconv`、`--no-index`、`--git-dir`、`--work-tree`、`-C`、`-c`…）；
//! - path 与文件名按工作区逐段检查，禁止越界和链接；
//! - 按行分页读取，到达页上限即停止 Git。

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::agent_fs::Scope;

/// 单次输出上限：与工具结果预算同量级，避免 `git log` 整库历史把上下文吃光。
const OUTPUT_CAP: usize = 11_500;

/// 允许的子命令（全部只读）。
const ALLOWED_SUBS: &[&str] = &[
    "file",
    "log",
    "show",
    "diff",
    "blame",
    "status",
    "rev-parse",
    "merge-base",
    "describe",
    "shortlog",
    "ls-files",
];

/// Git accepts abbreviated flags. Explicitly list safe display and history options.
fn denied_arg(token: &str) -> bool {
    if !token.starts_with('-') {
        return false;
    }
    if matches!(
        token,
        "--" | "-p"
            | "-s"
            | "-n"
            | "-b"
            | "-a"
            | "-l"
            | "-r"
            | "-w"
            | "-L"
            | "--stat"
            | "--shortstat"
            | "--numstat"
            | "--name-status"
            | "--name-only"
            | "--patch"
            | "--oneline"
            | "--no-patch"
            | "--no-color"
            | "--no-merges"
            | "--merges"
            | "--follow"
            | "--first-parent"
            | "--all"
            | "--graph"
            | "--decorate"
            | "--reverse"
            | "--cached"
            | "--staged"
            | "--porcelain"
            | "--short"
            | "--show-toplevel"
            | "--abbrev-ref"
            | "--verify"
            | "--tags"
            | "--always"
            | "--is-ancestor"
            | "--diff-filter"
            | "--summary"
            | "--find-renames"
            | "--no-renames"
            | "--no-ext-diff"
            | "--no-textconv"
            | "--max-count"
    ) {
        return false;
    }
    for prefix in ["-", "-n", "-U", "--max-count=", "--skip=", "--unified="] {
        if token
            .strip_prefix(prefix)
            .is_some_and(|v| v.parse::<u32>().is_ok())
        {
            return false;
        }
    }
    ![
        "--author=",
        "--grep=",
        "--since=",
        "--until=",
        "--format=",
        "--pretty=",
        "--date=",
        "--diff-filter=",
    ]
    .iter()
    .any(|prefix| token.starts_with(prefix))
}

pub(crate) fn safe_read_command(sub: &str, args: &str) -> bool {
    ALLOWED_SUBS.contains(&sub)
        && sub != "file"
        && args.len() <= 1200
        && crate::mcp::split_args(args)
            .iter()
            .all(|token| !denied_arg(token) && (token.starts_with('-') || !token.contains(':')))
}

fn safe_operand(token: &str) -> bool {
    !token.contains(':')
        && !token.starts_with(['/', '\\'])
        && !token.split(['/', '\\']).any(|part| {
            // Windows strips trailing dots/spaces, so `.. ` or `file.` alias a different path.
            part == ".."
                || part.ends_with(['.', ' '])
                || part.eq_ignore_ascii_case(".git")
        })
}

fn safe_command_args(args: &[String]) -> bool {
    args.iter().all(|token| {
        if token.starts_with('-') {
            !denied_arg(token)
        } else {
            safe_operand(token)
        }
    })
}

/// Parse one shell-looking `git ...` command without asking a shell to interpret it.
/// Only separators outside quotes are rejected; quoteless commands still cannot smuggle
/// a second command, and the argv returned here is executed directly by `Command`.
fn git_command_tokens(command: &str) -> Option<Vec<String>> {
    if command.trim().is_empty() || command.chars().any(|ch| matches!(ch, '\r' | '\n' | '\0')) {
        return None;
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    let mut has = false;
    for ch in command.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
                has = true;
            }
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                has = true;
            }
            None if matches!(ch, '&' | '|' | ';' | '<' | '>' | '(' | ')' | '`') => return None,
            None if ch.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            None => cur.push(ch),
        }
    }
    if quote.is_some() {
        return None;
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    Some(out)
}

fn branch_readonly(args: &[String]) -> bool {
    const QUERY_FLAGS: &[&str] = &[
        "-a",
        "-v",
        "-vv",
        "-r",
        "-av",
        "-avv",
        "-q",
        "-l",
        "--all",
        "--list",
        "--verbose",
        "--show-current",
        "--no-color",
        "--quiet",
    ];
    const VALUE_FLAGS: &[&str] = &[
        "--contains",
        "--no-contains",
        "--merged",
        "--no-merged",
        "--points-at",
        "--sort",
        "--format",
    ];
    let listing = args.iter().any(|t| t == "--list" || t == "-l");
    let mut expect_value = false;
    args.iter().all(|t| {
        if t.starts_with('-') {
            expect_value = VALUE_FLAGS.contains(&t.as_str());
            QUERY_FLAGS.contains(&t.as_str())
                || expect_value
                || VALUE_FLAGS.iter().any(|f| t.starts_with(&format!("{f}=")))
        } else if expect_value {
            expect_value = false;
            safe_operand(t)
        } else {
            listing && safe_operand(t)
        }
    })
}

/// A strict, shell-free read-only Git invocation for `run_command`.
///
/// The returned vector is ready to pass to `Command::new("git").args(...)`; callers must
/// not execute it through cmd/PowerShell. It rejects output flags, external helpers,
/// alternate repos, escaped paths and anything that is not an unambiguous read query.
pub(crate) fn readonly_git_args(command: &str) -> Option<Vec<String>> {
    let tokens = git_command_tokens(command)?;
    let program = tokens.first()?.to_ascii_lowercase();
    if program != "git" && program != "git.exe" {
        return None;
    }
    let sub = tokens.get(1)?.to_ascii_lowercase();
    let args = &tokens[2..];
    let standard = matches!(
        sub.as_str(),
        "status" | "diff" | "log" | "show" | "rev-parse" | "ls-files" | "ls-remote"
    );
    let allowed = if standard {
        safe_command_args(args)
    } else {
        match sub.as_str() {
            "branch" => branch_readonly(args),
            "remote" => {
                args.is_empty()
                    || (args.len() == 1
                        && matches!(args[0].as_str(), "-v" | "--verbose"))
            }
            "config" => {
                (args.len() == 2
                    && matches!(args[0].as_str(), "--get" | "--get-all")
                    && safe_operand(&args[1]))
                    || matches!(args, [flag] if flag == "--list")
            }
            _ => false,
        }
    };
    if !allowed {
        return None;
    }

    let mut argv = vec!["--no-pager".to_string()];
    if sub != "config" {
        argv.push("--literal-pathspecs".into());
        if sub != "remote" {
            argv.extend(["-c".into(), "core.fsmonitor=false".into()]);
        }
    }
    argv.push(sub.clone());
    if matches!(sub.as_str(), "diff" | "log" | "show") {
        argv.extend(["--no-ext-diff".into(), "--no-textconv".into()]);
    } else if sub == "blame" {
        argv.push("--no-textconv".into());
    }
    argv.extend(args.iter().cloned());
    Some(argv)
}

fn relative_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() || raw == "." {
        return Ok(root.to_owned());
    }
    let mut path = root.to_owned();
    for part in raw.split(['/', '\\']) {
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.contains(':')
            || part.eq_ignore_ascii_case(".git")
        {
            return Err("请使用仓库内相对路径".into());
        }
        path.push(part);
        if path.exists() && path.canonicalize().map_err(|e| e.to_string())? != path {
            return Err("不允许链接或工作区外路径".into());
        }
    }
    Ok(path)
}

fn repository(root: &Path, path: &str) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let cwd = relative_path(&root, path)?;
    let metadata = cwd.join(".git");
    if metadata.canonicalize().ok().as_ref() != Some(&metadata) {
        return Err("请用 path 指定工作区内仓库根目录".into());
    }
    if metadata.is_file() {
        let link = std::fs::read_to_string(metadata).map_err(|e| e.to_string())?;
        let dir = link
            .trim()
            .strip_prefix("gitdir: ")
            .ok_or("Git 元数据无效")?;
        if !cwd
            .join(dir)
            .canonicalize()
            .is_ok_and(|dir| dir.starts_with(&root))
        {
            return Err("Git 元数据在工作区外".into());
        }
    }
    Ok(cwd)
}

fn clip(text: &str, cap: usize) -> String {
    if text.chars().count() <= cap {
        return text.to_string();
    }
    let head: String = text.chars().take(cap).collect();
    format!("{head}\n…（输出已截断，可用更窄的范围重查）")
}

/// 校验并执行一次只读 git 查询。
pub(crate) fn git_read(scope: &Scope, args: &Value) -> Result<String, String> {
    let root = scope
        .root
        .as_ref()
        .ok_or_else(|| "git_read 需要工作区：先选择仓库".to_string())?;
    let sub = args
        .get("sub")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if sub.is_empty() {
        return Err(format!("缺少 sub：可用 {}", ALLOWED_SUBS.join(" / ")));
    }
    if !ALLOWED_SUBS.contains(&sub.as_str()) {
        return Err(format!(
            "git_read 只支持只读子命令 {}（不支持 {sub}）",
            ALLOWED_SUBS.join(" / ")
        ));
    }
    let raw_args = args.get("args").and_then(|v| v.as_str()).unwrap_or("");
    if raw_args.chars().count() > 1_200 {
        return Err("git_read 参数过长：请缩小范围（例如限定路径或提交数）".into());
    }
    let tokens = crate::mcp::split_args(raw_args);
    if tokens.len() > 32 {
        return Err("git_read 参数过多：请一次只查一件事".into());
    }
    for token in &tokens {
        if denied_arg(token) {
            return Err(format!(
                "git_read 拒绝参数 `{token}`：该 flag 会写文件、调用外部程序或切换仓库"
            ));
        }
    }
    let cwd = repository(root, args["path"].as_str().unwrap_or("."))?;
    let mut cmd = Command::new("git");
    cmd.args([
        "--no-pager",
        "--literal-pathspecs",
        "-c",
        "core.fsmonitor=false",
    ]);
    if sub == "file" {
        let rev = args["rev"].as_str().unwrap_or("");
        let file = args["file"].as_str().unwrap_or("").replace('\\', "/");
        if !matches!(rev.len(), 40 | 64)
            || !rev.bytes().all(|c| c.is_ascii_hexdigit())
            || relative_path(&cwd, &file)? == cwd
            || !tokens.is_empty()
        {
            return Err("file 需要完整提交 SHA (rev) 和仓库内文件名 (file)".into());
        }
        cmd.args(["cat-file", "blob", &format!("{rev}^{{commit}}:{file}")]);
    } else {
        for token in &tokens {
            if !token.starts_with('-') && token != "--" {
                let path = token.trim_end_matches('/');
                if path.is_empty() {
                    return Err("请使用相对路径".into());
                }
                relative_path(&cwd, path)?;
            }
        }
        cmd.arg(&sub);
        if matches!(sub.as_str(), "diff" | "log" | "show") {
            cmd.args(["--no-ext-diff", "--no-textconv"]);
        } else if sub == "blame" {
            cmd.arg("--no-textconv");
        }
        cmd.args(&tokens);
    }
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
    ] {
        cmd.env_remove(key);
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .current_dir(&cwd)
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let start = args["start"].as_u64().unwrap_or(1).max(1);
    let limit = args["limit"].as_u64().unwrap_or(200).clamp(1, 500);
    let mut child = cmd.spawn().map_err(|e| format!("无法执行 git：{e}"))?;
    let stderr = child.stderr.take().ok_or("Git 标准错误不可用")?;
    let errors = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut stderr = BufReader::new(stderr);
        let _ = (&mut stderr).take(4096).read_to_end(&mut bytes);
        let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let stdout = child.stdout.take().ok_or("Git 标准输出不可用")?;
    let mut result = String::new();
    let mut more = false;
    for (index, bytes) in BufReader::new(stdout).split(b'\n').enumerate() {
        let line = index as u64 + 1;
        let bytes = bytes.map_err(|e| e.to_string())?;
        if line < start {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_end_matches('\r');
        let row = if sub == "file" {
            format!("{line}: {text}\n")
        } else {
            format!("{text}\n")
        };
        if line - start >= limit || (!result.is_empty() && result.len() + row.len() > OUTPUT_CAP) {
            result.push_str(&format!("… next start={line}"));
            more = true;
            let _ = child.kill();
            break;
        }
        result.push_str(&clip(&row, OUTPUT_CAP));
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let error = errors.join().unwrap_or_default();
    if !more && !status.success() {
        return Err(format!("git {sub} 失败：{error}"));
    }
    if result.is_empty() {
        result = "（无输出）".into();
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rejects_write_and_escape_flags() {
        for bad in [
            "--output=/tmp/x",
            "--ext-diff",
            "--textconv",
            "--no-index",
            "--git-dir=D:/other/.git",
            "--work-tree=D:/other",
            "-C",
            "-c",
            "--upload-pack=calc",
        ] {
            assert!(denied_arg(bad), "{bad} 应该被拒绝");
        }
        for ok in [
            "-p",
            "--stat",
            "--oneline",
            "-n",
            "20",
            "HEAD~3..HEAD",
            "--",
            "src/",
        ] {
            assert!(!denied_arg(ok), "{ok} 应该放行");
        }
    }

    #[test]
    fn rejects_unknown_subcommands_before_running() {
        let root = std::env::temp_dir();
        let scope = crate::agent_fs::Scope::new(Some(root), false);
        let err = git_read(&scope, &json!({ "sub": "reset" })).unwrap_err();
        assert!(err.contains("只读子命令"), "{err}");
        let err = git_read(&scope, &json!({ "sub": "" })).unwrap_err();
        assert!(err.contains("缺少 sub"), "{err}");
        // 参数里带写文件 flag：在真正执行之前就被拒绝。
        let err = git_read(
            &scope,
            &json!({ "sub": "log", "args": "--output=D:/x.txt" }),
        )
        .unwrap_err();
        assert!(err.contains("拒绝参数"), "{err}");
    }

    #[test]
    fn readonly_git_commands_become_shell_free_safe_argv() {
        for command in [
            "git status",
            "git log --format=\"%h %s\"",
            "git branch --list",
            "git remote -v",
            "git config --get user.name",
        ] {
            let args = readonly_git_args(command).unwrap_or_else(|| panic!("{command} 应该放行"));
            assert!(args
                .iter()
                .all(|arg| !arg.contains('\n') && !arg.contains('\r')));
        }

        let log = readonly_git_args("git log --format=\"%h %s\"").unwrap();
        assert!(log.contains(&"--no-ext-diff".into()));
        assert!(log.contains(&"--no-textconv".into()));
        assert!(log.contains(&"--format=%h %s".into()));

        for command in [
            "git status\nmkdir x",
            "git status \"--output=x\"",
            "git diff --no-index a b",
            "git diff --ext-diff",
            "git diff --textconv",
            "git config --get --file=C:\\secret key",
            "git status \"unterminated",
            "git status; mkdir x",
            "git status | more",
            "git status & mkdir x",
            "git status > out.txt",
            "git diff -- ../secret.txt",
            "git status file.",
            "git status \".. \\secret\"",
            "git diff -- .git/config",
        ] {
            assert!(
                readonly_git_args(command).is_none(),
                "{command:?} 不应被判为只读"
            );
        }
    }

    #[test]
    fn git_file_uses_nested_repo_and_fixed_sha() {
        let root = std::env::temp_dir().join(format!("aw-read-{:x}", rand::random::<u128>()));
        let repo = root.join("team/one");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let result = Command::new("git")
                .current_dir(&repo)
                .args([
                    "-c",
                    "user.name=fixture",
                    "-c",
                    "user.email=fixture@example.org",
                    "-c",
                    "commit.gpgSign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            String::from_utf8(result.stdout).unwrap().trim().to_string()
        };
        git(&["init", "-q"]);
        std::fs::write(repo.join("file.txt"), "first\nsecond\nthird\n").unwrap();
        git(&["add", "file.txt"]);
        git(&["commit", "-qm", "first"]);
        let rev = git(&["rev-parse", "HEAD"]);
        std::fs::write(repo.join("file.txt"), "changed\n").unwrap();
        let scope = Scope::new(Some(root.canonicalize().unwrap()), false);
        let mut args = json!({"sub":"file", "path":"team/one", "rev":rev, "file":"file.txt", "start":2,"limit":1});
        assert_eq!(
            git_read(&scope, &args).unwrap(),
            "2: second\n… next start=3"
        );
        args["file"] = json!("../file.txt");
        assert!(git_read(&scope, &args).is_err());
        args["file"] = json!("file.txt");
        args["rev"] = json!("HEAD");
        assert!(git_read(&scope, &args).is_err());
        let diff = git_read(&scope, &json!({"sub":"diff", "path":"team/one", "args":"HEAD -- file.txt", "start":2, "limit":1})).unwrap();
        assert!(diff.contains("next start=3"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clips_long_output() {
        let text = "x".repeat(OUTPUT_CAP + 10);
        let clipped = clip(&text, OUTPUT_CAP);
        assert!(clipped.contains("输出已截断"));
        assert!(clipped.chars().count() <= OUTPUT_CAP + 40);
    }
}
